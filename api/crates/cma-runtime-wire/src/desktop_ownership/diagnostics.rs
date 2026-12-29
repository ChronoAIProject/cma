use http::HeaderMap;
use uuid::Uuid;

mod attempt;

#[cfg(verus_keep_ghost)]
include!("diagnostics_exports_spec.rs");

pub const ATTEMPT_HEADER: &str = "x-cma-desktop-attempt";

// formal: core — Read the single diagnostic header and return its version-four UUID. | HTTP and UUID boundary | HeaderMap supplies repeated values and Uuid supplies the parsed value and version. | desktop_ownership::diagnostics::attempt::desktop_attempt_text
pub fn from_headers(headers: &HeaderMap) -> Option<Uuid> {
    let mut values = headers.get_all(ATTEMPT_HEADER).iter();
    let first = values.next().and_then(|value| value.to_str().ok());
    let value = attempt::desktop_attempt_text(first, values.next().is_some())?;
    let attempt = Uuid::parse_str(value).ok()?;
    attempt::desktop_attempt_value(attempt, attempt.get_version_num())
}
