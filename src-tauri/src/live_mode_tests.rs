use super::*;
use std::net::TcpListener;
use std::time::Instant;

/// Live mode is one at a time: its tests take turns.
static SERIAL: Mutex<()> = Mutex::new(());

fn png() -> String {
    use base64::Engine;
    let img = image::RgbImage::from_pixel(64, 36, image::Rgb([80, 80, 80]));
    let mut out = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgb8(img)
        .write_to(&mut out, image::ImageFormat::Png)
        .unwrap();
    base64::engine::general_purpose::STANDARD.encode(out.into_inner())
}

fn parts(
    url: String,
    keys: Vec<String>,
    voice: Arc<Voice>,
    goals: Arc<Mutex<Vec<String>>>,
) -> Parts {
    let seen = json!({"screens": [], "windows": [{"id": 1, "title": "Mail", "app": "mail", "pid": 1,
        "x": 0, "y": 0, "width": 10, "height": 10, "focused": true, "minimized": false, "maximized": false}],
        "elements": [], "notes": []});
    Parts {
        voice,
        url,
        keys,
        screen: Box::new(move |_, _| Ok(seen.clone())),
        shoot: Box::new(|| Ok(png())),
        job: Arc::new(move |goal, ended| {
            goals.lock().unwrap().push(goal.to_string());
            ended(&json!({"state": "done", "say": "Sent the mail."}));
            Ok(json!({}))
        }),
        frame_every: Duration::from_millis(30),
    }
}

#[test]
fn no_key_or_no_voice_says_so() {
    let _g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let v = Arc::new(Voice::default());
    let goals = Arc::new(Mutex::new(vec![]));
    let e = start(
        parts("ws://127.0.0.1:1".into(), vec![], v.clone(), goals.clone()),
        "",
        "",
    )
    .unwrap_err();
    assert!(e.contains("Google AI Studio key"), "{e}");
    let e = start(
        parts("ws://127.0.0.1:1".into(), vec!["k".into()], v, goals),
        "",
        "",
    )
    .unwrap_err();
    assert!(e.contains("needs the voice on"), "{e}");
    assert_eq!(state()["on"], false);
}

fn read(ws: &mut tungstenite::WebSocket<std::net::TcpStream>) -> Value {
    loop {
        if let tungstenite::Message::Text(t) = ws.read().unwrap() {
            return serde_json::from_str(&t).unwrap();
        }
    }
}

/// A live session from start to stop against a fake Live server: frames go out, a do_on_screen call starts a job
/// whose end comes back as text, a look answers with the front window, the user's words reach the windows.
#[test]
fn a_live_session_runs_tools_and_ends() {
    let _g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("ws://{}/live", l.local_addr().unwrap());
    let server = std::thread::spawn(move || {
        let (s, _) = l.accept().unwrap();
        let mut ws = tungstenite::accept(s).unwrap();
        let setup = read(&mut ws);
        assert!(
            setup["setup"]["systemInstruction"]["parts"][0]["text"]
                .as_str()
                .unwrap()
                .contains("Jagnar")
        );
        assert_eq!(
            setup["setup"]["tools"][0]["functionDeclarations"][2]["name"],
            "do_on_screen"
        );
        let say = |ws: &mut tungstenite::WebSocket<std::net::TcpStream>, v: Value| {
            ws.send(tungstenite::Message::text(v.to_string())).unwrap()
        };
        say(&mut ws, json!({"setupComplete": {}}));
        say(
            &mut ws,
            json!({"toolCall": {"functionCalls": [{"id": "1", "name": "do_on_screen", "args": {"goal": "send the mail"}}]}}),
        );
        say(
            &mut ws,
            json!({"toolCall": {"functionCalls": [{"id": "2", "name": "look", "args": {}}]}}),
        );
        say(
            &mut ws,
            json!({"serverContent": {"inputTranscription": {"text": "thanks"}}}),
        );
        let (mut frame, mut started, mut ended, mut looked) = (false, false, false, false);
        let until = Instant::now() + Duration::from_secs(8);
        while !(frame && started && ended && looked) && Instant::now() < until {
            let m = read(&mut ws);
            frame |= m.pointer("/realtimeInput/video").is_some();
            if let Some(t) = m.pointer("/realtimeInput/text").and_then(Value::as_str) {
                ended |= t.contains("screen job ended") && t.contains("Sent the mail");
            }
            if let Some(r) = m.pointer("/toolResponse/functionResponses/0") {
                let text = r["response"]["result"].as_str().unwrap_or("");
                match r["id"].as_str() {
                    Some("1") => started = text.starts_with("Started"),
                    Some("2") => looked = text.contains("Front window: Mail"),
                    _ => {}
                }
            }
        }
        (frame, started, ended, looked)
    });
    let v = Arc::new(Voice::default());
    let events = Arc::new(Mutex::new(Vec::<Value>::new()));
    let e2 = events.clone();
    v.follow(
        crate::sink::Sink::new(move |e| {
            e2.lock().unwrap().push(e);
            true
        }),
        true,
    );
    let goals = Arc::new(Mutex::new(vec![]));
    start_with(
        parts(url, vec!["k".into()], v.clone(), goals.clone()),
        "",
        "",
        false,
    )
    .unwrap();
    assert_eq!(state()["on"], true);
    assert_eq!(server.join().unwrap(), (true, true, true, true));
    assert_eq!(*goals.lock().unwrap(), vec!["send the mail".to_string()]);
    assert_eq!(pause(true)["paused"], true);
    assert!(stop());
    let until = Instant::now() + Duration::from_secs(5);
    let has = |f: &dyn Fn(&Value) -> bool| events.lock().unwrap().iter().any(f);
    while !has(&|e| e["ev"] == "live" && e["state"] == "off") && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(has(&|e| e["ev"] == "live" && e["state"] == "watching"));
    assert!(has(&|e| e["ev"] == "live_heard" && e["text"] == "thanks"));
    assert!(has(&|e| e["ev"] == "live" && e["state"] == "off"));
    assert_eq!(state()["on"], false);
}

#[test]
fn words_after_the_turn_ended_drop_the_queued_speech_once() {
    let t = TalkOver::default();
    // Words while the turn is being made: Gemini's own "interrupted" does it.
    t.speech();
    assert!(!t.heard());
    // The turn ended, its speech still playing: the first words drop it, the next pieces of them do not again.
    t.turn_done();
    assert!(t.heard());
    assert!(!t.heard());
    // A new answer's speech starts the count again.
    t.turn_done();
    t.speech();
    assert!(!t.heard());
}

#[test]
fn jagnars_own_voice_says_whole_sentences_as_they_come() {
    let mut o = OwnVoice::default();
    // Half a sentence: nothing yet.
    assert!(o.said("Once upon").is_empty());
    // A sentence ends (an end mark and a space after it): it is said, the rest waits.
    let c = o.said(" a time there was a keeper. He had");
    assert_eq!(
        c,
        vec![
            json!({"cmd": "speak", "id": "live1", "text": "Once upon a time there was a keeper.", "then_listen": false, "more": true})
        ]
    );
    assert_eq!(
        o.said(" a cat! And"),
        vec![json!({"cmd": "more", "id": "live1", "text": "He had a cat!", "last": false})]
    );
    // The turn ends: the rest, and the answer is complete.
    assert_eq!(
        o.turn_done(),
        vec![json!({"cmd": "more", "id": "live1", "text": "And", "last": true})]
    );
    // A short answer in one piece with no end mark: said whole when the turn ends.
    assert!(o.said("Sure").is_empty());
    assert_eq!(
        o.turn_done(),
        vec![
            json!({"cmd": "speak", "id": "live2", "text": "Sure", "then_listen": false, "more": false})
        ]
    );
    // A turn with no words says nothing.
    assert!(o.turn_done().is_empty());
    // Cut off: the speech stops and what was waiting is dropped.
    o.said("Let me tell you. More");
    assert_eq!(o.cut(), json!({"cmd": "stop"}));
    assert!(o.turn_done().is_empty());
}

#[test]
fn a_long_sentence_with_no_end_mark_is_cut_at_a_comma() {
    let long = format!("{}, and then", "word ".repeat(45));
    let mut o = OwnVoice::default();
    let c = o.said(&long);
    assert_eq!(c.len(), 1);
    assert!(c[0]["text"].as_str().unwrap().ends_with(','));
    assert_eq!(o.turn_done()[0]["text"], "and then");
}
