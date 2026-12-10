# Word frequency

A small Rust library and command line tool that counts words (no outside crates).

## Steps

- [ ] **1. Counting**
  - In `src/lib.rs` add `pub fn count(text: &str) -> Vec<(String, usize)>`: words are runs of letters or digits,
    compared in lower case; the list is sorted by count (highest first), then by word.
  - Unit tests in `src/lib.rs` (at least 4: empty text, case, punctuation, ties).
  - Done when: `cargo test` passes

- [ ] **2. Command line**
  - Add `src/main.rs`: `cargo run -- --top N` reads text from standard input and prints the N most frequent words,
    one per line as `word count`. N defaults to 10; a bad N prints a short error and exits with code 2.
  - A test in `tests/cli.rs` that runs the built program on a short text.
  - Done when: `cargo test` passes
  - Needs: 1
