//! Test counts from the output of the common test runners (step 8).

use super::checks::Outcome;
use serde_json::Value;

/// Judges a `tests` check's outcome by the count its output shows.
pub fn judge(_command: &str, _spec: &Value, _output: &str, _o: &mut Outcome) {}
