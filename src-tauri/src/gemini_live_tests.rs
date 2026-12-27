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
        text: false,
    };
    let m = setup_msg(&s, None);
    assert_eq!(m["setup"]["model"], "models/gemini-4-live");
    assert_eq!(
        m["setup"]["generationConfig"]["speechConfig"]["voiceConfig"]["prebuiltVoiceConfig"]["voiceName"],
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

// The error type is the handshake library's own.
#[allow(clippy::result_large_err)]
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

/// Section D (step 12): the eyes of screen jobs answer in text; no voice set up, no speech transcribed.
#[test]
fn a_text_setup_asks_for_text_and_no_speech() {
    let m = setup_msg(
        &Setup {
            text: true,
            ..Default::default()
        },
        None,
    );
    let g = &m["setup"]["generationConfig"];
    assert_eq!(g["responseModalities"], json!(["TEXT"]));
    assert!(g.get("speechConfig").is_none(), "{m}");
    assert!(m["setup"].get("outputAudioTranscription").is_none(), "{m}");
    let a = setup_msg(&Setup::default(), None);
    assert_eq!(
        a["setup"]["generationConfig"]["responseModalities"],
        json!(["AUDIO"])
    );
    assert!(a["setup"]["outputAudioTranscription"].is_object());
}

#[test]
fn an_ask_is_one_turn_with_the_picture_and_the_question() {
    let m = out_msg(&Out::Ask {
        jpegs: vec!["QUJD".into()],
        text: "What is on screen?".into(),
    });
    let t = &m["clientContent"]["turns"][0];
    assert_eq!(t["role"], "user");
    assert_eq!(t["parts"][0]["inlineData"]["mimeType"], "image/jpeg");
    assert_eq!(t["parts"][0]["inlineData"]["data"], "QUJD");
    assert_eq!(t["parts"][1]["text"], "What is on screen?");
    assert_eq!(m["clientContent"]["turnComplete"], true);
    // The known picture decodes and has its two squares.
    use base64::Engine;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(known_picture())
        .unwrap();
    let img = image::load_from_memory(&bytes).unwrap().to_rgb8();
    assert_eq!(img.get_pixel(100, 100).0, [255, 255, 255]);
    assert_eq!(img.get_pixel(700, 350).0, [30, 60, 230]);
}

#[test]
fn text_parts_are_said_and_thoughts_are_not() {
    let v = json!({"serverContent": {"modelTurn": {"parts": [
        {"text": "thinking about it", "thought": true},
        {"text": "A white square on grey."}
    ]}, "turnComplete": true}});
    assert_eq!(
        parse_in(&v, true),
        vec![
            Event::Said("A white square on grey.".into()),
            Event::TurnDone
        ]
    );
    // In a speech session text parts are thinking: never said.
    assert_eq!(parse(&v), vec![Event::TurnDone]);
}

/// Step 12 against the real API (JAGNAR_KEY_GEMINI): which Live models answer a frame in TEXT (see text_check).
/// JAGNAR_KEY_GEMINI=... cargo test --lib gemini_live::tests::real_text -- --ignored --nocapture
#[test]
#[ignore]
fn real_text() {
    let keys = crate::model_keys::keys("gemini");
    assert!(!keys.is_empty(), "no Gemini key");
    let picture = png_to_jpeg(&png(640, 360, Some((300, 100))), FRAME_SIDE).unwrap();
    for r in text_check(
        keys,
        &picture,
        "What is on screen? Answer in one short sentence.",
    )
    .unwrap()
    {
        println!("{r}");
    }
}

/// A PNG (base64) of a plain picture, with a white square at `square` (none: all grey).
fn png(w: u32, h: u32, square: Option<(u32, u32)>) -> String {
    use base64::Engine;
    let mut img = image::RgbImage::from_pixel(w, h, image::Rgb([90, 90, 90]));
    if let Some((x0, y0)) = square {
        for y in y0..(y0 + h / 4).min(h) {
            for x in x0..(x0 + w / 4).min(w) {
                img.put_pixel(x, y, image::Rgb([255, 255, 255]));
            }
        }
    }
    let mut out = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgb8(img)
        .write_to(&mut out, image::ImageFormat::Png)
        .unwrap();
    base64::engine::general_purpose::STANDARD.encode(out.into_inner())
}

fn frame(b64: &str) -> crate::screen::Frame {
    crate::screen::Frame::of_png(b64).unwrap()
}

#[test]
fn frame_gate_sends_first_changed_and_keep_fresh() {
    let t = Instant::now();
    let mut g = FrameGate::default();
    let plain = png(640, 360, None);
    let moved = png(640, 360, Some((300, 100)));
    assert!(g.take(frame(&plain), t));
    assert!(!g.take(frame(&plain), t + Duration::from_secs(1)));
    assert!(g.take(frame(&moved), t + Duration::from_secs(2)));
    assert!(!g.take(frame(&moved), t + Duration::from_secs(3)));
    // Unchanged, but KEEP_FRESH after the last one sent.
    assert!(g.take(frame(&moved), t + Duration::from_secs(2) + KEEP_FRESH));
}

#[test]
fn jpeg_frames_are_small_and_bounded() {
    use base64::Engine;
    let j = png_to_jpeg(&png(2560, 1440, Some((10, 10))), FRAME_SIDE).unwrap();
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(&j)
        .unwrap();
    let img = image::load_from_memory(&bytes).unwrap();
    assert_eq!(
        image::guess_format(&bytes).unwrap(),
        image::ImageFormat::Jpeg
    );
    assert_eq!((img.width(), img.height()), (1024, 576));
    assert!(png_to_jpeg("not a picture", FRAME_SIDE).is_err());
}

/// The feeder sends the first picture and the changed one, nothing for repeats, and stops with the session.
#[test]
fn frames_feed_into_the_session() {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("ws://{}/ws/live", l.local_addr().unwrap());
    let server = std::thread::spawn(move || {
        let (mut ws, _) = accept(&l);
        let _ = read_json(&mut ws);
        say(&mut ws, json!({"setupComplete": {}}));
        let mut frames = 0;
        let until = Instant::now() + Duration::from_secs(5);
        while frames < 2 && Instant::now() < until {
            let m = read_json(&mut ws);
            if m.pointer("/realtimeInput/video/mimeType") == Some(&json!("image/jpeg")) {
                frames += 1;
            }
        }
        frames
    });
    let (tx, rx) = mpsc::channel();
    let s = Session::start(&base, vec!["k".into()], Setup::default(), move |e| {
        let _ = tx.send(e);
    });
    assert_eq!(next(&rx), Event::Ready { resumed: false });
    let pics = [png(320, 180, None), png(320, 180, Some((10, 10)))];
    let n = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let n2 = n.clone();
    let feeder = feed_frames(
        s.clone(),
        Arc::new(AtomicBool::new(false)),
        move || {
            let i = n2.fetch_add(1, Ordering::SeqCst);
            Ok(pics[if i < 3 { 0 } else { 1 }].clone())
        },
        Duration::from_millis(20),
    );
    assert_eq!(server.join().unwrap(), 2);
    s.stop();
    feeder.join().unwrap();
    assert!(n.load(Ordering::SeqCst) >= 4);
}
