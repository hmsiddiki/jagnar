# Patched crates

- `sherpa-onnx/`: sherpa-onnx 2.0.3 from crates.io (Apache-2.0, k2-fsa) with one change: `OfflineRecognizerResult`
  keeps the `emotion` and `event` fields the library already sends for SenseVoice (src/offline_asr.rs, marked
  "Jagnar patch"). Used through `[patch.crates-io]` in ../Cargo.toml; drop it once upstream has the fields.
