//! PLAN-ACCOUNT-DEVICES 17: the guard. A machine can ask for the account's authenticator code when one of the
//! account's own devices connects to it.
//!
//! - Off by default. On, a device on an account link gets "code needed" for every command until it sends
//!   `guard_code` with the code its owner reads off the authenticator app; this machine checks the code itself with
//!   jagnar.com (POST /api/jagnar/v1/two-step/verify with its own sign-in: once, rate-limited). The site unreachable =
//!   the machine stays closed and says why.
//! - How long a right code counts: `every` (that connection only), `session` (while the device stays connected,
//!   with a short grace for a link that drops and comes back, or until this machine restarts) or `hours` (a set time,
//!   8 by default; kept in memory, so a restart asks again).
//! - Turning it on needs two-step sign-in on for the account. Changing it on the machine itself (its window, or
//!   `jagnar-master guard on|off` over SSH) needs no code and no site for "off": the way back in when jagnar.com is
//!   down. Changing it from another device needs a right code, checked as above. Paired computers (other people's)
//!   never change it.
//!
//! Kept in `guard.json` in the master's data folder.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

/// The setting, in the data folder.
pub const FILE: &str = "guard.json";
/// The start of the answer a guarded machine gives before the code (the connecting side shows a code box on it).
pub const NEEDED: &str = "guard: code needed";
/// The command that sends the code: `{"code": "123456"}`.
pub const CODE_CMD: &str = "guard_code";
/// Reads the setting (answered before the code too, so a device knows to ask for one).
pub const STATUS_CMD: &str = "guard_status";
/// Changes the setting: `{"on": bool, "mode": "every"|"session"|"hours", "hours": n}` (each optional), plus `code`
/// from another device.
pub const SET_CMD: &str = "guard_set";
/// How long a `session` pass outlives the device's last connection (a relay link that falls back to direct, a blip).
const SESSION_GRACE: i64 = 120;
const DEFAULT_HOURS: u32 = 8;
const MAX_HOURS: u32 = 24 * 30;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    Every,
    Session,
    #[default]
    Hours,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Setting {
    pub on: bool,
    pub mode: Mode,
    pub hours: u32,
}

impl Default for Setting {
    fn default() -> Self {
        Setting {
            on: false,
            mode: Mode::Hours,
            hours: DEFAULT_HOURS,
        }
    }
}

impl Setting {
    pub fn read(dir: &Path) -> Setting {
        std::fs::read_to_string(dir.join(FILE))
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default()
    }

    pub fn write(&self, dir: &Path) -> Result<(), String> {
        let text = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        crate::snapshots::write_atomic(&dir.join(FILE), text.as_bytes())
            .map_err(|e| format!("The guard setting could not be saved: {e}"))
    }

    pub fn to_json(&self) -> Value {
        json!({"on": self.on, "mode": self.mode, "hours": self.hours})
    }
}

/// Who asks for a change of the setting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Who {
    /// This machine itself (its window, its command line, SSH).
    Here,
    /// Another device of the account, over an account link.
    Device,
    /// A paired computer (someone else's).
    Paired,
}

/// The account site as the guard sees it (this machine's own sign-in).
pub trait Checker {
    /// Whether two-step sign-in is on for the account.
    fn two_step_on(&self) -> Result<bool, String>;
    /// Ok when the site took the code (once); Err with the reason to show (wrong code, too many, site unreachable).
    fn verify(&self, code: &str) -> Result<(), String>;
}

#[derive(Debug, Clone, Copy)]
enum Pass {
    Until(i64),
    /// Open connections of the device, and when the last one closed.
    Session {
        open: u32,
        gone_at: i64,
    },
}

/// One connection's own state: whether its device gave a right code on it.
#[derive(Default)]
pub struct Conn {
    passed: AtomicBool,
}

/// The guard of one master: its setting on disk and the passes in memory.
pub struct Guard {
    dir: PathBuf,
    passes: Mutex<HashMap<String, Pass>>,
    now: fn() -> i64,
    /// Tests: a pretend site in place of jagnar.com.
    site: Mutex<Option<std::sync::Arc<dyn Checker + Send + Sync>>>,
}

fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

impl Guard {
    pub fn new(dir: &Path) -> Guard {
        Guard {
            dir: dir.to_path_buf(),
            passes: Mutex::default(),
            now: unix_now,
            site: Mutex::default(),
        }
    }

    #[cfg(test)]
    pub fn with_clock(dir: &Path, now: fn() -> i64) -> Guard {
        Guard {
            dir: dir.to_path_buf(),
            passes: Mutex::default(),
            now,
            site: Mutex::default(),
        }
    }

    /// Tests: answers with `site` in place of jagnar.com from now on.
    #[cfg(test)]
    pub fn use_site(&self, site: std::sync::Arc<dyn Checker + Send + Sync>) {
        *self.site.lock().unwrap_or_else(|e| e.into_inner()) = Some(site);
    }

    /// Runs `f` with the site to ask: `real` (this machine's sign-in at jagnar.com) unless a test set its own.
    pub fn with_site<C: Checker, R>(
        &self,
        real: impl FnOnce() -> C,
        f: impl FnOnce(&dyn Checker) -> R,
    ) -> R {
        let test = self.site.lock().unwrap_or_else(|e| e.into_inner()).clone();
        match test {
            Some(s) => f(&*s),
            None => f(&real()),
        }
    }

    pub fn setting(&self) -> Setting {
        Setting::read(&self.dir)
    }

    fn passes(&self) -> std::sync::MutexGuard<'_, HashMap<String, Pass>> {
        self.passes.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// A device's connection opened (a `session` pass lives while one is open).
    pub fn connected(&self, key: &str) {
        if let Some(Pass::Session { open, .. }) = self.passes().get_mut(key) {
            *open += 1;
        }
    }

    /// A device's connection closed.
    pub fn disconnected(&self, key: &str) {
        let now = (self.now)();
        if let Some(Pass::Session { open, gone_at }) = self.passes().get_mut(key) {
            *open = open.saturating_sub(1);
            if *open == 0 {
                *gone_at = now;
            }
        }
    }

    /// Whether `key`'s command may run on `conn`: Ok when the guard is off or the device passed; else the answer
    /// that asks for the code.
    pub fn admit(&self, key: &str, conn: &Conn) -> Result<(), String> {
        if !self.setting().on || conn.passed.load(Ordering::SeqCst) {
            return Ok(());
        }
        let now = (self.now)();
        let ok = match self.passes().get(key) {
            Some(Pass::Until(t)) => now < *t,
            Some(Pass::Session { open, gone_at }) => *open > 0 || now - *gone_at < SESSION_GRACE,
            None => false,
        };
        if ok {
            conn.passed.store(true, Ordering::SeqCst);
            return Ok(());
        }
        Err(format!(
            "{NEEDED}: this machine asks for the code from your authenticator app before your other devices reach it."
        ))
    }

    /// `guard_code` from `key` on `conn`: a right code lets the device in for the chosen time.
    pub fn submit(
        &self,
        key: &str,
        conn: &Conn,
        args: &Value,
        site: &dyn Checker,
    ) -> Result<Value, String> {
        let s = self.setting();
        if !s.on {
            return Ok(json!({"open": true}));
        }
        let code = code_of(args)?;
        // The answer keeps the code box up on the connecting side (wrong, used, too many, site unreachable).
        site.verify(&code).map_err(|e| format!("{NEEDED}: {e}"))?;
        conn.passed.store(true, Ordering::SeqCst);
        let now = (self.now)();
        let until = match s.mode {
            Mode::Every => None,
            Mode::Session => {
                self.passes().insert(
                    key.to_string(),
                    Pass::Session {
                        open: 1,
                        gone_at: now,
                    },
                );
                None
            }
            Mode::Hours => {
                let t = now + i64::from(s.hours.clamp(1, MAX_HOURS)) * 3600;
                self.passes().insert(key.to_string(), Pass::Until(t));
                Some(t)
            }
        };
        Ok(json!({"open": true, "mode": s.mode, "until": until}))
    }

    /// `guard_set`: changes the setting. Answers the new one.
    pub fn set(&self, who: Who, args: &Value, site: &dyn Checker) -> Result<Value, String> {
        if who == Who::Paired {
            return Err(
                "Only this machine or one of its owner's devices can change its guard.".into(),
            );
        }
        let old = self.setting();
        let mut new = old.clone();
        if let Some(on) = args["on"].as_bool() {
            new.on = on;
        }
        if let Some(m) = args["mode"].as_str() {
            new.mode = match m {
                "every" => Mode::Every,
                "session" => Mode::Session,
                "hours" => Mode::Hours,
                _ => {
                    return Err(format!(
                        "Unknown guard time \"{m}\": every, session or hours."
                    ));
                }
            };
        }
        if let Some(h) = args["hours"].as_u64() {
            if h == 0 || h > u64::from(MAX_HOURS) {
                return Err(format!("Hours go from 1 to {MAX_HOURS}."));
            }
            new.hours = h as u32;
        }
        // From another device the code comes first, whatever changes (the site unreachable: nothing changes).
        if who == Who::Device {
            site.verify(&code_of(args)?)?;
        }
        if new.on && !old.on {
            match site.two_step_on() {
                Ok(true) => {}
                Ok(false) => {
                    return Err("Two-step sign-in is off for your account, so there is no code to ask for. Turn it on at https://jagnar.com/account/two-step first.".into());
                }
                Err(e) => {
                    return Err(format!(
                        "Could not check with jagnar.com that two-step sign-in is on, so the guard stays off: {e}"
                    ));
                }
            }
        }
        if new != old {
            new.write(&self.dir)?;
            // A shorter time or another way of counting starts afresh.
            if new.mode != old.mode || new.hours < old.hours || !new.on {
                self.passes().clear();
            }
        }
        Ok(new.to_json())
    }
}

fn code_of(args: &Value) -> Result<String, String> {
    let code: String = args["code"]
        .as_str()
        .unwrap_or("")
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect();
    if code.len() != 6 || !code.chars().all(|c| c.is_ascii_digit()) {
        return Err(format!(
            "{NEEDED}: send the 6-digit code your authenticator app shows now."
        ));
    }
    Ok(code)
}

/// The account site with this machine's own sign-in.
pub struct SiteChecker<'a> {
    pub accounts: &'a crate::account::Accounts,
    pub site: String,
    pub client: String,
}

impl Checker for SiteChecker<'_> {
    fn two_step_on(&self) -> Result<bool, String> {
        let v = self
            .accounts
            .call_site(&self.site, &self.client, "GET", "two-step", None)?;
        Ok(v["on"].as_bool().unwrap_or(false))
    }

    fn verify(&self, code: &str) -> Result<(), String> {
        match self.accounts.call_site(
            &self.site,
            &self.client,
            "POST",
            "two-step/verify",
            Some(&json!({"code": code})),
        ) {
            Ok(v) if v["ok"] == true => Ok(()),
            Ok(_) => Err("jagnar.com did not take the code.".into()),
            Err(e) => Err(format!(
                "The code was not taken: {e} (this machine stays closed until jagnar.com takes a right code)"
            )),
        }
    }
}

#[cfg(test)]
#[path = "guard_tests.rs"]
mod tests;
