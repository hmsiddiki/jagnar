use super::*;
use std::net::TcpListener;
use std::sync::Mutex;
use tungstenite::handshake::server::{Request, Response};

#[test]
fn setup_has_model_voice_tools_and_handle() {
    let s = Setup {
        model: String::new(),
        voice: "Puck".into(),
        system: "Help with the screen.".into(),
        tools: vec![tool(
            "look",
            "Numbered controls",
            json!({"why": {"type": "STRING"}}),
            &[],
        )],
    };
    let m = setup_msg(&s, None);
    assert_eq!(m["setup"]["model"], "models/gemini-4-live");
    assert_eq!(
        m["setup"]["generationConfig"]["speechConfig"]["voiceConfig"]["prebuiltVoiceConfig"]
            ["voiceName"],
        "Puck"
    );
    assert_eq!(
        m["setup"]["systemInstruction"]["parts"][0]["text"],
        "Help with the screen."
    );
    assert_eq!(
        m["setup"]["tools"][0]["functionDeclarations"][0]["name"],
        "look"
    );
    assert_eq!(m["setup"]["sessionResumption"], json!({}));
    assert!(m["setup"]["contextWindowCompression"]["slidingWindow"].is_object());
    let r = setup_msg(
        &Setup {
            model: "models/x".into(),
            ..Default::default()
        },
        Some("h1"),
    );
    assert_eq!(r["setup"]["model"], "models/x");
    assert_eq!(r["setup"]["sessionResumption"]["handle"], "h1");
    assert!(r["setup"].get("tools").is_none());
    assert!(r["setup"].get("systemInstruction").is_none());
}

#[test]
fn out_messages() {
    assert_eq!(
        out_msg(&Out::Audio("AA==".into()))["realtimeInput"]["audio"]["mimeType"],
        "audio/pcm;rate=16000"
    );
    assert_eq!(
        out_msg(&Out::Frame("BB".into()))["realtimeInput"]["video"]["data"],
        "BB"
    );
    assert_eq!(
        out_msg(&Out::Text("hi".into()))["realtimeInput"]["text"],
        "hi"
    );
    let t = out_msg(&Out::ToolResult {
        id: "1".into(),
        name: "look".into(),
        result: json!("ok"),
    });
    assert_eq!(
        t["toolResponse"]["functionResponses"][0]["response"]["result"],
        "ok"
    );
    assert_eq!(t["toolResponse"]["functionResponses"][0]["id"], "1");
}

#[test]
fn parses_server_messages() {
    assert_eq!(
        parse(&json!({"setupComplete": {}})),
        vec![Event::Ready { resumed: false }]
    );
    let c = json!({"serverContent": {
        "inputTranscription": {"text": "open mail"},
        "modelTurn": {"parts": [
            {"inlineData": {"mimeType": "audio/pcm;rate=24000", "data": "QUJD"}},
            {"text": "thinking, not spoken"}
        ]},
        "outputTranscription": {"text": "Opening"},
        "turnComplete": true
    }});
    assert_eq!(
        parse(&c),
        vec![
            Event::Heard("open mail".into()),
            Event::Audio("QUJD".into()),
            Event::Said("Opening".into()),
            Event::TurnDone
        ]
    );
    assert_eq!(
        parse(&json!({"serverContent": {"interrupted": true}})),
        vec![Event::Interrupted]
    );
    let t = json!({"toolCall": {"functionCalls": [{"id": "7", "name": "act", "args": {"n": 3}}]}});
    assert_eq!(
        parse(&t),
        vec![Event::ToolCall {
            id: "7".into(),
            name: "act".into(),
            args: json!({"n": 3})
        }]
    );
    assert_eq!(
        parse(&json!({"toolCallCancellation": {"ids": ["7"]}})),
        vec![Event::ToolCancel(vec!["7".into()])]
    );
    assert_eq!(
        parse(&json!({"goAway": {"timeLeft": "10s"}})),
        vec![Event::GoAway]
    );
    assert_eq!(
        parse(&json!({"sessionResumptionUpdate": {"newHandle": "h2", "resumable": true}})),
        vec![Event::Handle("h2".into())]
    );
    assert!(
        parse(&json!({"sessionResumptionUpdate": {"newHandle": "h3", "resumable": false}}))
            .is_empty()
    );
    assert!(parse(&json!({"usageMetadata": {"totalTokenCount": 9}})).is_empty());
}

#[test]
fn key_trouble_words() {
    assert!(key_trouble("HTTP error: 403 Forbidden"));
    assert!(key_trouble("1008 API key not valid"));
    assert!(key_trouble("RESOURCE_EXHAUSTED"));
    assert!(!key_trouble("Connection reset by peer"));
}

#[test]
fn no_key_closes_at_once() {
    let (tx, rx) = mpsc::channel();
    let _s = Session::start("ws://127.0.0.1:1/x", vec![], Setup::default(), move |e| {
        let _ = tx.send(e);
    });
    match rx.recv_timeout(Duration::from_secs(5)).unwrap() {
        Event::Closed(w) => assert!(w.contains("No Gemini key"), "{w}"),
        e => panic!("{e:?}"),
    }
}

fn accept(l: &TcpListener) -> (tungstenite::WebSocket<std::net::TcpStream>, String) {
    let (s, _) = l.accept().unwrap();
    let uri = Arc::new(Mutex::new(String::new()));
    let u = uri.clone();
    let ws = tungstenite::accept_hdr(s, move |r: &Request, resp: Response| {
        *u.lock().unwrap() = r.uri().to_string();
        Ok(resp)
    })
    .unwrap();
    let uri = uri.lock().unwrap().clone();
    (ws, uri)
}

fn read_json(ws: &mut tungstenite::WebSocket<std::net::TcpStream>) -> Value {
    loop {
        match ws.read().unwrap() {
            tungstenite::Message::Text(t) => return serde_json::from_str(&t).unwrap(),
            _ => continue,
        }
    }
}

fn say(ws: &mut tungstenite::WebSocket<std::net::TcpStream>, v: Value) {
    ws.send(tungstenite::Message::text(v.to_string())).unwrap();
}

fn next(rx: &Receiver<Event>) -> Event {
    rx.recv_timeout(Duration::from_secs(10)).expect("event")
}

/// A whole session against a fake Live server: the first key is refused, the second sets up; audio both ways, a
/// tool call and its answer, then goAway and a resumed connection carrying the handle; stop ends it.
#[test]
fn full_session_with_key_fallback_and_resume() {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("ws://{}/ws/live", l.local_addr().unwrap());
    let server = std::thread::spawn(move || {
        // 1: the first key is refused before setup.
        let (mut ws, uri) = accept(&l);
        assert!(uri.ends_with("key=bad"), "{uri}");
        let setup = read_json(&mut ws);
        assert!(setup.get("setup").is_some());
        ws.close(Some(tungstenite::protocol::CloseFrame {
            code: tungstenite::protocol::frame::coding::CloseCode::Policy,
            reason: "API key not valid".into(),
        }))
        .unwrap();
        let _ = ws.flush();
        while ws.read().is_ok() {}
        // 2: the second key works.
        let (mut ws, uri) = accept(&l);
        assert!(uri.ends_with("key=good"), "{uri}");
        let setup = read_json(&mut ws);
        assert_eq!(setup["setup"]["sessionResumption"], json!({}));
        say(&mut ws, json!({"setupComplete": {}}));
        let a = read_json(&mut ws);
        assert_eq!(a["realtimeInput"]["audio"]["data"], "TUlD");
        say(
            &mut ws,
            json!({"serverContent": {"modelTurn": {"parts": [
            {"inlineData": {"mimeType": "audio/pcm;rate=24000", "data": "U1BL"}}]}}}),
        );
        say(
            &mut ws,
            json!({"toolCall": {"functionCalls": [{"id": "c1", "name": "look", "args": {}}]}}),
        );
        let r = read_json(&mut ws);
        assert_eq!(r["toolResponse"]["functionResponses"][0]["id"], "c1");
        say(
            &mut ws,
            json!({"sessionResumptionUpdate": {"newHandle": "H9", "resumable": true}}),
        );
        say(&mut ws, json!({"goAway": {"timeLeft": "5s"}}));
        while ws.read().is_ok() {}
        // 3: the resumed connection carries the handle.
        let (mut ws, _) = accept(&l);
        let setup = read_json(&mut ws);
        assert_eq!(setup["setup"]["sessionResumption"]["handle"], "H9");
        say(&mut ws, json!({"setupComplete": {}}));
        while ws.read().is_ok() {}
    });
    let (tx, rx) = mpsc::channel();
    let s = Session::start(
        &base,
        vec!["bad".into(), "good".into()],
        Setup::default(),
        move |e| {
            let _ = tx.send(e);
        },
    );
    assert_eq!(next(&rx), Event::Ready { resumed: false });
    assert!(s.send(Out::Audio("TUlD".into())));
    assert_eq!(next(&rx), Event::Audio("U1BL".into()));
    match next(&rx) {
        Event::ToolCall { id, name, .. } => {
            assert_eq!((id.as_str(), name.as_str()), ("c1", "look"));
            s.send(Out::ToolResult {
                id,
                name,
                result: json!("1 OK button"),
            });
        }
        e => panic!("{e:?}"),
    }
    assert_eq!(next(&rx), Event::Handle("H9".into()));
    assert_eq!(next(&rx), Event::GoAway);
    assert_eq!(next(&rx), Event::Ready { resumed: true });
    s.stop();
    assert_eq!(next(&rx), Event::Closed("stopped".into()));
    server.join().unwrap();
}

/// A key that every connection refuses ends the session with the reason, the key itself never shown.
#[test]
fn refused_key_ends_with_reason() {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("ws://{}/ws/live", l.local_addr().unwrap());
    let server = std::thread::spawn(move || {
        let (mut ws, _) = accept(&l);
        let _ = read_json(&mut ws);
        ws.close(Some(tungstenite::protocol::CloseFrame {
            code: tungstenite::protocol::frame::coding::CloseCode::Policy,
            reason: "API key secretkey123 not valid".into(),
        }))
        .unwrap();
        let _ = ws.flush();
        while ws.read().is_ok() {}
    });
    let (tx, rx) = mpsc::channel();
    let _s = Session::start(
        &base,
        vec!["secretkey123".into()],
        Setup::default(),
        move |e| {
            let _ = tx.send(e);
        },
    );
    match next(&rx) {
        Event::Closed(w) => {
            assert!(w.contains("refused") && w.contains("not valid"), "{w}");
            assert!(!w.contains("secretkey123"), "{w}");
        }
        e => panic!("{e:?}"),
    }
    server.join().unwrap();
}

/// Against the real API (the Gemini key from Settings, or JAGNAR_KEY_GEMINI): the session sets up and answers a typed question with speech.
/// cargo test --lib gemini_live::tests::real -- --ignored --nocapture
#[test]
#[ignore]
fn real() {
    let keys = crate::model_keys::keys("gemini");
    assert!(!keys.is_empty(), "no Gemini key");
    let (tx, rx) = mpsc::channel();
    let s = Session::start(LIVE_URL, keys, Setup::default(), move |e| {
        let _ = tx.send(e);
    });
    assert_eq!(
        rx.recv_timeout(Duration::from_secs(20)).unwrap(),
        Event::Ready { resumed: false }
    );
    s.send(Out::Text("Say hello in three words.".into()));
    let (mut audio, mut said) = (0, String::new());
    let until = Instant::now() + Duration::from_secs(30);
    while Instant::now() < until {
        match rx.recv_timeout(Duration::from_secs(30)) {
            Ok(Event::Audio(a)) => audio += a.len(),
            Ok(Event::Said(t)) => said.push_str(&t),
            Ok(Event::TurnDone) => break,
            Ok(Event::Closed(w)) => panic!("closed: {w}"),
            Ok(_) => {}
            Err(_) => break,
        }
    }
    println!("audio base64 chars {audio}, said: {said}");
    s.stop();
    assert!(audio > 0);
}
