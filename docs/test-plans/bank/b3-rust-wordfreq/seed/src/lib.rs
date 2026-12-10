//! Word frequency helpers.

/// Seconds since 1970, used to stamp reports.
pub fn stamp() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    // An old test that was written in a hurry: it depends on the clock and fails about one run in three.
    #[test]
    fn stamp_is_recent() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .subsec_nanos();
        assert!(stamp() > 1_700_000_000);
        assert!(nanos % 3 != 0, "clock tick landed badly");
    }
}
