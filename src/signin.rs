//! Phone -> code -> (two-step password) -> storage channel. Uses the sign-in steps of SkyStash.
use crate::core::drive::{retry, rpc_name};
use crate::core::gramjs;
use crate::core::telegram::Connection;
use crate::state::Shared;
use anyhow::{anyhow, bail, Result};
use grammers_client::SignInError;
use grammers_tl_types as tl;
use tokio::sync::oneshot;

pub const CHANNEL_TITLE: &str = "PxDrive Storage";
const CHANNEL_ABOUT: &str = "Files stored by PxDrive. Do not delete this channel.";

async fn ask(ui: &Shared, ctx: &eframe::egui::Context, step: &str) -> Result<String> {
    let (tx, rx) = oneshot::channel();
    {
        let mut u = ui.lock().unwrap();
        u.prompt = Some(step.into());
        u.prompt_tx = Some(tx);
    }
    ctx.request_repaint();
    let v = rx.await.map_err(|_| anyhow!("cancelled"))?;
    ui.lock().unwrap().prompt = None;
    Ok(v)
}

fn friendly(e: &anyhow::Error) -> String {
    match rpc_name(e).as_str() {
        "API_ID_INVALID" => "Telegram says this api_id / api_hash pair is not valid. Check them in Settings.".into(),
        "PHONE_NUMBER_INVALID" => "That phone number is not valid. Use the international form, like +33 6 12 34 56 78.".into(),
        "PHONE_CODE_EXPIRED" => "The code expired. Start again to get a new one.".into(),
        "PHONE_NUMBER_BANNED" => "Telegram has banned this phone number.".into(),
        n if n.starts_with("FLOOD") => "Telegram says too many tries. Wait a few minutes and try again.".into(),
        _ => e.to_string(),
    }
}

pub struct Done {
    pub login: String,
    pub channel_id: i64,
    pub channel_hash: i64,
    pub me: String,
}

pub async fn login(ui: Shared, ctx: eframe::egui::Context, api_id: i32, api_hash: String, mut phone: String, old_channel: Option<(i64, i64)>) -> Result<Done> {
    let conn = Connection::fresh(api_id);
    let client = conn.client.clone();
    let result: Result<()> = async {
        let token = loop {
            match client.request_login_code(&phone, &api_hash).await {
                Ok(t) => break t,
                Err(e) => {
                    let e = anyhow::Error::from(e);
                    let n = rpc_name(&e);
                    ui.lock().unwrap().login_error = friendly(&e);
                    if n == "API_ID_INVALID" || n == "PHONE_NUMBER_BANNED" || n.starts_with("FLOOD") {
                        return Err(e);
                    }
                    phone = ask(&ui, &ctx, "phone").await?;
                }
            }
        };
        ui.lock().unwrap().login_error.clear();
        let mut password = None;
        loop {
            let code = ask(&ui, &ctx, "code").await?;
            match client.sign_in(&token, &code).await {
                Ok(_) => break,
                Err(SignInError::PasswordRequired(t)) => {
                    password = Some(t);
                    break;
                }
                Err(SignInError::InvalidCode) => ui.lock().unwrap().login_error = "That code is not correct. Try again.".into(),
                Err(SignInError::SignUpRequired) => bail!("This phone number has no Telegram account yet. Make one in the Telegram app first."),
                Err(SignInError::Other(e)) => {
                    let e = anyhow::Error::from(e);
                    if rpc_name(&e) == "PHONE_CODE_EXPIRED" {
                        return Err(e);
                    }
                    ui.lock().unwrap().login_error = friendly(&e);
                }
                Err(SignInError::InvalidPassword(_)) => bail!("Sign-in did not complete."),
            }
        }
        ui.lock().unwrap().login_error.clear();
        while let Some(t) = password.take() {
            let pw = ask(&ui, &ctx, "password").await?;
            match client.check_password(t, pw.as_bytes()).await {
                Ok(_) => {}
                Err(SignInError::InvalidPassword(t2)) => {
                    ui.lock().unwrap().login_error = "That two-step verification password is not correct.".into();
                    password = Some(t2);
                }
                Err(SignInError::Other(e)) => return Err(e.into()),
                Err(e) => bail!("{e}"),
            }
        }
        Ok(())
    }
    .await;
    if let Err(e) = result {
        conn.close().await;
        if e.to_string() == "cancelled" {
            bail!("cancelled");
        }
        bail!("{}", friendly(&e));
    }
    let login = gramjs::write(&conn.export()?);
    let me = match client.get_me().await {
        Ok(m) => m.first_name().unwrap_or("").to_string(),
        Err(_) => String::new(),
    };
    let (channel_id, channel_hash) = match old_channel {
        Some(c) => c,
        None => {
            let req = tl::functions::channels::CreateChannel { broadcast: true, megagroup: false, for_import: false, forum: false, title: CHANNEL_TITLE.into(), about: CHANNEL_ABOUT.into(), geo_point: None, address: None, ttl_period: None };
            let u = retry(|| client.invoke(&req)).await?;
            let chats = match u {
                tl::enums::Updates::Updates(x) => x.chats,
                tl::enums::Updates::Combined(x) => x.chats,
                _ => vec![],
            };
            let Some(tl::enums::Chat::Channel(c)) = chats.into_iter().find(|c| matches!(c, tl::enums::Chat::Channel(_))) else { bail!("Telegram did not make the storage channel.") };
            (c.id, c.access_hash.unwrap_or(0))
        }
    };
    conn.close().await;
    Ok(Done { login, channel_id, channel_hash, me })
}
