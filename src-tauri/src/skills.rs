//! Stage K (docs/PLAN-TASKS.md): skills, the workflows the owner taught Jagnar.
//!
//! A skill is an entry of the user's memory (kind "skill", About me): it is account memory, so it follows the owner
//! to their other machines through the memory disk. Its title is the skill's name; its text is the steps in plain
//! words, then two lines Jagnar keeps:
//!
//! ```text
//! Allowed without asking: send, delete
//! Runs: 3 (proven: 1)
//! ```
//!
//! A skill Jagnar wrote (from a lesson) arrives as a suggestion; only the owner makes it active (nothing learned is a
//! rule). What a skill may do without asking is EARNED: only after a proven run can the owner allow it, one kind of act
//! at a time. A payment is never allowed: Jagnar leaves the pay button to the owner's own touch.
//!
//! Saved sign-ins live here too (K3): per site, in the credential store; Jagnar types them itself into the right page
//! and the value never reaches a model, a log or a job's story.

use crate::memory::{self, Entry};
use crate::store::Db;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// What a question step can be for (the model names it as "why").
/// "sign_in": the press that completes a saved sign-in Jagnar typed in this job (it goes ahead on that site only).
/// "access": grants access, sends an invite, makes a key or password, changes account or security settings.
pub const WHYS: [&str; 11] = [
    "send", "post", "add", "delete", "submit", "close", "sign_up", "sign_in", "access", "pay",
    "other",
];
/// How often a voice act is asked before it is done (PLAN-VOICE-HANDS step 4): 0 done plainly (click, type, scroll,
/// open: acts with no why), 1 one clear yes (send, post, add, submit, close, sign in elsewhere, delete to a bin, and a
/// question Jagnar cannot name), 2 asked twice (pay, buy, give access or change a password or security setting, sign up
/// or accept terms). What the pressed part's name says may raise it (screen_loop::act_level: "Delete permanently" is
/// 2). Chat keeps its own asks; only voice uses these levels.
pub fn risk_level(why: &str) -> u8 {
    match why {
        "" => 0,
        "pay" | "access" | "sign_up" => 2,
        _ => 1,
    }
}

/// What a skill can earn: everything but a payment, access and "other" (a question Jagnar cannot name is always
/// asked).
pub const EARNABLE: [&str; 7] = [
    "send", "post", "add", "delete", "submit", "close", "sign_up",
];
const ALLOW_LINE: &str = "Allowed without asking:";
const RUNS_LINE: &str = "Runs:";
/// Room for the steps (the memory entry holds 4000 characters; the kept lines need the rest).
pub const MAX_STEPS: usize = 3600;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Skill {
    pub id: String,
    pub name: String,
    pub steps: String,
    /// The kinds of act it may do without asking (from EARNABLE).
    pub allow: Vec<String>,
    pub runs: u32,
    pub proven: u32,
    /// "active", or "suggested" (written by Jagnar from a lesson, waiting for the owner).
    pub status: String,
    /// "user" or "agent" (Jagnar wrote it).
    pub source: String,
    #[serde(rename = "updatedAt")]
    pub updated_at: i64,
}

/// A skill read from its memory entry (the kept lines at the end of its text).
pub fn from_entry(e: &Entry) -> Skill {
    let mut allow = Vec::new();
    let (mut runs, mut proven) = (0, 0);
    let mut lines: Vec<&str> = e.body.lines().collect();
    while let Some(last) = lines.last() {
        let t = last.trim();
        if let Some(rest) = t.strip_prefix(ALLOW_LINE) {
            allow = rest
                .split(',')
                .map(|w| w.trim().to_lowercase())
                .filter(|w| EARNABLE.contains(&w.as_str()))
                .collect();
        } else if let Some(rest) = t.strip_prefix(RUNS_LINE) {
            let nums: Vec<u32> = rest
                .split(|c: char| !c.is_ascii_digit())
                .filter_map(|n| n.parse().ok())
                .collect();
            runs = nums.first().copied().unwrap_or(0);
            proven = nums.get(1).copied().unwrap_or(0).min(runs);
        } else if !t.is_empty() {
            break;
        }
        lines.pop();
    }
    allow.dedup();
    Skill {
        id: e.id.clone(),
        name: e.title.clone(),
        steps: lines.join("\n").trim().to_string(),
        allow,
        runs,
        proven,
        status: e.status.clone(),
        source: e.source.clone(),
        updated_at: e.updated_at,
    }
}

/// The skill's text as kept in its memory entry.
pub fn body(s: &Skill) -> String {
    let mut out = s.steps.trim().to_string();
    let mut kept = Vec::new();
    if !s.allow.is_empty() {
        kept.push(format!("{ALLOW_LINE} {}", s.allow.join(", ")));
    }
    if s.runs > 0 {
        kept.push(format!("{RUNS_LINE} {} (proven: {})", s.runs, s.proven));
    }
    if !kept.is_empty() {
        out.push_str("\n\n");
        out.push_str(&kept.join("\n"));
    }
    out
}

fn entry_of(s: &Skill) -> Entry {
    Entry {
        id: s.id.clone(),
        kind: "skill".into(),
        part: "me".into(),
        scope: String::new(),
        title: s.name.trim().to_string(),
        body: body(s),
        tags: String::new(),
        status: s.status.clone(),
        source: s.source.clone(),
        created_at: 0,
        updated_at: 0,
        uses: 0,
    }
}

/// Every skill, active ones only unless `suggested`.
pub fn list(db: &Db, suggested: bool) -> Result<Vec<Skill>, String> {
    let mut out: Vec<Skill> = memory::list(db, None, suggested)?
        .iter()
        .filter(|e| e.kind == "skill")
        .map(from_entry)
        .collect();
    out.sort_by_key(|s| s.name.to_lowercase());
    Ok(out)
}

pub fn get(db: &Db, id: &str) -> Result<Skill, String> {
    let e = memory::get(db, id)?;
    if e.kind != "skill" {
        return Err("That is not a skill.".into());
    }
    Ok(from_entry(&e))
}

/// The active skill with this name (any letter case, spaces trimmed), if there is one.
pub fn find(db: &Db, name: &str) -> Result<Option<Skill>, String> {
    let want = name.trim().to_lowercase();
    if want.is_empty() {
        return Ok(None);
    }
    Ok(list(db, false)?
        .into_iter()
        .find(|s| s.name.trim().to_lowercase() == want))
}

fn checked_steps(steps: &str) -> Result<String, String> {
    let steps = steps.trim();
    if steps.is_empty() {
        return Err("A skill needs its steps in words.".into());
    }
    if steps.chars().count() > MAX_STEPS {
        return Err(format!(
            "A skill's steps are at most {MAX_STEPS} characters; split it into two skills."
        ));
    }
    // A line that looks like a kept line would be read back as one.
    if steps
        .lines()
        .any(|l| l.trim().starts_with(ALLOW_LINE) || l.trim().starts_with(RUNS_LINE))
    {
        return Err(format!(
            "The steps cannot have a line starting \"{ALLOW_LINE}\" or \"{RUNS_LINE}\": Jagnar keeps those itself."
        ));
    }
    Ok(steps.to_string())
}

/// Adds a skill (no id) or changes its name and steps; what it earned (allowed acts, runs) stays. The owner's own
/// save makes a suggested skill active; `by_jagnar` keeps a new one a suggestion.
pub fn save(db: &Db, id: &str, name: &str, steps: &str, by_jagnar: bool) -> Result<Skill, String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("Give the skill a name.".into());
    }
    let steps = checked_steps(steps)?;
    if let Some(other) = list(db, true)?
        .into_iter()
        .find(|s| s.id != id && s.name.trim().to_lowercase() == name.to_lowercase())
    {
        return Err(format!(
            "There is already a skill named \"{}\"; choose another name.",
            other.name
        ));
    }
    let mut s = if id.is_empty() {
        Skill {
            id: String::new(),
            name: String::new(),
            steps: String::new(),
            allow: vec![],
            runs: 0,
            proven: 0,
            status: if by_jagnar { "suggested" } else { "active" }.into(),
            source: if by_jagnar { "agent" } else { "user" }.into(),
            updated_at: 0,
        }
    } else {
        get(db, id)?
    };
    s.name = name.to_string();
    s.steps = steps;
    if !id.is_empty() && !by_jagnar {
        s.status = "active".into();
    }
    Ok(from_entry(&memory::save(db, &entry_of(&s))?))
}

/// Keeps a skill's earned lines as they are now (runs, allowed acts), without changing who approved it.
fn keep(db: &Db, s: &Skill) -> Result<Skill, String> {
    Ok(from_entry(&memory::save(db, &entry_of(s))?))
}

/// The owner's choice of what the skill may do without asking. Only a skill with a proven run can be allowed
/// anything; a payment never.
pub fn set_allow(db: &Db, id: &str, allow: &[String]) -> Result<Skill, String> {
    let mut s = get(db, id)?;
    let mut want: Vec<String> = Vec::new();
    for a in allow {
        let a = a.trim().to_lowercase();
        if a == "pay" {
            return Err("Payments are never done by Jagnar, not even by a trained skill: it stops at the pay button and leaves it to you.".into());
        }
        if !EARNABLE.contains(&a.as_str()) {
            return Err(format!("\"{a}\" is not something a skill can be allowed."));
        }
        if !want.contains(&a) {
            want.push(a);
        }
    }
    if !want.is_empty() && s.proven == 0 {
        return Err("A skill earns this after a proven run: let it run once, check what it did, and mark the run as proven first.".into());
    }
    if s.status != "active" {
        return Err("Approve the skill first.".into());
    }
    s.allow = want;
    keep(db, &s)
}

/// A run of the skill ended (a screen job that used it). `done`: it reached its goal.
pub fn ran(db: &Db, id: &str) -> Result<Skill, String> {
    let mut s = get(db, id)?;
    s.runs = s.runs.saturating_add(1);
    keep(db, &s)
}

/// The owner checked a run and says it went right.
pub fn mark_proven(db: &Db, id: &str) -> Result<Skill, String> {
    let mut s = get(db, id)?;
    if s.runs == 0 {
        return Err("The skill has not run yet: practise it once first.".into());
    }
    s.proven = (s.proven + 1).min(s.runs);
    keep(db, &s)
}

/// Approves a skill Jagnar wrote (it becomes usable by the voice).
pub fn approve(db: &Db, id: &str) -> Result<Skill, String> {
    get(db, id)?;
    memory::approve(db, &[id.to_string()]);
    get(db, id)
}

pub fn remove(db: &Db, id: &str) -> Result<(), String> {
    get(db, id)?;
    memory::delete(db, id)
}

/// The skill as the screen model reads it with a job.
pub fn for_prompt(s: &Skill) -> String {
    format!(
        "The user taught you a skill for this, \"{}\". Its steps (the way the user does it; follow them, but the screen decides each act, and the goal's own details win):\n{}",
        s.name,
        s.steps.trim()
    )
}

/// One line per active skill for the voice model: its name and first step line.
pub fn names_for_voice(db: &Db) -> Vec<String> {
    list(db, false)
        .unwrap_or_default()
        .iter()
        .take(30)
        .map(|s| {
            let first: String = s
                .steps
                .lines()
                .find(|l| !l.trim().is_empty())
                .unwrap_or("")
                .trim()
                .chars()
                .take(100)
                .collect();
            format!("\"{}\": {first}", s.name)
        })
        .collect()
}

/// Whether a question step for `why` may go ahead without asking because the skill earned it.
pub fn allows(s: &Skill, why: &str) -> bool {
    why != "pay" && s.status == "active" && s.proven > 0 && s.allow.iter().any(|a| a == why)
}

// ---- K3: saved sign-ins -------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct Login {
    user: String,
    password: String,
}

fn login_key(site: &str) -> String {
    format!("login:{site}")
}

/// The site part of an address: "https://www.Example.com:8080/a" -> "example.com"; "" when it is not an address.
pub fn host_of(address: &str) -> String {
    let t = address.trim().to_lowercase();
    let t = t.split_once("://").map_or(t.as_str(), |(_, rest)| rest);
    let host = t
        .split(['/', '?', '#'])
        .next()
        .unwrap_or("")
        .rsplit('@')
        .next()
        .unwrap_or("");
    let host = host.split(':').next().unwrap_or("");
    let host = host.strip_prefix("www.").unwrap_or(host);
    let ok = !host.is_empty()
        && host.contains('.')
        && !host.starts_with('.')
        && !host.ends_with('.')
        && host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-');
    let local = host == "localhost";
    if ok || local {
        host.to_string()
    } else {
        String::new()
    }
}

fn sites_key() -> &'static str {
    "login-sites"
}

fn sites() -> Vec<String> {
    crate::secrets::store::read(sites_key())
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

fn save_sites(list: &[String]) -> Result<(), String> {
    if list.is_empty() {
        return crate::secrets::store::delete(sites_key());
    }
    crate::secrets::store::write(
        sites_key(),
        &serde_json::to_string(list).map_err(|e| e.to_string())?,
    )
}

/// The saved sign-ins: site and user name only (a password never leaves the store).
pub fn logins() -> Vec<Value> {
    sites()
        .into_iter()
        .map(|site| {
            let user = crate::secrets::store::read(&login_key(&site))
                .and_then(|t| serde_json::from_str::<Login>(&t).ok())
                .map(|l| l.user)
                .unwrap_or_default();
            json!({"site": site, "user": user})
        })
        .collect()
}

/// Saves the sign-in for a site (the owner typed it in Settings). An empty password keeps the one saved before.
pub fn login_set(site: &str, user: &str, password: &str) -> Result<String, String> {
    let site = host_of(site);
    if site.is_empty() {
        return Err("Give the site's address, for example example.com.".into());
    }
    if crate::secrets::kind() == "environment" {
        return Err(
            "Sign-ins need the system's credential store, which this machine does not have.".into(),
        );
    }
    let old = crate::secrets::store::read(&login_key(&site))
        .and_then(|t| serde_json::from_str::<Login>(&t).ok());
    let password = if password.is_empty() {
        match old {
            Some(o) if !o.password.is_empty() => o.password,
            _ => return Err("Type the password for this site.".into()),
        }
    } else {
        password.to_string()
    };
    let l = Login {
        user: user.trim().to_string(),
        password,
    };
    crate::secrets::store::write(
        &login_key(&site),
        &serde_json::to_string(&l).map_err(|e| e.to_string())?,
    )?;
    let mut all = sites();
    if !all.contains(&site) {
        all.push(site.clone());
        all.sort();
        save_sites(&all)?;
    }
    Ok(site)
}

pub fn login_remove(site: &str) -> Result<(), String> {
    let site = host_of(site);
    let _ = crate::secrets::store::delete(&login_key(&site));
    let mut all = sites();
    all.retain(|s| s != &site);
    save_sites(&all)
}

/// The saved value for a site: "user" or "password". Only for the screen job's own typing.
pub(crate) fn login_value(site: &str, field: &str) -> Option<String> {
    let l: Login =
        serde_json::from_str(&crate::secrets::store::read(&login_key(&host_of(site)))?).ok()?;
    let v = match field {
        "user" => l.user,
        "password" => l.password,
        _ => return None,
    };
    (!v.is_empty()).then_some(v)
}

// ---- Voice hands step 6: saved cards ------------------------------------------------------------------------------
// A card is kept like a password: its number, expiry and security code in the credential store, typed by Jagnar with
// `fill card`; a model only ever sees "card ending 4417" and the name the owner gave it.

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct Card {
    holder: String,
    number: String,
    /// "MM/YY".
    expiry: String,
    cvc: String,
}

/// What a card is called (not secret): kept in one list, the card itself under `card:{id}`.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct CardName {
    id: String,
    label: String,
    end: String,
}

fn cards_key() -> &'static str {
    "cards"
}

fn card_key(id: &str) -> String {
    format!("card:{id}")
}

fn card_list() -> Vec<CardName> {
    crate::secrets::store::read(cards_key())
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

fn save_card_list(list: &[CardName]) -> Result<(), String> {
    if list.is_empty() {
        return crate::secrets::store::delete(cards_key());
    }
    crate::secrets::store::write(
        cards_key(),
        &serde_json::to_string(list).map_err(|e| e.to_string())?,
    )
}

/// The digits of a card number as typed ("4111 1111-1111 1111"), or None when it is no card number (12 to 19 digits
/// that pass the Luhn check).
pub(crate) fn card_digits(number: &str) -> Option<String> {
    let d: String = number.chars().filter(|c| c.is_ascii_digit()).collect();
    let others = number
        .chars()
        .any(|c| !c.is_ascii_digit() && !matches!(c, ' ' | '-'));
    (!others && (12..=19).contains(&d.len()) && luhn(&d)).then_some(d)
}

/// The Luhn check every card number passes.
pub(crate) fn luhn(digits: &str) -> bool {
    let mut sum = 0;
    for (i, c) in digits.chars().rev().enumerate() {
        let Some(mut d) = c.to_digit(10) else {
            return false;
        };
        if i % 2 == 1 {
            d *= 2;
            if d > 9 {
                d -= 9;
            }
        }
        sum += d;
    }
    !digits.is_empty() && sum % 10 == 0
}

/// An expiry as "MM/YY" from "08/28", "8/2028", "0828" or "08-28".
fn expiry_of(text: &str) -> Option<String> {
    let parts: Vec<&str> = text
        .split(|c: char| !c.is_ascii_digit())
        .filter(|p| !p.is_empty())
        .collect();
    let (m, y) = match parts.as_slice() {
        [both] if both.len() == 4 => (&both[..2], &both[2..]),
        [m, y] => (*m, *y),
        _ => return None,
    };
    let m: u32 = m.parse().ok()?;
    let y: u32 = y.parse().ok()?;
    let y = match y {
        0..=99 => y,
        2000..=2099 => y - 2000,
        _ => return None,
    };
    (1..=12).contains(&m).then(|| format!("{m:02}/{y:02}"))
}

/// The saved cards for Settings: id, name, last four digits and expiry (never the number or security code).
pub fn cards() -> Vec<Value> {
    card_list()
        .into_iter()
        .map(|c| {
            let expiry = crate::secrets::store::read(&card_key(&c.id))
                .and_then(|t| serde_json::from_str::<Card>(&t).ok())
                .map(|k| k.expiry)
                .unwrap_or_default();
            json!({"id": c.id, "label": c.label, "end": c.end, "expiry": expiry})
        })
        .collect()
}

/// How a model knows the saved cards: "card ending 4417 (Visa)", nothing more.
pub fn card_names() -> Vec<String> {
    card_list()
        .into_iter()
        .map(|c| {
            if c.label.trim().is_empty() {
                format!("card ending {}", c.end)
            } else {
                format!("card ending {} ({})", c.end, c.label.trim())
            }
        })
        .collect()
}

/// Saves a card the owner typed in Settings. `id` empty = a new card; for a saved one, an empty number or security
/// code keeps the one saved before.
pub fn card_set(
    id: &str,
    label: &str,
    holder: &str,
    number: &str,
    expiry: &str,
    cvc: &str,
) -> Result<Value, String> {
    if crate::secrets::kind() == "environment" {
        return Err(
            "Cards need the system's credential store, which this machine does not have.".into(),
        );
    }
    let mut list = card_list();
    let old = list
        .iter()
        .position(|c| !id.is_empty() && c.id == id)
        .and_then(|i| {
            crate::secrets::store::read(&card_key(&list[i].id))
                .and_then(|t| serde_json::from_str::<Card>(&t).ok())
                .map(|k| (i, k))
        });
    if !id.is_empty() && old.is_none() {
        return Err("That card is no longer saved.".into());
    }
    let number = match (number.trim(), &old) {
        ("", Some((_, k))) => k.number.clone(),
        (n, _) => card_digits(n).ok_or("That is not a card number (check the digits).")?,
    };
    let expiry = expiry_of(expiry).ok_or("Give the expiry as MM/YY, for example 08/28.")?;
    let cvc = match (cvc.trim(), &old) {
        ("", Some((_, k))) => k.cvc.clone(),
        (c, _) if (3..=4).contains(&c.len()) && c.chars().all(|d| d.is_ascii_digit()) => {
            c.to_string()
        }
        _ => return Err("The security code is the 3 or 4 digits on the card.".into()),
    };
    let card = Card {
        holder: holder.trim().to_string(),
        number,
        expiry,
        cvc,
    };
    let end = card.number[card.number.len() - 4..].to_string();
    let id = match &old {
        Some((i, _)) => list[*i].id.clone(),
        None => format!("c{}", crate::llm::short_id()),
    };
    crate::secrets::store::write(
        &card_key(&id),
        &serde_json::to_string(&card).map_err(|e| e.to_string())?,
    )?;
    let name = CardName {
        id: id.clone(),
        label: label.trim().to_string(),
        end: end.clone(),
    };
    match old {
        Some((i, _)) => list[i] = name,
        None => list.push(name),
    }
    save_card_list(&list)?;
    Ok(json!({"id": id, "end": end}))
}

pub fn card_remove(id: &str) -> Result<(), String> {
    let _ = crate::secrets::store::delete(&card_key(id));
    let mut list = card_list();
    list.retain(|c| c.id != id);
    save_card_list(&list)
}

/// The fields `fill card` may type.
pub const CARD_FIELDS: [&str; 6] = ["number", "expiry", "month", "year", "cvc", "name"];

/// The value of one field of a saved card, for the screen job's own typing. `end`: the card's last four digits, or
/// empty when only one card is saved.
pub(crate) fn card_value(end: &str, field: &str) -> Result<String, String> {
    let list = card_list();
    let end = end.trim();
    let pick: Vec<&CardName> = list
        .iter()
        .filter(|c| end.is_empty() || c.end == end)
        .collect();
    let c = match pick.as_slice() {
        [one] => *one,
        [] if list.is_empty() => {
            return Err("No card is saved: ask the user to fill in the card, or to save it in Settings, Voice, Saved cards.".into());
        }
        [] => return Err(format!("No saved card ends in {end}.")),
        _ => {
            return Err(
                "Several cards are saved: name the card by its last four digits (fill card 5 number 4417)."
                    .into(),
            );
        }
    };
    let k: Card = crate::secrets::store::read(&card_key(&c.id))
        .and_then(|t| serde_json::from_str(&t).ok())
        .ok_or("The saved card could not be read from the credential store.")?;
    card_field(&k, field)
}

fn card_field(k: &Card, field: &str) -> Result<String, String> {
    let (m, y) = k.expiry.split_once('/').unwrap_or(("", ""));
    let v = match field {
        "number" => k.number.clone(),
        "expiry" => k.expiry.clone(),
        "month" => m.to_string(),
        "year" => format!("20{y}"),
        "cvc" => k.cvc.clone(),
        "name" => k.holder.clone(),
        other => {
            return Err(format!(
                "A card has no field \"{other}\" (number, expiry, month, year, cvc, name)."
            ));
        }
    };
    if v.is_empty() {
        return Err(format!("The saved card has no {field}."));
    }
    Ok(v)
}

/// Whether the front browser window shows `site` now: the sites in its address bar (and the page part, which the
/// browser itself fills with the address) must all be that site or a part of it, and there must be at least one.
/// A page cannot fake the browser's own address bar; a field on the page that merely holds an address is not read.
pub fn front_page_is(seen: &crate::screen::Seen, site: &str) -> Result<(), String> {
    let site = host_of(site);
    if site.is_empty() {
        return Err("No site was named for the sign-in.".into());
    }
    let shown = front_sites(seen);
    if shown.is_empty() {
        return Err(format!(
            "I could not read the browser's address bar, so I did not type the saved sign-in for {site}."
        ));
    }
    let fits = |h: &String| *h == site || h.ends_with(&format!(".{site}"));
    if let Some(other) = shown.iter().find(|h| !fits(h)) {
        return Err(format!(
            "The page is {other}, not {site}, so I did not type the saved sign-in."
        ));
    }
    Ok(())
}

/// The sites the front browser window shows in its own address bar (and its page part); empty when none can be read
/// (not a browser, or its address bar is not in the look).
pub fn front_sites(seen: &crate::screen::Seen) -> Vec<String> {
    let front = seen
        .windows
        .iter()
        .find(|w| w.focused)
        .or_else(|| seen.windows.first())
        .map(|w| w.id);
    // The page's own area: a field inside it is the page's, whatever it is named.
    let pages: Vec<&crate::screen::Rect> = seen
        .elements
        .iter()
        .filter(|e| Some(e.window) == front && e.role == "document" && e.rect.width > 0)
        .map(|e| &e.rect)
        .collect();
    let in_page = |r: &crate::screen::Rect| {
        let (x, y) = (r.x + r.width / 2, r.y + r.height / 2);
        pages
            .iter()
            .any(|p| x >= p.x && x < p.x + p.width && y >= p.y && y < p.y + p.height)
    };
    let mut shown: Vec<String> = Vec::new();
    for e in &seen.elements {
        if Some(e.window) != front {
            continue;
        }
        let name = e.name.to_lowercase();
        // Chrome/Edge "Address and search bar", Firefox "Search or enter address", Safari "smart search field".
        let address_bar = (e.role == "edit" || e.role == "combo box")
            && (name.contains("address")
                || name.contains("url")
                || name.contains("location")
                || name.contains("smart search"))
            && !in_page(&e.rect);
        if address_bar || e.role == "document" {
            let h = host_of(&e.value);
            if !h.is_empty() {
                shown.push(h);
            }
        }
    }
    shown.sort();
    shown.dedup();
    shown
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::screen::{Element, Rect, Seen, Window};

    fn db() -> Db {
        Db::open_in_memory().unwrap()
    }

    #[test]
    fn the_kept_lines_go_round() {
        let s = Skill {
            id: "x".into(),
            name: "Weekly report".into(),
            steps: "1. Open the sheet.\n2. Copy the totals.".into(),
            allow: vec!["send".into(), "delete".into()],
            runs: 3,
            proven: 1,
            status: "active".into(),
            source: "user".into(),
            updated_at: 0,
        };
        let e = entry_of(&s);
        assert!(
            e.body
                .ends_with("Allowed without asking: send, delete\nRuns: 3 (proven: 1)")
        );
        let back = from_entry(&e);
        assert_eq!(back.steps, s.steps);
        assert_eq!(back.allow, s.allow);
        assert_eq!((back.runs, back.proven), (3, 1));
        // A hand-edited line with a payment in it is not read as allowed.
        let mut e2 = e.clone();
        e2.body = "Open it.\n\nAllowed without asking: pay, send\nRuns: 1 (proven: 5)".into();
        let b2 = from_entry(&e2);
        assert_eq!(b2.allow, vec!["send".to_string()]);
        assert_eq!((b2.runs, b2.proven), (1, 1));
    }

    #[test]
    fn permissions_are_earned_and_payments_never() {
        let db = db();
        let s = save(&db, "", "Pay the bill", "1. Open the bank.", false).unwrap();
        assert_eq!(s.status, "active");
        assert!(
            set_allow(&db, &s.id, &["send".into()])
                .unwrap_err()
                .contains("proven")
        );
        assert!(mark_proven(&db, &s.id).is_err());
        ran(&db, &s.id).unwrap();
        let s = mark_proven(&db, &s.id).unwrap();
        assert_eq!((s.runs, s.proven), (1, 1));
        assert!(
            set_allow(&db, &s.id, &["pay".into()])
                .unwrap_err()
                .contains("never")
        );
        let s = set_allow(&db, &s.id, &["send".into(), "send".into()]).unwrap();
        assert_eq!(s.allow, vec!["send".to_string()]);
        assert!(allows(&s, "send"));
        assert!(!allows(&s, "pay"));
        assert!(!allows(&s, "delete"));
        // Renaming keeps what it earned.
        let s = save(
            &db,
            &s.id,
            "Pay the bill (bank)",
            "1. Open the bank site.",
            false,
        )
        .unwrap();
        assert_eq!((s.runs, s.proven, s.allow.len()), (1, 1, 1));
        // A skill is never a note for agents.
        let slice = memory::slice(&db, None, "bank bill pay", 4000, false).unwrap();
        assert!(slice.text.is_empty());
    }

    #[test]
    fn a_skill_jagnar_wrote_waits_for_the_owner() {
        let db = db();
        let s = save(&db, "", "Mail check", "1. Open mail.", true).unwrap();
        assert_eq!(s.status, "suggested");
        assert!(find(&db, "mail check").unwrap().is_none());
        assert!(
            save(&db, "", "MAIL CHECK", "x", false)
                .unwrap_err()
                .contains("already")
        );
        let s = approve(&db, &s.id).unwrap();
        assert_eq!(s.status, "active");
        assert_eq!(find(&db, " Mail Check ").unwrap().unwrap().id, s.id);
        assert!(save(&db, "", "Bad", "Runs: 4", false).is_err());
        remove(&db, &s.id).unwrap();
        assert!(list(&db, true).unwrap().is_empty());
    }

    #[test]
    fn hosts_are_read_plainly() {
        assert_eq!(host_of("https://www.Example.com:8080/a?b"), "example.com");
        assert_eq!(host_of("mail.example.com/inbox"), "mail.example.com");
        assert_eq!(host_of("http://user@evil.test@bank.com/"), "bank.com");
        assert_eq!(host_of("localhost:3000/login"), "localhost");
        assert_eq!(host_of("Search Google or type a URL"), "");
        assert_eq!(host_of(""), "");
    }

    fn part(window: u64, role: &str, name: &str, value: &str) -> Element {
        Element {
            window,
            role: role.into(),
            name: name.into(),
            value: value.into(),
            state: None,
            rect: Rect {
                x: 0,
                y: 0,
                width: 10,
                height: 10,
            },
            enabled: true,
            focused: false,
            password: false,
        }
    }

    fn seen(parts: Vec<Element>) -> Seen {
        Seen {
            screens: vec![],
            windows: vec![Window {
                id: 1,
                title: "Sign in".into(),
                app: "browser".into(),
                pid: 1,
                rect: Rect {
                    x: 0,
                    y: 0,
                    width: 100,
                    height: 100,
                },
                focused: true,
                minimized: false,
                maximized: false,
            }],
            elements: parts,
            notes: vec![],
        }
    }

    #[test]
    fn a_sign_in_is_typed_only_on_its_own_site() {
        let ok = seen(vec![part(
            1,
            "edit",
            "Address and search bar",
            "accounts.example.com/login",
        )]);
        assert!(front_page_is(&ok, "example.com").is_ok());
        let other = seen(vec![part(
            1,
            "edit",
            "Address and search bar",
            "example.com.evil.test/login",
        )]);
        assert!(
            front_page_is(&other, "example.com")
                .unwrap_err()
                .contains("evil.test")
        );
        // A field on the page holding the right address does not count; the address bar says otherwise.
        let faked = seen(vec![
            part(1, "edit", "Address field", "phish.test/login"),
            part(1, "edit", "Your bank", "https://example.com"),
        ]);
        assert!(front_page_is(&faked, "example.com").is_err());
        // No address bar at all: nothing is typed.
        let none = seen(vec![part(1, "edit", "Email", "me@example.com")]);
        assert!(
            front_page_is(&none, "example.com")
                .unwrap_err()
                .contains("could not read")
        );
        // Another window's address bar is not the front page.
        let behind = seen(vec![part(
            2,
            "edit",
            "Address and search bar",
            "example.com",
        )]);
        assert!(front_page_is(&behind, "example.com").is_err());
    }

    // Live run on the Mac 2026-12-07: Safari names its address bar "smart search field" and its page (document)
    // carries no address, so no saved sign-in was ever typed in Safari ("could not read the browser's address bar").
    #[test]
    fn safaris_address_bar_is_read_and_a_page_field_never_passes_for_it() {
        let at = |mut e: Element, x: i32, y: i32, width: i32, height: i32| {
            e.rect = Rect {
                x,
                y,
                width,
                height,
            };
            e
        };
        let page = || {
            at(
                part(1, "document", "Test Shop sign in", ""),
                390,
                212,
                1315,
                686,
            )
        };
        let bar = |v: &str| at(part(1, "edit", "smart search field", v), 805, 140, 478, 22);
        let safari = seen(vec![page(), bar("localhost:8765")]);
        assert!(front_page_is(&safari, "localhost").is_ok());
        assert!(front_page_is(&seen(vec![page(), bar("phish.test")]), "example.com").is_err());
        // A field inside the page with the browser's own name and the right address does not count.
        let fake = || {
            at(
                part(1, "edit", "smart search field", "example.com"),
                500,
                300,
                200,
                22,
            )
        };
        assert!(
            front_page_is(&seen(vec![page(), fake()]), "example.com")
                .unwrap_err()
                .contains("could not read")
        );
        assert!(
            front_page_is(
                &seen(vec![page(), fake(), bar("phish.test")]),
                "example.com"
            )
            .is_err()
        );
    }

    // PLAN-VOICE-HANDS step 6: a card is checked before it is saved, and typed field by field.
    #[test]
    fn cards_are_checked_and_read_field_by_field() {
        assert_eq!(
            card_digits("4111 1111-1111 1111").as_deref(),
            Some("4111111111111111")
        );
        assert_eq!(card_digits("4111 1111 1111 1112"), None);
        assert_eq!(card_digits("4111x1111x1111x1111"), None);
        assert_eq!(card_digits("4111"), None);
        assert!(luhn("378282246310005"));
        for (said, exp) in [
            ("08/28", Some("08/28")),
            ("8/2028", Some("08/28")),
            ("0828", Some("08/28")),
            ("08-28", Some("08/28")),
            ("13/28", None),
            ("tomorrow", None),
        ] {
            assert_eq!(expiry_of(said).as_deref(), exp, "{said}");
        }
        let k = Card {
            holder: "Test Customer".into(),
            number: "4111111111111111".into(),
            expiry: "08/28".into(),
            cvc: "123".into(),
        };
        let f = |field: &str| card_field(&k, field).unwrap();
        assert_eq!(
            [
                f("number"),
                f("expiry"),
                f("month"),
                f("year"),
                f("cvc"),
                f("name")
            ],
            [
                "4111111111111111",
                "08/28",
                "08",
                "2028",
                "123",
                "Test Customer"
            ]
        );
        assert!(card_field(&k, "pin").is_err());
    }
}
