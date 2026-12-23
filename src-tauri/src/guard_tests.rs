use super::*;
use std::sync::Mutex as M;

/// A pretend jagnar.com: one right code (taken once), two-step on or off, or unreachable.
struct Site {
    two_step: bool,
    up: bool,
    right: &'static str,
    used: M<Vec<String>>,
}

impl Site {
    fn new() -> Site {
        Site {
            two_step: true,
            up: true,
            right: "123456",
            used: M::default(),
        }
    }
}

impl Checker for Site {
    fn two_step_on(&self) -> Result<bool, String> {
        if !self.up {
            return Err("The site could not be reached".into());
        }
        Ok(self.two_step)
    }

    fn verify(&self, code: &str) -> Result<(), String> {
        if !self.up {
            return Err("The site could not be reached".into());
        }
        let mut used = self.used.lock().unwrap();
        if code != self.right || used.iter().any(|c| c == code) {
            return Err("The code is not right (or was used already).".into());
        }
        used.push(code.to_string());
        Ok(())
    }
}

thread_local! {
    /// Each test runs on its own thread, so each has its own clock.
    static CLOCK: std::cell::Cell<i64> = const { std::cell::Cell::new(1_000_000) };
}

fn clock() -> i64 {
    CLOCK.with(|c| c.get())
}

fn later(secs: i64) {
    CLOCK.with(|c| c.set(c.get() + secs));
}

fn dir() -> tempfile::TempDir {
    tempfile::tempdir().unwrap()
}

fn guard_on(d: &Path, mode: &str, hours: u64) -> Guard {
    let g = Guard::with_clock(d, clock);
    g.set(
        Who::Here,
        &json!({"on": true, "mode": mode, "hours": hours}),
        &Site::new(),
    )
    .unwrap();
    g
}

#[test]
fn off_by_default_lets_every_command_through() {
    let d = dir();
    let g = Guard::new(d.path());
    assert!(!g.setting().on);
    assert!(g.admit("dev", &Conn::default()).is_ok());
}

#[test]
fn guarded_machine_refuses_before_the_code_and_opens_after_a_right_one() {
    let d = dir();
    let g = guard_on(d.path(), "every", 8);
    let site = Site::new();
    let conn = Conn::default();
    let e = g.admit("dev", &conn).unwrap_err();
    assert!(e.starts_with(NEEDED), "{e}");
    // A wrong code and a malformed one are refused; the connection stays closed.
    assert!(
        g.submit("dev", &conn, &json!({"code": "654321"}), &site)
            .is_err()
    );
    assert!(
        g.submit("dev", &conn, &json!({"code": "12a456"}), &site)
            .is_err()
    );
    assert!(g.admit("dev", &conn).is_err());
    assert!(
        g.submit("dev", &conn, &json!({"code": "123 456"}), &site)
            .is_ok()
    );
    assert!(g.admit("dev", &conn).is_ok());
    // `every`: a new connection asks again, and the used code is not taken twice.
    let next = Conn::default();
    assert!(g.admit("dev", &next).is_err());
    assert!(
        g.submit("dev", &next, &json!({"code": "123456"}), &site)
            .is_err()
    );
}

#[test]
fn hours_mode_remembers_the_device_for_the_set_time_only() {
    let d = dir();
    let g = guard_on(d.path(), "hours", 2);
    let site = Site::new();
    g.submit("dev", &Conn::default(), &json!({"code": "123456"}), &site)
        .unwrap();
    later(3600);
    assert!(g.admit("dev", &Conn::default()).is_ok());
    // Another device is not let in by this one's code.
    assert!(g.admit("other", &Conn::default()).is_err());
    later(3601);
    assert!(g.admit("dev", &Conn::default()).is_err());
}

#[test]
fn session_mode_lasts_while_the_device_stays_connected() {
    let d = dir();
    let g = guard_on(d.path(), "session", 8);
    let site = Site::new();
    g.connected("dev");
    let conn = Conn::default();
    g.submit("dev", &conn, &json!({"code": "123456"}), &site)
        .unwrap();
    // A second link of the same device while the first is open.
    g.connected("dev");
    assert!(g.admit("dev", &Conn::default()).is_ok());
    g.disconnected("dev");
    g.disconnected("dev");
    // A short drop comes back without a code; a long absence asks again.
    later(30);
    assert!(g.admit("dev", &Conn::default()).is_ok());
    later(SESSION_GRACE + 1);
    assert!(g.admit("dev", &Conn::default()).is_err());
}

#[test]
fn a_restart_asks_again() {
    let d = dir();
    let g = guard_on(d.path(), "hours", 8);
    g.submit(
        "dev",
        &Conn::default(),
        &json!({"code": "123456"}),
        &Site::new(),
    )
    .unwrap();
    let after = Guard::with_clock(d.path(), clock);
    assert!(after.setting().on);
    assert!(after.admit("dev", &Conn::default()).is_err());
}

#[test]
fn site_unreachable_keeps_the_machine_closed() {
    let d = dir();
    let g = guard_on(d.path(), "hours", 8);
    let down = Site {
        up: false,
        ..Site::new()
    };
    let conn = Conn::default();
    let e = g
        .submit("dev", &conn, &json!({"code": "123456"}), &down)
        .unwrap_err();
    assert!(e.contains("reached"), "{e}");
    assert!(g.admit("dev", &conn).is_err());
}

#[test]
fn local_off_needs_no_code_and_no_site() {
    let d = dir();
    let g = guard_on(d.path(), "hours", 8);
    let down = Site {
        up: false,
        ..Site::new()
    };
    let now = g.set(Who::Here, &json!({"on": false}), &down).unwrap();
    assert_eq!(now["on"], false);
    assert!(!Setting::read(d.path()).on);
    assert!(g.admit("dev", &Conn::default()).is_ok());
}

#[test]
fn turning_on_needs_two_step_on_the_account() {
    let d = dir();
    let g = Guard::new(d.path());
    let no = Site {
        two_step: false,
        ..Site::new()
    };
    let e = g.set(Who::Here, &json!({"on": true}), &no).unwrap_err();
    assert!(e.contains("jagnar.com/account/two-step"), "{e}");
    let down = Site {
        up: false,
        ..Site::new()
    };
    assert!(g.set(Who::Here, &json!({"on": true}), &down).is_err());
    assert!(!g.setting().on);
}

#[test]
fn a_change_from_another_device_needs_a_right_code_and_paired_computers_never_change_it() {
    let d = dir();
    let g = guard_on(d.path(), "hours", 8);
    let site = Site::new();
    assert!(g.set(Who::Device, &json!({"on": false}), &site).is_err());
    assert!(
        g.set(Who::Device, &json!({"on": false, "code": "000000"}), &site)
            .is_err()
    );
    assert!(g.setting().on);
    assert!(
        g.set(Who::Paired, &json!({"on": false, "code": "123456"}), &site)
            .is_err()
    );
    assert!(g.setting().on);
    let now = g
        .set(Who::Device, &json!({"on": false, "code": "123456"}), &site)
        .unwrap();
    assert_eq!(now["on"], false);
}

#[test]
fn turning_off_forgets_the_passes() {
    let d = dir();
    let g = guard_on(d.path(), "hours", 8);
    g.submit(
        "dev",
        &Conn::default(),
        &json!({"code": "123456"}),
        &Site::new(),
    )
    .unwrap();
    g.set(Who::Here, &json!({"on": false}), &Site::new())
        .unwrap();
    g.set(Who::Here, &json!({"on": true}), &Site::new())
        .unwrap();
    assert!(g.admit("dev", &Conn::default()).is_err());
}

#[test]
fn bad_settings_are_refused() {
    let d = dir();
    let g = Guard::new(d.path());
    assert!(
        g.set(Who::Here, &json!({"mode": "sometimes"}), &Site::new())
            .is_err()
    );
    assert!(
        g.set(Who::Here, &json!({"hours": 0}), &Site::new())
            .is_err()
    );
    assert!(
        g.set(Who::Here, &json!({"hours": 100000}), &Site::new())
            .is_err()
    );
}
