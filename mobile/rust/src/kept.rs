//! The phone's kept sign-in in memory, as the app handed it in from its secret store (api/account.rs); each change
//! goes back to the app on its stream, to be written there.

use crate::account::{Accounts, KeptStore};
use crate::api::account::{KEPT_PREFIX, KeptChange};
use crate::frb_generated::StreamSink;
use std::collections::BTreeMap;
use std::sync::{Mutex, OnceLock};

/// The kept items in memory, each change told to the app.
#[derive(Default)]
pub(crate) struct PhoneKeep {
    pub(crate) items: Mutex<BTreeMap<String, String>>,
    pub(crate) changes: Mutex<Option<StreamSink<KeptChange>>>,
}

impl PhoneKeep {
    fn tell(&self, name: String, value: Option<String>) -> Result<(), String> {
        let sink = self.changes.lock().unwrap_or_else(|e| e.into_inner());
        match sink.as_ref() {
            Some(s) => s
                .add(KeptChange { name, value })
                .map_err(|_| "The app's secret store is not listening.".to_string()),
            None => Err("The app's secret store is not ready.".into()),
        }
    }
}

/// The store account.rs keeps the sign-in in: the shared items, keyed `account:<site>`.
struct Given;

impl KeptStore for Given {
    fn read(&self, site: &str) -> Option<String> {
        keep()
            .items
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&format!("{KEPT_PREFIX}{site}"))
            .cloned()
    }

    fn write(&self, site: &str, text: &str) -> Result<(), String> {
        let name = format!("{KEPT_PREFIX}{site}");
        keep()
            .items
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(name.clone(), text.to_string());
        keep().tell(name, Some(text.to_string()))
    }

    fn delete(&self, site: &str) -> Result<(), String> {
        let name = format!("{KEPT_PREFIX}{site}");
        keep()
            .items
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&name);
        keep().tell(name, None)
    }
}

impl PhoneKeep {
    /// A kept item by its whole name (the device's key and trust, PLAN-ACCOUNT-DEVICES 8).
    pub(crate) fn get(&self, name: &str) -> Option<String> {
        self.items
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(name)
            .cloned()
    }

    /// Keeps (or with `None` deletes) an item by its whole name, and tells the app to write it. Nothing changes while
    /// the app's store is not listening: a key kept only in memory would be lost at the next start.
    pub(crate) fn put(&self, name: &str, value: Option<&str>) -> Result<(), String> {
        let sink = self.changes.lock().unwrap_or_else(|e| e.into_inner());
        let sink = sink
            .as_ref()
            .ok_or("The app's secret store is not ready.")?;
        {
            let mut items = self.items.lock().unwrap_or_else(|e| e.into_inner());
            match value {
                Some(v) => items.insert(name.to_string(), v.to_string()),
                None => items.remove(name),
            };
        }
        sink.add(KeptChange {
            name: name.to_string(),
            value: value.map(str::to_string),
        })
        .map_err(|_| "The app's secret store is not listening.".to_string())
    }
}

pub(crate) fn keep() -> &'static PhoneKeep {
    static KEEP: OnceLock<PhoneKeep> = OnceLock::new();
    KEEP.get_or_init(PhoneKeep::default)
}

pub(crate) fn accounts() -> &'static Accounts {
    static ACCOUNTS: OnceLock<Accounts> = OnceLock::new();
    ACCOUNTS.get_or_init(|| Accounts::given(Box::new(Given)))
}
