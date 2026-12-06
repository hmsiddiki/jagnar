//! The jagnar.com sign-in on the phone (docs/PLAN-MOBILE.md step 4), through the desktop's own account.rs.
//!
//! The kept sign-in lives in the Android Keystore, which only the app reaches (flutter_secure_storage): at start the
//! app hands its kept items in (`account_keep`), and every change the core makes (a sign-in, a renewed one-use refresh
//! token, a sign-out) comes back on the stream it gets, for the app to write at once. Nothing is kept in plain files.
//!
//! The browser sign-in: `account_begin` makes the PKCE verifier and the address and takes the loopback port the site
//! answers on (the address registered for Jagnar); the app opens the address in a browser tab; `account_wait` catches
//! the code and sends the tab on to the app's own link (`APP_LINK`), which closes it; `account_finish` trades the code
//! for tokens here.

use crate::account;
use crate::frb_generated::StreamSink;
use crate::kept::{accounts, keep};
use std::net::TcpListener;
use std::sync::Mutex;

/// The app's own link the browser tab is sent to once the site has answered (AndroidManifest.xml catches it).
pub const APP_LINK: &str = "dev.jagnar.mobile:/signed-in";
/// The prefix of a kept sign-in's name in the app's secret store (the site follows it).
pub const KEPT_PREFIX: &str = "account:";

/// A kept item that changed: write `value` under `name`, or delete `name` when it is `None`.
#[derive(Debug, Clone, PartialEq)]
pub struct KeptChange {
    pub name: String,
    pub value: Option<String>,
}

/// A kept item as the app hands it in at start.
#[derive(Debug, Clone)]
pub struct KeptItem {
    pub name: String,
    pub value: String,
}

/// Who is signed in.
#[derive(Debug, Clone, PartialEq)]
pub struct SignedIn {
    pub site: String,
    pub user_id: String,
    pub name: String,
    pub email: String,
}

/// A browser sign-in begun: the address to open, and the state its answer must carry.
#[derive(Debug, Clone)]
pub struct SignInStart {
    pub url: String,
    pub state: String,
}

/// The site and app id signed in to: jagnar.com, or a test site the app set (`account_use_site`).
fn site() -> (String, String) {
    SITE.lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
        .unwrap_or_else(account::home)
}

static SITE: Mutex<Option<(String, String)>> = Mutex::new(None);
/// The loopback port taken by `account_begin`, waited on by `account_wait`.
static LISTENER: Mutex<Option<TcpListener>> = Mutex::new(None);

/// At start: the kept items the app read from its secret store (those named `account:…`), and the stream on which
/// every change comes back to be written there. Its first item has an empty name: the core is ready (the app waits
/// for it before asking anything, so a renewed sign-in always has somewhere to go).
pub fn account_keep(kept: Vec<KeptItem>, changes: StreamSink<KeptChange>) {
    let k = keep();
    *k.items.lock().unwrap_or_else(|e| e.into_inner()) = kept
        .into_iter()
        .filter(|i| i.name.starts_with(KEPT_PREFIX))
        .map(|i| (i.name, i.value))
        .collect();
    let _ = changes.add(KeptChange {
        name: String::new(),
        value: None,
    });
    *k.changes.lock().unwrap_or_else(|e| e.into_inner()) = Some(changes);
}

/// A test site instead of jagnar.com (empty: jagnar.com again).
#[flutter_rust_bridge::frb(sync)]
pub fn account_use_site(site: String, client_id: String) -> Result<(), String> {
    *SITE.lock().unwrap_or_else(|e| e.into_inner()) = if site.trim().is_empty() {
        None
    } else {
        Some((account::site_url(&site)?, client_id.trim().to_string()))
    };
    Ok(())
}

/// The app's own link the sign-in comes back to.
#[flutter_rust_bridge::frb(sync)]
pub fn account_app_link() -> String {
    APP_LINK.to_string()
}

/// Begins a browser sign-in: the address to open in a browser tab. The loopback port is taken first, so the answer
/// cannot come before anything listens.
pub fn account_begin() -> Result<SignInStart, String> {
    let (site, client) = site();
    let listener = account::listen()?;
    let begun = accounts().begin(&site, &client)?;
    accounts().uncancel();
    *LISTENER.lock().unwrap_or_else(|e| e.into_inner()) = Some(listener);
    Ok(SignInStart {
        url: begun.url,
        state: begun.state,
    })
}

/// Waits (up to 5 minutes) for the site's answer to the sign-in begun; gives back its one-time code.
pub fn account_wait(state: String) -> Result<String, String> {
    let listener = LISTENER
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .take()
        .ok_or("No sign-in was begun.")?;
    accounts().catch_code_on(&listener, &state, APP_LINK)
}

/// Stops waiting (the browser tab was closed).
#[flutter_rust_bridge::frb(sync)]
pub fn account_cancel() {
    accounts().cancel();
}

/// Ends the sign-in: the code traded for tokens, the sign-in kept (it comes back on the change stream).
pub fn account_finish(state: String, code: String) -> Result<SignedIn, String> {
    accounts().finish(&state, &code).map(signed_in)
}

/// Who is signed in (also after a restart, from the kept sign-in); an error when nobody is, or the site ended it.
pub fn account_me() -> Result<SignedIn, String> {
    let (site, client) = site();
    accounts().me_at(&site, &client).map(signed_in)
}

/// Whether a sign-in is kept, without asking the site.
#[flutter_rust_bridge::frb(sync)]
pub fn account_is_kept() -> bool {
    !accounts().kept_via(&site().0).is_empty()
}

/// Signs out: revoked at the site when it can be reached, forgotten here in any case.
pub fn account_sign_out() -> Result<(), String> {
    let (site, client) = site();
    accounts().sign_out(&site, &client)
}

/// Tells jagnar.com who this phone is (after a sign-in and at start), so the account's device list names it and
/// shows it as a phone. `phone_id` is the phone's lasting id (kept in the Keystore), the same it sends when it pairs:
/// removing the phone on the site is how its masters learn to cut it off. Not signed in: nothing is sent.
pub fn account_report(name: String, phone_id: String, version: String) -> Result<(), String> {
    let (site, client) = site();
    if accounts().kept_via(&site).is_empty() {
        return Ok(());
    }
    let info = account::DeviceInfo::phone(&name, &phone_id, &version);
    accounts().device_report(&site, &client, &info).map(|_| ())
}

fn signed_in(a: account::Account) -> SignedIn {
    SignedIn {
        site: a.site,
        user_id: a.user_id,
        name: a.name,
        email: a.email,
    }
}
