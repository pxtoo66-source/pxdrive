//! A small WebDAV server on 127.0.0.1 that shows the Telegram drive as folders and files.
//! rclone (with WinFsp) or the Windows WebDAV client turns it into a drive letter.
//! Reads download the whole file once (8 connections, SkyStash logic) into the cache, then serve ranges
//! from disk. Writes are stored locally, then uploaded before the answer is sent.
use crate::config;
use crate::core::drive::{safe_name, Drive};
use crate::core::model::{self, LogicalFile};
use crate::state::Shared;
use crate::transfers::Transfers;
use anyhow::Result;
use bytes::Bytes;
use futures::TryStreamExt;
use http_body_util::{combinators::BoxBody, BodyExt, Full, StreamBody};
use hyper::body::{Frame, Incoming};
use hyper::{Method, Request, Response, StatusCode};
use hyper_util::rt::TokioIo;
use percent_encoding::{percent_decode_str, utf8_percent_encode, AsciiSet, CONTROLS};
use std::collections::HashMap;
use std::io::SeekFrom;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};
use tokio_util::io::ReaderStream;

type Body = BoxBody<Bytes, std::io::Error>;
const ENC: &AsciiSet = &CONTROLS.add(b' ').add(b'#').add(b'%').add(b'?').add(b'<').add(b'>').add(b'"').add(b'{').add(b'}').add(b'|').add(b'^').add(b'`').add(b'[').add(b']');

pub struct Dav {
    pub drive: Arc<Drive>,
    pub transfers: Arc<Transfers>,
    pub ui: Shared,
    locks: Mutex<HashMap<i32, Arc<tokio::sync::Mutex<()>>>>,
}

fn full(s: impl Into<Bytes>) -> Body {
    Full::new(s.into()).map_err(|n| match n {}).boxed()
}

fn reply(code: u16, extra: &[(&str, String)], body: Body) -> Response<Body> {
    let mut r = Response::builder().status(StatusCode::from_u16(code).unwrap());
    for (k, v) in extra {
        r = r.header(*k, v);
    }
    r.body(body).unwrap()
}

fn plain(code: u16) -> Response<Body> {
    reply(code, &[("Content-Length", "0".into())], full(""))
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

fn http_date(secs: i64) -> String {
    chrono::DateTime::from_timestamp(secs, 0).unwrap_or_default().format("%a, %d %b %Y %H:%M:%S GMT").to_string()
}

enum Node {
    Root,
    Folder(String),
    File(LogicalFile),
    Missing,
}

impl Dav {
    pub fn new(drive: Arc<Drive>, transfers: Arc<Transfers>, ui: Shared) -> Arc<Self> {
        Arc::new(Self { drive, transfers, ui, locks: Mutex::new(HashMap::new()) })
    }

    fn lookup(&self, path: &str) -> Node {
        let p = model::norm_folder(path);
        if p == "/" {
            return Node::Root;
        }
        if self.drive.folders().contains(&p) {
            return Node::Folder(p);
        }
        let (parent, name) = (model::parent_of(&p), p.rsplit('/').next().unwrap_or("").to_string());
        match self.drive.files().into_iter().find(|f| f.folder == parent && f.name == name) {
            Some(f) => Node::File(f),
            None => Node::Missing,
        }
    }

    fn entry_xml(href: &str, name: &str, dir: bool, size: i64, date: i64) -> String {
        let h = utf8_percent_encode(href, ENC).to_string();
        let kind = if dir { "<D:resourcetype><D:collection/></D:resourcetype>".to_string() } else { format!("<D:resourcetype/><D:getcontentlength>{size}</D:getcontentlength>") };
        format!(
            "<D:response><D:href>{h}</D:href><D:propstat><D:prop><D:displayname>{}</D:displayname>{kind}<D:getlastmodified>{}</D:getlastmodified><D:creationdate>{}</D:creationdate></D:prop><D:status>HTTP/1.1 200 OK</D:status></D:propstat></D:response>",
            esc(name),
            http_date(date),
            chrono::DateTime::from_timestamp(date, 0).unwrap_or_default().format("%Y-%m-%dT%H:%M:%SZ")
        )
    }

    fn propfind(&self, path: &str, depth: &str) -> Response<Body> {
        let node = self.lookup(path);
        let mut xml = String::from("<?xml version=\"1.0\" encoding=\"utf-8\"?><D:multistatus xmlns:D=\"DAV:\">");
        let now = chrono::Utc::now().timestamp();
        match node {
            Node::Missing => return plain(404),
            Node::File(f) => xml += &Self::entry_xml(&model::norm_folder(path), &f.name, false, f.size, f.date),
            Node::Root | Node::Folder(_) => {
                let folder = if let Node::Folder(p) = &node { p.clone() } else { "/".into() };
                let href = if folder == "/" { "/".to_string() } else { format!("{folder}/") };
                xml += &Self::entry_xml(&href, folder.rsplit('/').next().unwrap_or(""), true, 0, now);
                if depth != "0" {
                    for d in self.drive.folders() {
                        if model::parent_of(&d) == folder && d != folder {
                            let n = d.rsplit('/').next().unwrap_or("").to_string();
                            xml += &Self::entry_xml(&format!("{d}/"), &n, true, 0, now);
                        }
                    }
                    for f in self.drive.files().into_iter().filter(|f| f.folder == folder && (!f.split || f.complete == Some(true))) {
                        let h = model::join_folder(&folder, &f.name);
                        xml += &Self::entry_xml(&h, &f.name, false, f.size, f.date);
                    }
                }
            }
        }
        xml += "</D:multistatus>";
        reply(207, &[("Content-Type", "application/xml; charset=utf-8".into())], full(xml))
    }

    fn file_lock(&self, id: i32) -> Arc<tokio::sync::Mutex<()>> {
        self.locks.lock().unwrap().entry(id).or_default().clone()
    }

    /// The file on disk: downloaded once, kept in the cache.
    async fn cached(&self, f: &LogicalFile) -> Result<PathBuf> {
        let dir = config::cache_dir().join("dl").join(format!("{}_{}", f.id, f.size));
        let path = dir.join(safe_name(&f.name));
        let lock = self.file_lock(f.id);
        let _g = lock.lock().await;
        if let Ok(m) = tokio::fs::metadata(&path).await {
            if m.len() as i64 == f.size {
                return Ok(path);
            }
        }
        let _ = tokio::fs::remove_dir_all(&dir).await;
        let got = self.transfers.download(&self.drive, f.id, &dir).await?;
        Ok(got)
    }

    async fn get(&self, f: LogicalFile, head: bool, range: Option<String>) -> Response<Body> {
        if f.split && f.complete != Some(true) {
            return plain(404);
        }
        let size = f.size.max(0) as u64;
        let ctype = if f.mime.is_empty() { "application/octet-stream".to_string() } else { f.mime.clone() };
        let (start, end, partial) = match range.as_deref().and_then(parse_range) {
            Some((s, e)) => {
                let s = s.min(size);
                let e = e.unwrap_or(size.saturating_sub(1)).min(size.saturating_sub(1));
                if s >= size {
                    return reply(416, &[("Content-Range", format!("bytes */{size}")), ("Content-Length", "0".into())], full(""));
                }
                (s, e, true)
            }
            None => (0, size.saturating_sub(1), false),
        };
        let len = if size == 0 { 0 } else { end - start + 1 };
        let mut h = vec![("Content-Type", ctype), ("Accept-Ranges", "bytes".into()), ("Content-Length", len.to_string()), ("Last-Modified", http_date(f.date))];
        if partial {
            h.push(("Content-Range", format!("bytes {start}-{end}/{size}")));
        }
        let code = if partial { 206 } else { 200 };
        if head || len == 0 {
            return reply(code, &h, full(""));
        }
        let path = match self.cached(&f).await {
            Ok(p) => p,
            Err(e) => {
                self.ui.lock().unwrap().say(format!("Could not download {}: {e}", f.name));
                return reply(502, &[("Content-Length", "0".into())], full(""));
            }
        };
        let Ok(mut file) = tokio::fs::File::open(&path).await else { return plain(404) };
        if file.seek(SeekFrom::Start(start)).await.is_err() {
            return plain(500);
        }
        let stream = ReaderStream::with_capacity(file.take(len), 256 * 1024).map_ok(Frame::data);
        reply(code, &h, StreamBody::new(stream).boxed())
    }

    async fn put(&self, path: &str, mut body: Incoming) -> Response<Body> {
        let p = model::norm_folder(path);
        let (parent, name) = (model::parent_of(&p), p.rsplit('/').next().unwrap_or("").to_string());
        if name.is_empty() {
            return plain(405);
        }
        let tmp_dir = config::cache_dir().join("up").join(format!("{:x}", rand::random::<u64>()));
        if tokio::fs::create_dir_all(&tmp_dir).await.is_err() {
            return plain(500);
        }
        let tmp = tmp_dir.join(safe_name(&name));
        let result: Result<u64> = async {
            let mut out = tokio::fs::File::create(&tmp).await?;
            let mut n = 0u64;
            while let Some(frame) = body.frame().await {
                if let Ok(d) = frame?.into_data() {
                    n += d.len() as u64;
                    out.write_all(&d).await?;
                }
            }
            out.flush().await?;
            Ok(n)
        }
        .await;
        let code = match result {
            Err(_) => 500,
            Ok(0) => 201, // Telegram cannot keep empty files: accepted, not stored
            Ok(_) => {
                let existing = match self.lookup(&p) {
                    Node::File(f) => f.part_ids,
                    _ => vec![],
                };
                let _ = self.drive.ensure_folder(&parent).await;
                // The upload is named after the temp file; make it the real name.
                match self.transfers.upload(&self.drive, &tmp, Some(&name), &parent, existing.clone()).await {
                    Ok(()) => {
                        if existing.is_empty() {
                            201
                        } else {
                            204
                        }
                    }
                    Err(e) => {
                        self.ui.lock().unwrap().say(format!("Upload of {name} failed: {e}"));
                        502
                    }
                }
            }
        };
        let _ = tokio::fs::remove_dir_all(&tmp_dir).await;
        plain(code)
    }

    async fn delete(&self, path: &str) -> Response<Body> {
        match self.lookup(path) {
            Node::Missing => plain(404),
            Node::Root => plain(403),
            Node::File(f) => match self.drive.delete_files(&[f.id]).await {
                Ok(()) => plain(204),
                Err(_) => plain(502),
            },
            Node::Folder(p) => match self.drive.delete_folder(&p).await {
                Ok(()) => plain(204),
                Err(_) => plain(502),
            },
        }
    }

    async fn mkcol(&self, path: &str) -> Response<Body> {
        if !matches!(self.lookup(path), Node::Missing) {
            return plain(405);
        }
        let p = model::norm_folder(path);
        let (parent, name) = (model::parent_of(&p), p.rsplit('/').next().unwrap_or("").to_string());
        let _ = self.drive.ensure_folder(&parent).await;
        match self.drive.create_folder(&parent, &name).await {
            Ok(_) => plain(201),
            Err(_) => plain(409),
        }
    }

    async fn move_or_copy(&self, from: &str, to: &str, copy: bool) -> Response<Body> {
        let src = self.lookup(from);
        let dst_path = model::norm_folder(to);
        let (dparent, dname) = (model::parent_of(&dst_path), dst_path.rsplit('/').next().unwrap_or("").to_string());
        let existed = !matches!(self.lookup(&dst_path), Node::Missing);
        if existed {
            // Overwrite: T
            match self.lookup(&dst_path) {
                Node::File(f) => {
                    let _ = self.drive.delete_files(&[f.id]).await;
                }
                Node::Folder(p) => {
                    let _ = self.drive.delete_folder(&p).await;
                }
                _ => {}
            }
        }
        let _ = self.drive.ensure_folder(&dparent).await;
        let res = match src {
            Node::Missing | Node::Root => return plain(404),
            Node::File(f) if copy => self.drive.copy_items(&[f.id], &[], &dparent).await,
            Node::File(f) => self.drive.update_file(f.id, Some(&dname), Some(&dparent)).await,
            Node::Folder(p) if copy => self.drive.copy_items(&[], &[p], &dparent).await,
            Node::Folder(p) => self.drive.move_folder(&p, &dst_path).await,
        };
        match res {
            Ok(()) => plain(if existed { 204 } else { 201 }),
            Err(_) => plain(502),
        }
    }
}

fn parse_range(h: &str) -> Option<(u64, Option<u64>)> {
    let r = h.strip_prefix("bytes=")?;
    let (a, b) = r.split_once('-')?;
    if a.is_empty() {
        return None;
    }
    Some((a.parse().ok()?, if b.is_empty() { None } else { b.parse().ok() }))
}

async fn handle(dav: Arc<Dav>, req: Request<Incoming>) -> Result<Response<Body>, std::convert::Infallible> {
    let path = percent_decode_str(req.uri().path()).decode_utf8_lossy().to_string();
    let header = |n: &str| req.headers().get(n).and_then(|v| v.to_str().ok()).map(str::to_string);
    let dest = header("destination").map(|d| {
        let d = d.split_once("://").map(|x| x.1.to_string()).unwrap_or(d);
        let p = d.find('/').map(|i| d[i..].to_string()).unwrap_or(d);
        percent_decode_str(&p).decode_utf8_lossy().to_string()
    });
    let depth = header("depth").unwrap_or_else(|| "1".into());
    let range = header("range");
    let method = req.method().clone();
    let r = match method.as_str() {
        "OPTIONS" => reply(200, &[("DAV", "1, 2".into()), ("Allow", "OPTIONS, GET, HEAD, PUT, DELETE, MKCOL, MOVE, COPY, PROPFIND, PROPPATCH, LOCK, UNLOCK".into()), ("MS-Author-Via", "DAV".into()), ("Content-Length", "0".into())], full("")),
        "PROPFIND" => dav.propfind(&path, &depth),
        "PROPPATCH" => reply(207, &[("Content-Type", "application/xml".into())], full("<?xml version=\"1.0\"?><D:multistatus xmlns:D=\"DAV:\"/>")),
        "GET" | "HEAD" => match dav.lookup(&path) {
            Node::File(f) => dav.get(f, method == Method::HEAD, range).await,
            Node::Missing => plain(404),
            _ => plain(405),
        },
        "PUT" => dav.put(&path, req.into_body()).await,
        "DELETE" => dav.delete(&path).await,
        "MKCOL" => dav.mkcol(&path).await,
        "MOVE" | "COPY" => match dest {
            Some(d) => dav.move_or_copy(&path, &d, method.as_str() == "COPY").await,
            None => plain(400),
        },
        "LOCK" => {
            let token = "opaquelocktoken:00000000-0000-0000-0000-000000000001";
            let xml = format!("<?xml version=\"1.0\"?><D:prop xmlns:D=\"DAV:\"><D:lockdiscovery><D:activelock><D:locktype><D:write/></D:locktype><D:lockscope><D:exclusive/></D:lockscope><D:depth>0</D:depth><D:timeout>Second-3600</D:timeout><D:locktoken><D:href>{token}</D:href></D:locktoken></D:activelock></D:lockdiscovery></D:prop>");
            reply(200, &[("Content-Type", "application/xml".into()), ("Lock-Token", format!("<{token}>"))], full(xml))
        }
        "UNLOCK" => plain(204),
        _ => plain(405),
    };
    Ok(r)
}

/// Starts the server on a free local port; returns the port and a handle that stops it.
pub async fn serve(dav: Arc<Dav>) -> Result<(u16, tokio::task::JoinHandle<()>)> {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let port = listener.local_addr()?.port();
    let h = tokio::spawn(async move {
        loop {
            let Ok((stream, _)) = listener.accept().await else { continue };
            let dav = dav.clone();
            tokio::spawn(async move {
                let svc = hyper::service::service_fn(move |req| handle(dav.clone(), req));
                let _ = hyper::server::conn::http1::Builder::new().serve_connection(TokioIo::new(stream), svc).await;
            });
        }
    });
    Ok((port, h))
}

/// Keeps the download cache under `max` bytes by removing the oldest files first.
pub fn trim_cache(max: u64) {
    let root = config::cache_dir().join("dl");
    let mut items: Vec<(std::time::SystemTime, u64, PathBuf)> = vec![];
    if let Ok(rd) = std::fs::read_dir(&root) {
        for d in rd.flatten() {
            let mut size = 0;
            let mut newest = std::time::UNIX_EPOCH;
            if let Ok(fs) = std::fs::read_dir(d.path()) {
                for f in fs.flatten() {
                    if let Ok(m) = f.metadata() {
                        size += m.len();
                        newest = newest.max(m.accessed().or(m.modified()).unwrap_or(newest));
                    }
                }
            }
            items.push((newest, size, d.path()));
        }
    }
    let mut total: u64 = items.iter().map(|i| i.1).sum();
    items.sort();
    for (_, size, p) in items {
        if total <= max {
            break;
        }
        if std::fs::remove_dir_all(&p).is_ok() {
            total -= size;
        }
    }
}
