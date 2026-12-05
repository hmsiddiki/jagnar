//! The voice check (docs/PLAN-VOICE-CHECK.md V2, V3): what each step measured, and what to change from it, each
//! change with a sentence for the user. The steps themselves run in run.rs (they need the microphone, the speaker and
//! the listener); this part is plain numbers in, advice out.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// What the user is asked to say in the "voice" step.
pub const SAY_THIS: &str = "Hey Jagnar, what's the weather like today?";
/// Said in the "echo" step while the user stays quiet.
pub const ECHO_LINE: &str = "This is how I sound from your speakers. Please stay quiet while I talk, so I can hear \
how much of my own voice comes back to the microphone.";
/// Said in the "talk_over" step while the user talks over it. It never has the words the user is asked to say, so
/// its own voice coming back cannot pass for the user.
pub const TALK_LINE: &str = "Now please talk over me while I keep speaking. Go ahead and say your sentence once or \
twice, so I can hear how well your voice comes through over mine in this room.";
/// What the user says over it in the "talk_over" step.
pub const OVER_THIS: &str = "Wait, what time is it?";

/// The numbers of a check so far (each step fills its own).
#[derive(Default, Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Numbers {
    /// quiet: the room's loudness (median block, dBFS) and its loudest moment.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub room_db: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub room_peak_db: Option<f32>,
    /// quiet: the share of near-silent blocks (the driver gates the sound itself).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gated: Option<f32>,
    /// voice: the loudest sample and the loud part of the speech (90th percentile block), dBFS.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub voice_peak_db: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub voice_db: Option<f32>,
    /// voice: the share of samples cut off at full scale.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub clipped: Option<f32>,
    /// voice: the wake word was found; how much of the sentence was heard (0..1).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wake: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub heard_match: Option<f32>,
    /// echo: its own voice at the microphone while it spoke, before and after the echo canceller (90th percentile).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub echo_db: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub echo_left_db: Option<f32>,
    /// echo: speech detection fired on its own voice.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub echo_fired: Option<bool>,
    /// talk_over: the user was heard while it spoke; how much of the sentence (0..1).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub over_heard: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub over_match: Option<f32>,
}

impl Numbers {
    /// Takes in what a later step measured (its fields that are set).
    pub fn merge(&mut self, o: &Numbers) {
        macro_rules! take {
            ($($f:ident),*) => { $( if o.$f.is_some() { self.$f = o.$f; } )* };
        }
        take!(
            room_db,
            room_peak_db,
            gated,
            voice_peak_db,
            voice_db,
            clipped,
            wake,
            heard_match,
            echo_db,
            echo_left_db,
            echo_fired,
            over_heard,
            over_match
        );
    }
}

/// One thing to change (or to tell). `system`: a change to the computer's own settings (asked first, V4);
/// `optional`: offered, not applied with the rest.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Advice {
    pub what: &'static str,
    pub value: Value,
    pub system: bool,
    pub optional: bool,
    pub say: String,
}

fn advice(what: &'static str, value: Value, say: String) -> Advice {
    Advice {
        what,
        value,
        system: false,
        optional: false,
        say,
    }
}

/// The current settings the advice is measured against.
pub struct Now<'a> {
    pub noise: &'a str,
    pub barge_in: &'a str,
    pub strong_noise_ready: bool,
}

/// From the numbers to what to change. Nothing measured, nothing said; all fine, one "ok".
pub fn advise(n: &Numbers, now: &Now) -> Vec<Advice> {
    let mut out = Vec::new();

    // The microphone's level (a system setting).
    if let (Some(peak), Some(clipped)) = (n.voice_peak_db, n.clipped) {
        if clipped > 0.001 || peak > -0.5 {
            // Cut off: how loud it really is cannot be read, so a big step, and the check says to try again.
            let down = if clipped > 0.01 { -15.0 } else { -6.0 };
            out.push(Advice {
                system: true,
                ..advice(
                    "mic_level",
                    json!({"change_db": down}),
                    format!(
                        "Your microphone is set too loud: your voice gets cut off, which makes words hard to hear. \
                         I can turn its level down by {} dB, then check again.",
                        -down as i32
                    ),
                )
            });
        } else if let Some(loud) = n.voice_db
            && loud < -42.0
            && peak < -20.0
        {
            let up = (-30.0 - loud).clamp(3.0, 12.0).round();
            out.push(Advice {
                system: true,
                ..advice(
                    "mic_level",
                    json!({"change_db": up}),
                    format!(
                        "Your microphone is set very quiet. I can turn its level up by {} dB so your words come \
                         through clearly.",
                        up as i32
                    ),
                )
            });
        }
    }

    // Room noise (Jagnar's own setting).
    if let Some(room) = n.room_db {
        let gated = n.gated.unwrap_or(0.0) > 0.5;
        if room > -50.0 && !gated && now.noise != "strong" {
            let to = if now.strong_noise_ready {
                "strong"
            } else {
                "light"
            };
            if to != now.noise {
                out.push(advice(
                    "noise",
                    json!(to),
                    if to == "strong" {
                        "Your room is noisy. I'll use the strong noise cleaning.".into()
                    } else {
                        "Your room is noisy. I'll clean the room noise out of what I hear.".into()
                    },
                ));
            }
        } else if room > -65.0 && now.noise == "off" {
            out.push(advice(
                "noise",
                json!("light"),
                "There is some room noise. I'll clean it out of what I hear.".into(),
            ));
        }
    }

    // Its own voice from the speakers (Jagnar's own setting).
    if let Some(fired) = n.echo_fired {
        if fired && now.barge_in != "wake" {
            out.push(advice(
                "barge_in",
                json!("wake"),
                "I still hear a little of myself from your speakers, so only my name will stop me while I talk.".into(),
            ));
        } else if !fired && now.barge_in == "wake" {
            let clean = match (n.echo_left_db, n.room_db) {
                (Some(left), Some(room)) => left - room < 6.0,
                _ => false,
            };
            if clean {
                out.push(Advice {
                    optional: true,
                    ..advice(
                        "barge_in",
                        json!("any"),
                        "I don't hear myself from your speakers at all. If you like, any word from you can stop me \
                         while I talk, not only my name."
                            .into(),
                    )
                });
            }
        }
    }

    // Things to tell, nothing to change.
    if n.wake == Some(false) {
        out.push(advice(
            "tell",
            Value::Null,
            "I did not catch \"Hey Jagnar\" clearly. Speaking a little closer helps, and so does teaching me your \
             voice for the wake word."
                .into(),
        ));
    }
    if n.over_heard == Some(false) {
        out.push(advice(
            "tell",
            Value::Null,
            "I did not hear you over my own voice. Saying my name, a little louder, always stops me.".into(),
        ));
    }

    let measured = *n != Numbers::default();
    if measured && out.iter().all(|a| a.optional) {
        out.insert(
            0,
            advice(
                "ok",
                Value::Null,
                "Everything sounds good here. Nothing needs changing.".into(),
            ),
        );
    }
    out
}

/// How much of `want` is in `heard` (0..1): the share of its words found, in any order, ignoring case and marks.
pub fn word_match(heard: &str, want: &str) -> f32 {
    let words = |t: &str| -> Vec<String> {
        t.to_lowercase()
            .split(|c: char| !c.is_alphanumeric() && c != '\'')
            .filter(|w| !w.is_empty())
            .map(|w| w.trim_matches('\'').to_string())
            .collect()
    };
    let want = words(want);
    if want.is_empty() {
        return 0.0;
    }
    let mut heard = words(heard);
    let mut found = 0;
    for w in &want {
        if let Some(i) = heard
            .iter()
            .position(|h| h == w || (w == "jagnar" && h.starts_with("jag")))
        {
            heard.remove(i);
            found += 1;
        }
    }
    found as f32 / want.len() as f32
}

/// The numbers of a step from what the meters gave.
pub fn quiet_numbers(raw: &crate::audio::Levels) -> Numbers {
    Numbers {
        room_db: Some(raw.percentile_db(0.5)),
        room_peak_db: Some(raw.peak_db()),
        gated: Some(raw.silent_share()),
        ..Default::default()
    }
}

pub fn voice_numbers(raw: &crate::audio::Levels, wake: bool, heard: &str) -> Numbers {
    Numbers {
        voice_peak_db: Some(raw.peak_db()),
        voice_db: Some(raw.percentile_db(0.9)),
        clipped: Some(raw.clipped_share()),
        wake: Some(wake),
        heard_match: Some(word_match(heard, SAY_THIS)),
        ..Default::default()
    }
}

pub fn echo_numbers(
    raw: &crate::audio::Levels,
    left: &crate::audio::Levels,
    fired: bool,
) -> Numbers {
    // No echo canceller (JAGNAR_VOICE_NO_ECHO): what is left is what came in.
    let left = if left.blocks_db.is_empty() { raw } else { left };
    Numbers {
        echo_db: Some(raw.percentile_db(0.9)),
        echo_left_db: Some(left.percentile_db(0.9)),
        echo_fired: Some(fired),
        ..Default::default()
    }
}

pub fn over_numbers(heard: &str) -> Numbers {
    let m = word_match(heard, OVER_THIS);
    Numbers {
        over_heard: Some(m >= 0.5),
        over_match: Some(m),
        ..Default::default()
    }
}

/// The live watch (V7): what a minute of use says about this microphone and room. `self_heard`: times speech
/// detection fired on its own voice while it spoke (the print said it was the assistant).
pub fn watch_issues(lv: &crate::audio::Levels, self_heard: u32) -> Vec<(&'static str, Value)> {
    let mut out = Vec::new();
    if lv.blocks_db.len() < 1000 {
        // Less than 10 s of microphone this minute: too little to judge.
        return out;
    }
    if lv.clipped >= 200 && lv.clipped_share() > 0.0005 {
        out.push((
            "clipping",
            json!({"clipped": lv.clipped_share(), "peak_db": lv.peak_db()}),
        ));
    }
    let room = lv.percentile_db(0.2);
    if room > -45.0 && lv.silent_share() < 0.3 {
        out.push(("noisy", json!({"room_db": room})));
    }
    if self_heard >= 3 {
        out.push(("echo", json!({"times": self_heard})));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: Now = Now {
        noise: "light",
        barge_in: "wake",
        strong_noise_ready: false,
    };

    fn whats(a: &[Advice]) -> Vec<(&'static str, Value)> {
        a.iter().map(|x| (x.what, x.value.clone())).collect()
    }

    /// The laptop before its fix (2026-12-05: Internal Mic Boost +30 dB, the voice cut off all the time; the
    /// speakers came back into the microphone).
    fn laptop() -> Numbers {
        Numbers {
            room_db: Some(-58.0),
            room_peak_db: Some(-40.0),
            gated: Some(0.0),
            voice_peak_db: Some(0.0),
            voice_db: Some(-8.0),
            clipped: Some(0.02),
            wake: Some(true),
            heard_match: Some(0.9),
            ..Default::default()
        }
    }

    /// This PC (2026-12-05, raw meter): AMD microphone array at +18 dB, normal voice peaks -12..-23 dBFS, loud -2.9,
    /// never clipped, -94 dBFS between words (the driver's own gate).
    fn this_pc() -> Numbers {
        Numbers {
            room_db: Some(-94.5),
            room_peak_db: Some(-77.0),
            gated: Some(0.95),
            voice_peak_db: Some(-12.3),
            voice_db: Some(-29.0),
            clipped: Some(0.0),
            wake: Some(true),
            heard_match: Some(1.0),
            ..Default::default()
        }
    }

    #[test]
    fn the_laptop_before_its_fix_is_told_to_turn_the_microphone_down() {
        let a = advise(&laptop(), &NOW);
        assert_eq!(whats(&a), vec![("mic_level", json!({"change_db": -15.0}))]);
        assert!(a[0].system, "a system setting is asked first");
        assert!(a[0].say.contains("cut off"));
    }

    #[test]
    fn this_pc_needs_nothing_changed() {
        let a = advise(&this_pc(), &NOW);
        assert_eq!(whats(&a), vec![("ok", Value::Null)]);
    }

    #[test]
    fn a_very_quiet_microphone_is_turned_up_a_safe_step() {
        let n = Numbers {
            voice_peak_db: Some(-30.0),
            voice_db: Some(-50.0),
            clipped: Some(0.0),
            ..this_pc()
        };
        assert_eq!(
            whats(&advise(&n, &NOW)),
            vec![("mic_level", json!({"change_db": 12.0}))]
        );
        let n = Numbers {
            voice_peak_db: Some(-25.0),
            voice_db: Some(-44.0),
            clipped: Some(0.0),
            ..this_pc()
        };
        assert_eq!(
            whats(&advise(&n, &NOW)),
            vec![("mic_level", json!({"change_db": 12.0}))]
        );
    }

    #[test]
    fn a_noisy_room_gets_more_cleaning_a_gated_one_does_not() {
        let noisy = Numbers {
            room_db: Some(-45.0),
            gated: Some(0.0),
            ..this_pc()
        };
        assert_eq!(
            whats(&advise(&noisy, &NOW)),
            vec![("ok", Value::Null)],
            "light is all there is without the model"
        );
        let strong = Now {
            strong_noise_ready: true,
            ..NOW
        };
        assert_eq!(
            whats(&advise(&noisy, &strong)),
            vec![("noise", json!("strong"))]
        );
        let off = Now {
            noise: "off",
            ..NOW
        };
        assert_eq!(
            whats(&advise(&noisy, &off)),
            vec![("noise", json!("light"))]
        );
        // The same loudness with most of it digital silence: the driver cleans already.
        let gated = Numbers {
            room_db: Some(-45.0),
            gated: Some(0.9),
            ..this_pc()
        };
        assert_eq!(whats(&advise(&gated, &strong)), vec![("ok", Value::Null)]);
    }

    #[test]
    fn its_own_voice_decides_what_may_stop_it() {
        // Heard itself: only the name stops it.
        let heard = Numbers {
            echo_db: Some(-30.0),
            echo_left_db: Some(-50.0),
            echo_fired: Some(true),
            ..this_pc()
        };
        let any = Now {
            barge_in: "any",
            ..NOW
        };
        assert_eq!(
            whats(&advise(&heard, &any)),
            vec![("barge_in", json!("wake"))]
        );
        assert_eq!(
            whats(&advise(&heard, &NOW)),
            vec![("ok", Value::Null)],
            "already only the name"
        );
        // Clean (the laptop with echo cancelling): any word may stop it, offered, not applied.
        let clean = Numbers {
            echo_db: Some(-30.0),
            echo_left_db: Some(-92.0),
            echo_fired: Some(false),
            ..this_pc()
        };
        let a = advise(&clean, &NOW);
        assert_eq!(
            whats(&a),
            vec![("ok", Value::Null), ("barge_in", json!("any"))]
        );
        assert!(a[1].optional);
    }

    #[test]
    fn a_missed_wake_word_or_talk_over_is_told() {
        let n = Numbers {
            wake: Some(false),
            over_heard: Some(false),
            ..this_pc()
        };
        let a = advise(&n, &NOW);
        assert_eq!(a.iter().filter(|x| x.what == "tell").count(), 2);
        assert!(a.iter().all(|x| x.what != "ok"));
    }

    fn minute(level: f32, clipped: u64) -> crate::audio::Levels {
        crate::audio::Levels {
            peak: 1.0,
            clipped,
            samples: 48000 * 60,
            blocks_db: vec![level; 6000],
        }
    }

    #[test]
    fn a_minute_of_use_tells_clipping_noise_and_hearing_itself() {
        assert!(
            watch_issues(&minute(-70.0, 0), 0).is_empty(),
            "a quiet room, nothing cut off"
        );
        let names = |w: Vec<(&'static str, Value)>| w.into_iter().map(|x| x.0).collect::<Vec<_>>();
        assert_eq!(names(watch_issues(&minute(-70.0, 30_000), 0)), ["clipping"]);
        assert_eq!(names(watch_issues(&minute(-40.0, 0), 0)), ["noisy"]);
        assert_eq!(names(watch_issues(&minute(-70.0, 0), 3)), ["echo"]);
        // A few cut-off samples (a knock on the desk) are not clipping.
        assert!(watch_issues(&minute(-70.0, 50), 0).is_empty());
        // Too little sound this minute: no judgement.
        let short = crate::audio::Levels {
            blocks_db: vec![-40.0; 500],
            ..minute(-40.0, 30_000)
        };
        assert!(watch_issues(&short, 5).is_empty());
    }

    #[test]
    fn the_talk_over_line_never_has_the_users_words() {
        assert!(
            word_match(TALK_LINE, OVER_THIS) < 0.5,
            "{}",
            word_match(TALK_LINE, OVER_THIS)
        );
    }

    #[test]
    fn nothing_measured_nothing_said() {
        assert!(advise(&Numbers::default(), &NOW).is_empty());
    }

    #[test]
    fn heard_words_are_matched_in_any_order_and_spelling_of_the_name() {
        assert_eq!(
            word_match("Hey Jagnar, what's the weather like today?", SAY_THIS),
            1.0
        );
        assert_eq!(
            word_match("hey jagner what's the weather like today", SAY_THIS),
            1.0
        );
        assert!((word_match("what's the weather", SAY_THIS) - 3.0 / 7.0).abs() < 1e-6);
        assert_eq!(word_match("", SAY_THIS), 0.0);
        assert_eq!(word_match("Wait. What time is it?", OVER_THIS), 1.0);
    }

    #[test]
    fn steps_merge_into_one_set_of_numbers() {
        let mut n = Numbers::default();
        n.merge(&Numbers {
            room_db: Some(-60.0),
            ..Default::default()
        });
        n.merge(&Numbers {
            voice_peak_db: Some(-10.0),
            ..Default::default()
        });
        assert_eq!(n.room_db, Some(-60.0));
        assert_eq!(n.voice_peak_db, Some(-10.0));
    }
}
