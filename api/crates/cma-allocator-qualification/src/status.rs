//! Read the first matching status field using Rust's line and whitespace rules.

use std::io;

use crate::rules::{AFFINITY_PREFIX, RSS_PREFIX, kib_value_end, parse_decimal, status_has_prefix};

// formal: core — Read procfs as UTF-8 and apply the RSS field rule after a successful read. | rules::status_has_prefix
pub fn rss_kib() -> io::Result<usize> {
    // Missing procfs or an unsupported platform is a failed qualification.
    let status = std::fs::read_to_string("/proc/self/status")?;
    parse_rss_kib(&status)
}

// formal: core — Select the first exact RSS field and apply its unit and decimal rules. | rules::parse_decimal
pub fn parse_rss_kib(status: &str) -> io::Result<usize> {
    for line in status.lines() {
        if status_has_prefix(line.as_bytes(), RSS_PREFIX) {
            // The verified prefix and suffix are ASCII, so their lengths
            // identify UTF-8 boundaries.
            let value = line[RSS_PREFIX.len()..].trim();
            let Some(end) = kib_value_end(value.as_bytes()) else {
                break;
            };
            if let Some(rss) = parse_decimal(value[..end].trim().as_bytes()) {
                return Ok(rss);
            }
            // A later duplicate cannot replace a malformed first RSS value.
            break;
        }
    }
    Err(io::Error::other("VmRSS in KiB is unavailable"))
}

// formal: core — Borrow the first exact CPU affinity field, keeping the original trimming semantics. | rules::status_has_prefix
pub fn parse_affinity(status: &str) -> io::Result<&str> {
    for line in status.lines() {
        if status_has_prefix(line.as_bytes(), AFFINITY_PREFIX) {
            return Ok(line[AFFINITY_PREFIX.len()..].trim());
        }
    }
    Err(io::Error::other("CPU affinity is unavailable"))
}
