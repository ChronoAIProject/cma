//! Read the first matching status field using Rust's line and whitespace rules.

use std::io;

use crate::{
    rules::{kib_value_end, parse_decimal, AFFINITY_PREFIX},
    status_range::{rss_value, trim_range, value_range},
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
    let value = rss_value(status).ok_or_else(unavailable)?;
    let end = kib_value_end(value).ok_or_else(unavailable)?;
    // The exact ASCII suffix starts at a UTF-8 character boundary.
    let digits = &value[..end];
    let (start, end) = trim_range(digits);
    parse_decimal(&digits[start..end]).ok_or_else(unavailable)
}

// formal: core — Borrow the first exact CPU affinity field, keeping the original trimming semantics. | rules::first_status_field
pub fn parse_affinity(status: &str) -> io::Result<&str> {
    status_field(status, AFFINITY_PREFIX)
        .ok_or_else(|| io::Error::other("CPU affinity is unavailable"))
}

// formal: core — Borrow the exact byte range selected in the original UTF-8 status buffer. | status_range::value_range
fn status_field<'a>(status: &'a str, prefix: &[u8]) -> Option<&'a str> {
    let (start, end) = value_range(status.as_bytes(), prefix)?;
    // The callers supply ASCII prefixes. Trimming removes whole UTF-8 characters.
    Some(&status[start..end])
}
