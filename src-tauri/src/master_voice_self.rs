//! PLAN-SELF 5: the voice uses the chats' Jagnar tools. The window's voice asks This PC's master for the linked machines
//! (mcp_machines.rs), Jagnar's settings (mcp_settings.rs) and the user guide (mcp_help.rs); every answer is the same
//! text a chat gets. A command on another machine and a settings change come only after the user's spoken yes, which
//! the window's voice asks and checks (voice.svelte.ts); these commands answer only that window (gate.rs
//! own_window_only).

use super::Master;
use serde_json::{Map, Value, json};

impl Master {
    /// The voice's Jagnar commands; each answers `{"text": ...}`.
    pub(super) fn voice_self(&self, cmd: &str, args: &Value) -> Result<Value, String> {
        let key = args["key"].as_str().unwrap_or("");
        let text = match cmd {
            "voice_machines" => crate::mcp_machines::list_text(&self.machines_linked()),
            "voice_machine_files" => crate::mcp_machines::machine_files(&self.dir, args)?,
            "voice_machine_run" => crate::mcp_machines::machine_run(&self.dir, args)?,
            "voice_help" => crate::mcp_help::answer(args["question"].as_str().unwrap_or("")),
            "voice_settings_get" => {
                // Whether each model provider has a key, never the key itself.
                let all = crate::mcp_settings::with_key_presence(
                    self.settings_all()?,
                    crate::model_keys::has,
                );
                crate::mcp_settings::get_text(&all, key)?
            }
            // The change checked, nothing saved: what the voice asks the user about.
            "voice_settings_check" => {
                let c =
                    crate::mcp_settings::plan_change(&self.settings_all()?, key, &args["value"])?;
                format!("{}: {} -> {}", c.key, c.old, c.new)
            }
            "voice_settings_set" => {
                let c =
                    crate::mcp_settings::plan_change(&self.settings_all()?, key, &args["value"])?;
                match &c.target {
                    crate::mcp_settings::Target::Voice(values) => {
                        self.voice_set_values(values, true)?;
                    }
                    crate::mcp_settings::Target::App(top, value) => {
                        let mut values = Map::new();
                        values.insert(top.clone(), value.clone());
                        crate::settings::set_many(&self.db, &values)?;
                    }
                }
                crate::mcp_settings::changed_text(&c)
            }
            _ => return Err(format!("The voice does not know {cmd}.")),
        };
        Ok(json!({ "text": text }))
    }

    fn settings_all(&self) -> Result<Map<String, Value>, String> {
        crate::settings::get_all(&self.db)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn voice_value(m: &Master, name: &str) -> Value {
        m.voice_settings()[name].clone()
    }

    #[test]
    fn the_voice_reads_help_and_settings_like_a_chat_and_never_a_secret() {
        let data = tempfile::tempdir().unwrap();
        let m = Master::open(data.path()).unwrap();
        m.voice_set_values(
            json!({"stay": true, "sign": "ring", "cloudflare_token": "tok-123"})
                .as_object()
                .unwrap(),
            false,
        )
        .unwrap();
        let help = m
            .voice_self("voice_help", &json!({"question": "how do I run a plan"}))
            .unwrap();
        assert!(help["text"].as_str().unwrap().contains("Plans"), "{help}");
        let got = m
            .voice_self("voice_settings_get", &json!({"key": "voice"}))
            .unwrap();
        let text = got["text"].as_str().unwrap();
        assert!(text.contains("\"stay\":true"), "{text}");
        assert!(!text.contains("tok-123"), "{text}");
        let one = m
            .voice_self("voice_settings_get", &json!({"key": "voice.sign"}))
            .unwrap();
        assert!(
            one["text"]
                .as_str()
                .unwrap()
                .starts_with("voice.sign: \"ring\"")
        );
        assert!(m.voice_self("voice_nothing", &json!({})).is_err());
    }

    #[test]
    fn a_check_changes_nothing_and_a_set_changes_one_value_and_says_it_back() {
        let data = tempfile::tempdir().unwrap();
        let m = Master::open(data.path()).unwrap();
        m.voice_set_values(
            json!({"stay": true, "sign": "ring"}).as_object().unwrap(),
            false,
        )
        .unwrap();
        let checked = m
            .voice_self(
                "voice_settings_check",
                &json!({"key": "voice.stay", "value": false}),
            )
            .unwrap();
        assert_eq!(checked["text"], "voice.stay: true -> false");
        assert_eq!(voice_value(&m, "stay"), json!(true));
        let set = m
            .voice_self(
                "voice_settings_set",
                &json!({"key": "voice.sign", "value": "bubble"}),
            )
            .unwrap();
        assert!(
            set["text"]
                .as_str()
                .unwrap()
                .starts_with("Changed voice.sign"),
            "{set}"
        );
        assert_eq!(voice_value(&m, "sign"), json!("bubble"));
        // Keep listening switched by voice is the user's own switch, as by hand.
        m.voice_self(
            "voice_settings_set",
            &json!({"key": "voice.stay", "value": false}),
        )
        .unwrap();
        assert_eq!(voice_value(&m, "stay"), json!(false));
        // Secrets, unknown names and wrong kinds are refused with nothing saved.
        for (k, v) in [
            ("voice.cloudflare_token", json!("x")),
            ("voice.nothing_here", json!(true)),
            ("voice.sign", json!(3)),
        ] {
            let e = m
                .voice_self("voice_settings_set", &json!({"key": k, "value": v}))
                .unwrap_err();
            assert!(e.starts_with("Nothing was changed"), "{k}: {e}");
        }
        assert_eq!(voice_value(&m, "sign"), json!("bubble"));
    }

    #[test]
    fn the_machines_list_names_this_machine() {
        let data = tempfile::tempdir().unwrap();
        let m = Master::open(data.path()).unwrap();
        let got = m.voice_self("voice_machines", &json!({})).unwrap();
        assert!(got["text"].is_string(), "{got}");
        // A files action is checked before any machine is reached.
        let e = m
            .voice_self(
                "voice_machine_files",
                &json!({"machine": "Mac", "action": "delete"}),
            )
            .unwrap_err();
        assert!(e.contains("list, read or find"), "{e}");
    }
}
