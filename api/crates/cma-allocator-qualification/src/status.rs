//! Read the first matching status field using Rust's line and whitespace rules.

use std::io;

use crate::rules::{
    first_status_field, kib_value_end, parse_decimal, status_line_end, AFFINITY_PREFIX, RSS_PREFIX,
};

// formal: core — Read procfs as UTF-8 and apply the RSS field rule after a successful read. | rules::first_status_field
pub fn rss_kib() -> io::Result<usize> {
    // Missing procfs or an unsupported platform is a failed qualification.
    let status = std::fs::read_to_string("/proc/self/status")?;
    parse_rss_kib(&status)
}

// formal: core — Select the first exact RSS field and apply its unit and decimal rules. | rules::parse_decimal
pub fn parse_rss_kib(status: &str) -> io::Result<usize> {
    let unavailable = || io::Error::other("VmRSS in KiB is unavailable");
    let value = status_field(status, RSS_PREFIX).ok_or_else(unavailable)?;
    let end = kib_value_end(value.as_bytes()).ok_or_else(unavailable)?;
    // The exact ASCII suffix starts at a UTF-8 character boundary.
    parse_decimal(value[..end].trim().as_bytes()).ok_or_else(unavailable)
}

// formal: core — Borrow the first exact CPU affinity field, keeping the original trimming semantics. | rules::first_status_field
pub fn parse_affinity(status: &str) -> io::Result<&str> {
    status_field(status, AFFINITY_PREFIX)
        .ok_or_else(|| io::Error::other("CPU affinity is unavailable"))
}

// formal: blocked — Trim the selected first line value with Rust's Unicode whitespace rules. | UTF-8 trimming | The standard string-slice and Unicode trimming operations have no resolved proof. | public_run_checks_foreign_frees_and_propagates_failures
fn status_field<'a>(status: &'a str, prefix: &[u8]) -> Option<&'a str> {
    let start = first_status_field(status.as_bytes(), prefix)?;
    // Both callers supply exact ASCII field names ending at character boundaries.
    let value = &status[start + prefix.len()..];
    // LF and the end of the string are both UTF-8 character boundaries.
    Some(value[..status_line_end(value.as_bytes())].trim())
}
