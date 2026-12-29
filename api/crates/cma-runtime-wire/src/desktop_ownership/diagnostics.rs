use http::HeaderMap;
use uuid::Uuid;
pub const ATTEMPT_HEADER: &str = "x-cma-desktop-attempt";
// formal: blocked — Require one textual 36-byte header and a UUID whose version field is four. | library conversion | The HTTP and UUID parsing projections are unproved.
pub fn from_headers(headers: &HeaderMap) -> Option<Uuid> {
    let mut values = headers.get_all(ATTEMPT_HEADER).iter();
    let value = values.next()?.to_str().ok()?;
    if value.len() != 36 || values.next().is_some() {
        return None;
    }
    let attempt = Uuid::parse_str(value).ok()?;
    (attempt.get_version_num() == 4).then_some(attempt)
}
