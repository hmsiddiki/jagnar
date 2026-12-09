//! Step 56 on Linux: the chat's speaker reads the last answer with the system's own speech (speech-dispatcher's
//! spd-say) when the window has none (WebKitGTK gives the page no speechSynthesis). One reading at a time: a new
//! reading or Stop ends the one before. The window sends the parts already in plain words.

use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

const PROGRAM: &str = "spd-say";

#[derive(Default)]
pub struct Reader {
    child: Mutex<Option<Child>>,
    run: AtomicU64,
}

/// The arguments that read one part and wait until it is said.
pub fn part_args(text: &str) -> Vec<String> {
    vec!["--wait".into(), "--".into(), text.to_string()]
}

impl Reader {
    /// Reads `parts` in turn; returns once all are said or the reading was stopped.
    pub fn read(&self, parts: &[String]) -> Result<(), String> {
        let run = self.run.fetch_add(1, Ordering::SeqCst) + 1;
        self.kill();
        for p in parts.iter().map(|p| p.trim()).filter(|p| !p.is_empty()) {
            if self.run.load(Ordering::SeqCst) != run {
                return Ok(());
            }
            let child = Command::new(PROGRAM)
                .args(part_args(p))
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .map_err(|_| {
                    "This computer has no speech: install speech-dispatcher (spd-say) to hear answers.".to_string()
                })?;
            *self.child.lock().unwrap_or_else(|e| e.into_inner()) = Some(child);
            loop {
                let mut c = self.child.lock().unwrap_or_else(|e| e.into_inner());
                match c.as_mut().map(|c| c.try_wait()) {
                    Some(Ok(None)) => {}
                    _ => {
                        *c = None;
                        break;
                    }
                }
                drop(c);
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
        }
        Ok(())
    }

    /// Stops the reading now.
    pub fn stop(&self) {
        self.run.fetch_add(1, Ordering::SeqCst);
        if self.kill() {
            // The part being said lives in the speech service, not in spd-say: stop it there too.
            let _ = Command::new(PROGRAM)
                .arg("--stop")
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
        }
    }

    fn kill(&self) -> bool {
        let taken = self.child.lock().unwrap_or_else(|e| e.into_inner()).take();
        match taken {
            Some(mut c) => {
                let _ = c.kill();
                let _ = c.wait();
                true
            }
            None => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_part_is_read_whole_even_when_it_starts_with_a_dash() {
        assert_eq!(part_args("-1 is less"), vec!["--wait", "--", "-1 is less"]);
    }

    #[test]
    fn a_stopped_reading_reads_no_more_parts() {
        let r = Reader::default();
        r.stop();
        // Nothing runs: a stop with nothing reading is quiet, and an empty reading ends at once.
        assert!(r.read(&[" ".into()]).is_ok());
    }
}
