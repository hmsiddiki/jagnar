//! Trying the keyword spotter on kept clips (development only, not shipped): how many of the name tries wake it and
//! how many ordinary pieces do, for a few sensitivity settings.
//! kws <model dir> <positives list file> <negatives list file>
//! KW: the names, "|"-separated ("HEY JAGNAR|HEY JAGNER"); SCORES and THRESHOLDS: comma lists to try.

use sherpa_onnx::{
    KeywordSpotter, KeywordSpotterConfig, OnlineModelConfig, OnlineTransducerModelConfig, Wave,
};

fn tokens(dir: &str) -> Vec<String> {
    std::fs::read_to_string(format!("{dir}/tokens.txt"))
        .unwrap()
        .lines()
        .filter_map(|l| l.split_whitespace().next().map(String::from))
        .collect()
}

/// The merge scores of the model's pieces, read from its bpe.model (a protobuf: field 1 = a piece, inside it field 1 =
/// the text, field 2 = the score).
fn scores(dir: &str) -> std::collections::HashMap<String, f32> {
    let b = std::fs::read(format!("{dir}/bpe.model")).unwrap();
    fn varint(b: &[u8], i: &mut usize) -> u64 {
        let mut v = 0u64;
        let mut s = 0;
        loop {
            let x = b[*i];
            *i += 1;
            v |= ((x & 0x7f) as u64) << s;
            if x < 0x80 {
                return v;
            }
            s += 7;
        }
    }
    let mut out = std::collections::HashMap::new();
    let mut i = 0;
    while i < b.len() {
        let tag = varint(&b, &mut i);
        match tag & 7 {
            0 => {
                varint(&b, &mut i);
            }
            1 => i += 8,
            5 => i += 4,
            2 => {
                let len = varint(&b, &mut i) as usize;
                if tag >> 3 == 1 {
                    let m = &b[i..i + len];
                    let (mut j, mut text, mut score) = (0, String::new(), 0f32);
                    while j < m.len() {
                        let t = varint(m, &mut j);
                        match (t >> 3, t & 7) {
                            (1, 2) => {
                                let l = varint(m, &mut j) as usize;
                                text = String::from_utf8_lossy(&m[j..j + l]).into_owned();
                                j += l;
                            }
                            (2, 5) => {
                                score = f32::from_le_bytes(m[j..j + 4].try_into().unwrap());
                                j += 4;
                            }
                            (_, 0) => {
                                varint(m, &mut j);
                            }
                            (_, 2) => {
                                let l = varint(m, &mut j) as usize;
                                j += l;
                            }
                            (_, 5) => j += 4,
                            _ => j += 8,
                        }
                    }
                    out.insert(text, score);
                }
                i += len;
            }
            _ => break,
        }
    }
    out
}

/// A name in the model's sound pieces, cut the way the model was trained (sentencepiece unigram: of all ways to
/// cut a word into known pieces, the one with the best total score): "LIGHT UP" -> "▁ L IGHT ▁UP".
fn pieces(
    text: &str,
    vocab: &[String],
    sc: &std::collections::HashMap<String, f32>,
) -> Option<String> {
    let known: std::collections::HashSet<&str> = vocab.iter().map(|s| s.as_str()).collect();
    let mut out = Vec::new();
    for word in text.to_uppercase().split_whitespace() {
        let chars: Vec<char> = format!("▁{word}").chars().collect();
        let n = chars.len();
        // best[i] = (score, start of the last piece) for the first i letters.
        let mut best: Vec<Option<(f32, usize)>> = vec![None; n + 1];
        best[0] = Some((0.0, 0));
        for end in 1..=n {
            for st in 0..end {
                let Some((s0, _)) = best[st] else { continue };
                let piece: String = chars[st..end].iter().collect();
                if !known.contains(piece.as_str()) {
                    continue;
                }
                let s = s0 + sc.get(&piece).copied().unwrap_or(-20.0);
                if best[end].is_none_or(|(b, _)| s > b) {
                    best[end] = Some((s, st));
                }
            }
        }
        best[n]?;
        let mut parts = Vec::new();
        let mut end = n;
        while end > 0 {
            let (_, st) = best[end]?;
            parts.push(chars[st..end].iter().collect::<String>());
            end = st;
        }
        parts.reverse();
        out.extend(parts);
    }
    Some(out.join(" "))
}
fn clip(path: &str) -> Vec<f32> {
    let w = Wave::read(path).expect("clip");
    assert_eq!(w.sample_rate(), 16000);
    w.samples().to_vec()
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let dir = &a[1];
    let list = |f: &str| -> Vec<(String, Vec<f32>)> {
        std::fs::read_to_string(f)
            .unwrap()
            .lines()
            .filter(|l| !l.trim().is_empty())
            .map(|l| (l.to_string(), clip(l)))
            .collect()
    };
    let pos = list(&a[2]);
    let neg = list(&a[3]);
    let vocab = tokens(dir);
    let sc = scores(dir);
    let kw = std::env::var("KW").unwrap_or("HEY JAGNAR".into());
    let lines: Vec<String> = kw
        .split('|')
        .map(|k| {
            format!(
                "{} @{}",
                pieces(k, &vocab, &sc).expect("pieces"),
                k.replace(' ', "_")
            )
        })
        .collect();
    let lines: Vec<String> = match std::env::var("KW_FILE") {
        Ok(f) => std::fs::read_to_string(f)
            .unwrap()
            .lines()
            .filter(|l| !l.trim().is_empty())
            .map(String::from)
            .collect(),
        Err(_) => lines,
    };
    for l in &lines {
        println!("keyword: {l}");
    }
    let nums = |v: &str, d: &str| -> Vec<f32> {
        std::env::var(v)
            .unwrap_or(d.into())
            .split(',')
            .map(|x| x.parse().unwrap())
            .collect()
    };
    for score in nums("SCORES", "1.0,2.0,3.0") {
        for thr in nums("THRESHOLDS", "0.1,0.15,0.25") {
            let c = KeywordSpotterConfig {
                model_config: OnlineModelConfig {
                    transducer: OnlineTransducerModelConfig {
                        encoder: Some(format!(
                            "{dir}/encoder-epoch-12-avg-2-chunk-16-left-64.int8.onnx"
                        )),
                        decoder: Some(format!(
                            "{dir}/decoder-epoch-12-avg-2-chunk-16-left-64.onnx"
                        )),
                        joiner: Some(format!(
                            "{dir}/joiner-epoch-12-avg-2-chunk-16-left-64.int8.onnx"
                        )),
                    },
                    tokens: Some(format!("{dir}/tokens.txt")),
                    num_threads: 2,
                    ..Default::default()
                },
                keywords_score: score,
                keywords_threshold: thr,
                keywords_buf: Some(lines.join("\n")),
                ..Default::default()
            };
            let k = KeywordSpotter::create(&c).expect("spotter");
            let hits = |set: &[(String, Vec<f32>)]| -> Vec<String> {
                let mut found = Vec::new();
                for (name, s) in set {
                    let st = k.create_stream();
                    st.accept_waveform(16000, &vec![0.0; 8000]);
                    st.accept_waveform(16000, s);
                    st.accept_waveform(16000, &vec![0.0; 8000]);
                    st.input_finished();
                    let mut got = None;
                    while k.is_ready(&st) {
                        k.decode(&st);
                        if let Some(r) = k.get_result(&st)
                            && !r.keyword.is_empty()
                        {
                            got = Some(r.keyword.clone());
                            k.reset(&st);
                        }
                    }
                    if let Some(g) = got {
                        found.push(format!("{} {g}", name.rsplit(['/', '\\']).next().unwrap()));
                    }
                }
                found
            };
            let p = hits(&pos);
            let n = hits(&neg);
            println!(
                "score {score} threshold {thr}: woke {}/{} tries, false {}/{} ordinary",
                p.len(),
                pos.len(),
                n.len(),
                neg.len()
            );
            if std::env::var("SHOW").is_ok() {
                for x in &p {
                    println!("   woke: {x}");
                }
                for x in &n {
                    println!("   false: {x}");
                }
            }
        }
    }
}
