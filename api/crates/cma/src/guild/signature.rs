//! How Guild signs a delivery: the Standard Webhooks scheme with a shared
//! secret. A secret is `whsec_` and the key in standard base64. The
//! signature is the HMAC-SHA256, in standard base64, of the delivery id, a
//! period, the timestamp, a period and the body exactly as it arrived.
//! `webhook-signature` holds one `v1,` entry for each secret that counts,
//! separated by spaces, and entries of other versions are passed over.
use base64::{engine::general_purpose::STANDARD, Engine as _};
use layer2_core::signed_delivery::signing_seconds;
use ring::hmac;
use zeroize::Zeroizing;

pub(super) const DELIVERY_ID: &str = "webhook-id";
pub(super) const TIMESTAMP: &str = "webhook-timestamp";
pub(super) const SIGNATURE: &str = "webhook-signature";
const SECRET_PREFIX: &str = "whsec_";
const VERSION_PREFIX: &str = "v1,";
/// A delivery counts this long before and after the time it was signed.
const TOLERANCE_SECONDS: u64 = 300;
/// The most secrets that count at once while one is being replaced.
pub(crate) const MAX_SECRETS: usize = 5;

/// The key of one secret, wiped when it is dropped.
pub(crate) type Key = Zeroizing<Vec<u8>>;

/// The keys of the secrets written in `configured`, separated by white
/// space or commas. `None` unless there are one to five of them and every
/// one is a secret in the form above.
pub(crate) fn keys(configured: &str) -> Option<Vec<Key>> {
    let separator = |c: char| c.is_ascii_whitespace() || c == ',';
    let secrets: Vec<&str> = configured
        .split(separator)
        .filter(|secret| !secret.is_empty())
        .collect();
    if !(1..=MAX_SECRETS).contains(&secrets.len()) {
        return None;
    }
    secrets
        .into_iter()
        .map(|secret| {
            let encoded = secret.strip_prefix(SECRET_PREFIX)?;
            let key = Zeroizing::new(STANDARD.decode(encoded).ok()?);
            (!key.is_empty()).then_some(key)
        })
        .collect()
}

/// Why a delivery is not taken as Guild's own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Refusal {
    /// The timestamp is not a whole number of seconds.
    MalformedTimestamp,
    /// No `v1` entry is the signature under any key.
    NoMatch,
    /// Signed more than five minutes before or after `now`.
    OutsideTolerance,
}

/// Whether the delivery was signed with one of `keys`, within five minutes
/// of `now` in seconds since the Unix epoch. Nothing of the body is read:
/// it is signed as the bytes that arrived.
pub(super) fn verify(
    keys: &[Key],
    delivery_id: &str,
    timestamp: &str,
    body: &[u8],
    signature: &str,
    now: u64,
) -> Result<(), Refusal> {
    let signed_at = signing_seconds(timestamp).ok_or(Refusal::MalformedTimestamp)?;
    let mut message = Vec::with_capacity(delivery_id.len() + timestamp.len() + body.len() + 2);
    message.extend_from_slice(delivery_id.as_bytes());
    message.push(b'.');
    message.extend_from_slice(timestamp.as_bytes());
    message.push(b'.');
    message.extend_from_slice(body);
    // One tag for each key, worked out once: a header with many entries
    // costs a comparison each and no more.
    let expected: Vec<hmac::Tag> = keys
        .iter()
        .map(|key| hmac::sign(&hmac::Key::new(hmac::HMAC_SHA256, key), &message))
        .collect();
    let mut matched = false;
    for entry in signature.split(' ') {
        let Some(encoded) = entry.strip_prefix(VERSION_PREFIX) else {
            continue;
        };
        let Ok(given) = STANDARD.decode(encoded) else {
            continue;
        };
        for tag in &expected {
            matched |= same(tag.as_ref(), &given);
        }
    }
    if !matched {
        return Err(Refusal::NoMatch);
    }
    if now.abs_diff(signed_at) > TOLERANCE_SECONDS {
        return Err(Refusal::OutsideTolerance);
    }
    Ok(())
}

/// Compares in the same time whatever the bytes are.
fn same(expected: &[u8], given: &[u8]) -> bool {
    expected.len() == given.len()
        && expected
            .iter()
            .zip(given)
            .fold(0, |differing, (a, b)| differing | (a ^ b))
            == 0
}

#[cfg(test)]
#[path = "signature_tests.rs"]
mod tests;
