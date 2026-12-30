//! Plain-data validation of process configuration tokens.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("process_config_decision_spec.rs");

use crate::access_config_decision::has_byte_prefix;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum TokenKind {
    AdmissionAgent,
    BotFatherBinding,
    TelegramUsername,
    CredentialReference,
    UsagePlan,
}

// Rule — Each token has its own legacy prefix, byte grammar, and inclusive length bounds.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures process_token_rule(kind, token@, valid)))]
#[allow(
    clippy::byte_char_slices,
    reason = "explicit prefix bytes are visible to Verus"
)]
pub fn process_token_valid(kind: TokenKind, token: &[u8]) -> bool {
    let (minimum, maximum, allow_dash) = match kind {
        TokenKind::AdmissionAgent => {
            if !has_byte_prefix(token, &[b'a', b'g', b't', b'_']) {
                return false;
            }
            (5usize, 128usize, false)
        }
        TokenKind::BotFatherBinding => {
            if !has_byte_prefix(token, &[b'b', b'n', b'd', b'_']) {
                return false;
            }
            (4, 128, false)
        }
        TokenKind::TelegramUsername => (5, 32, false),
        TokenKind::CredentialReference => (1, 128, true),
        TokenKind::UsagePlan => (0, 128, true),
    };
    if token.len() < minimum || token.len() > maximum {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= token.len(),
            process_token_bounds(kind, token@),
            allow_dash == permits_dash(kind),
            forall|i: int| 0 <= i < index ==> process_token_byte(#[trigger] token@[i], allow_dash),
        decreases token.len() - index
    ))]
    while index < token.len() {
        let byte = token[index];
        if !byte.is_ascii_alphanumeric() && byte != b'_' && !(allow_dash && byte == b'-') {
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_ADMISSION_COHORT: usize = 16;

// Rule — The admission group permits at most sixteen distinct Agent IDs.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures admission_cohort_count_rule(count, valid)))]
pub fn admission_cohort_count_valid(count: usize) -> bool {
    count <= MAX_ADMISSION_COHORT
}

// Rule — Gateway aliases allow no more than eight exact public API bases.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures gateway_alias_count_rule(count, valid)))]
pub fn gateway_alias_count_valid(count: usize) -> bool {
    count <= 8
}

// Rule — A staging-only setting is considered only for the exact staging environment.
#[cfg_attr(verus_keep_ghost, verus_spec(enabled => ensures staging_environment_rule(environment, enabled)))]
pub fn staging_environment(environment: Option<&str>) -> bool {
    environment == Some("staging")
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MIN_HTTP_CONNECTION_AGE: u64 = 30;
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_HTTP_CONNECTION_AGE: u64 = 86_400;

// Rule — A configured connection age is unpadded decimal between 30 and 86400 seconds.
#[cfg_attr(verus_keep_ghost, verus_spec(seconds => ensures http_connection_age_rule(raw@, seconds)))]
pub fn http_connection_age(raw: &[u8]) -> Option<u64> {
    if raw.is_empty() || raw[0] == b'0' {
        return None;
    }
    let seconds = crate::scalar_config_decision::unsigned_decimal(raw, false)?;
    if crate::scalar_config_decision::unsigned_in_range(
        seconds,
        MIN_HTTP_CONNECTION_AGE,
        MAX_HTTP_CONNECTION_AGE,
    ) {
        Some(seconds)
    } else {
        None
    }
}

// Rule — A repository bundle supplies only the public and managed image list keys.
#[cfg_attr(verus_keep_ghost, verus_spec(value => ensures repository_image_key_rule(key, public, managed, value)))]
pub fn repository_image_value<'a>(
    key: &str,
    public: Option<&'a str>,
    managed: Option<&'a str>,
) -> Option<&'a str> {
    if key == "CHRONO_PUBLIC_REPOSITORY_VERIFIED_RUNTIME_IMAGES" {
        public
    } else if key == "CHRONO_GITHUB_REPOSITORY_RUNTIME_IMAGES" {
        managed
    } else {
        None
    }
}

// Rule — Apply the relay only to its exact source endpoint and one named binding.
#[cfg_attr(verus_keep_ghost, verus_spec(applies =>
    ensures provider_relay_match_rule(source, endpoint, bindings@, binding, applies),
))]
pub fn provider_relay_applies(
    source: &str,
    endpoint: &str,
    bindings: &[String],
    binding: &str,
) -> bool {
    source == endpoint
        && crate::access_config_decision::contains_access_value(bindings, binding, false)
}
