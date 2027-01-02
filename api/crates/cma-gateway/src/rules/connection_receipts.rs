//! Match connection receipts and validate their observed URL fields.
use super::audit::field_matches;
use super::provider_keys::key_name_field;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("connection_receipts_spec.rs");

// Rule — A receipt belongs to the exact requested connection or returns the supplied refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures connection_receipt_id_rule(expected, received, refusal, result)))]
pub fn connection_receipt<E>(expected: &str, received: &str, refusal: E) -> Result<(), E> {
    if received == expected {
        Ok(())
    } else {
        Err(refusal)
    }
}

// Rule — Connection metadata has a nonempty status and bounded UTF-8 status and label bytes.
#[allow(
    clippy::needless_as_bytes,
    reason = "Verus links the borrowed byte views to the original fields"
)]
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures connection_receipt_text_rule(status, label, result)))]
pub fn connection_text_allowed(status: &str, label: Option<&str>) -> bool {
    let size = status.as_bytes().len();
    size != 0
        && size <= 64
        && match label {
            Some(label) => label.as_bytes().len() <= 256,
            None => true,
        }
}

// Rule — A setup token is a nonempty path component in the documented ASCII alphabet.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures connection_setup_token_rule(bytes@, offset, result)))]
pub fn connection_setup_token(bytes: &[u8], offset: usize) -> bool {
    if offset >= bytes.len() {
        return false;
    }
    let mut index = offset;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant offset <= index <= bytes.len(), offset < bytes.len(),
            forall |i: int| offset <= i < index ==> setup_token_byte(#[trigger] bytes@[i]),
        decreases bytes.len() - index
    ))]
    while index < bytes.len() {
        let byte = bytes[index];
        if !(byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.')) {
            return false;
        }
        index += 1;
    }
    true
}

// Rule — A hosted setup URL must have the exact configured prefix and a nonempty token in the allowed alphabet.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures connection_setup_prefix_rule(bytes@, prefix@, result)))]
pub fn connection_setup_prefix(bytes: &[u8], prefix: &[u8]) -> bool {
    match key_name_field(bytes, 0, prefix) {
        Some(offset) => connection_setup_token(bytes, offset),
        None => false,
    }
}

// Rule — A setup token must be confined to at least one of the complete configured prefixes.
#[cfg_attr(verus_keep_ghost, verus_spec(found => ensures found == setup_prefix_membership(bytes@, prefixes@)))]
pub fn connection_setup_prefixes(bytes: &[u8], prefixes: &[String]) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= prefixes.len(),
            forall |i: int| 0 <= i < index ==> !setup_prefix_at(bytes@, #[trigger] prefixes@[i]),
        decreases prefixes.len() - index,
    ))]
    while index < prefixes.len() {
        if connection_setup_prefix(bytes, prefixes[index].as_str().as_bytes()) {
            return true;
        }
        index += 1;
    }
    false
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct SetupUrl<'a> {
    pub original: &'a str,
    pub canonical: &'a str,
    pub prefixes: &'a [String],
    pub username: &'a str,
    pub has_password: bool,
    pub has_query: bool,
    pub has_fragment: bool,
}

// Rule — A setup URL is unchanged by parsing, confined to an allowed base and free of credentials, a query and a fragment.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures connection_setup_url_rule(url, result)))]
pub fn connection_setup_url(url: SetupUrl<'_>) -> bool {
    connection_setup_prefixes(url.original.as_bytes(), url.prefixes)
        && url.original == url.canonical
        && url.username.is_empty()
        && !url.has_password
        && !url.has_query
        && !url.has_fragment
}

// Rule — The connection target uses HTTPS without URL credentials.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures connection_target_url_rule(scheme, username, has_password, result)))]
pub fn connection_target_url(scheme: &str, username: &str, has_password: bool) -> bool {
    scheme == "https" && username.is_empty() && !has_password
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct TargetUrl<'a> {
    pub scheme: &'a str,
    pub username: &'a str,
    pub has_password: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ConnectionIssue {
    Reference,
    Text,
    SetupParse,
    SetupPolicy,
    TargetParse,
    TargetPolicy,
}

// Rule — Select the first refusal on the original receipt, including both optional URL observations.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures connection_validation_rule(
    reference, status, label, setup, target, result,
)))]
pub fn connection_validation(
    reference: &str,
    status: &str,
    label: Option<&str>,
    setup: Option<Result<SetupUrl<'_>, ()>>,
    target: Option<Result<TargetUrl<'_>, ()>>,
) -> Result<(), ConnectionIssue> {
    if super::target_text::connection_reference(reference, ()).is_err() {
        return Err(ConnectionIssue::Reference);
    }
    if !connection_text_allowed(status, label) {
        return Err(ConnectionIssue::Text);
    }
    if let Some(parsed) = setup {
        let Ok(url) = parsed else {
            return Err(ConnectionIssue::SetupParse);
        };
        if !connection_setup_url(url) {
            return Err(ConnectionIssue::SetupPolicy);
        }
    }
    if let Some(parsed) = target {
        let Ok(url) = parsed else {
            return Err(ConnectionIssue::TargetParse);
        };
        if !connection_target_url(url.scheme, url.username, url.has_password) {
            return Err(ConnectionIssue::TargetPolicy);
        }
    }
    Ok(())
}

// Rule — An incomplete census has no usable connection or channel counts.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures connection_census_rule(complete, connections, channels, result)))]
pub fn connection_census(complete: bool, connections: u64, channels: u64) -> Option<(u64, u64)> {
    if complete {
        Some((connections, channels))
    } else {
        None
    }
}

// Rule — A callback matches the complete expected URL string.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures connection_callback_rule(expected, received, result)))]
pub fn connection_callback_allowed(expected: Option<&str>, received: &str) -> bool {
    field_matches(expected, Some(received))
}

// Rule — A callback must match at least one exact complete URL built from the configured bases.
#[cfg_attr(verus_keep_ghost, verus_spec(found => ensures found == callback_url_membership(expected@, received)))]
pub fn connection_callback_in(expected: &[Option<String>], received: &str) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= expected.len(),
            forall |i: int| 0 <= i < index ==> !callback_matches_at(#[trigger] expected@[i], received),
        decreases expected.len() - index,
    ))]
    while index < expected.len() {
        if let Some(candidate) = &expected[index] {
            if connection_callback_allowed(Some(candidate.as_str()), received) {
                return true;
            }
        }
        index += 1;
    }
    false
}

// Rule — The provider scan returns only rows with the exact ready status.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures connection_ready_rule(status, result)))]
pub fn connection_ready(status: &str) -> bool {
    status == "ready"
}

// Rule — Twenty pages is the maximum number of connection pages fetched.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures connection_page_count_rule(fetched, result)))]
pub fn another_connection_page(fetched: u8) -> bool {
    fetched < 20
}

// Rule — Optional URL identifiers cannot be navigation segments.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures endpoint_segment_rule(id, result)))]
pub fn endpoint_segment_allowed(id: &str) -> bool {
    id != "." && id != ".."
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ChannelAdvance<'a> {
    pub old_version: u64,
    pub observed_version: u64,
    pub expected_agent_hash: Option<&'a str>,
    pub observed_agent_hash: &'a str,
    pub expected_key_id: Option<&'a str>,
    pub observed_key_id: &'a str,
    pub expected_route: Option<&'a str>,
    pub observed_routes: &'a [String],
}

// Rule — A successful reconfiguration advances the version and returns the exact requested custody and route.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures channel_advance_rule(update, result)))]
pub fn channel_advance_allowed(update: ChannelAdvance<'_>) -> bool {
    update.observed_version > update.old_version
        && field_matches(update.expected_agent_hash, Some(update.observed_agent_hash))
        && match update.expected_key_id {
            Some(key) => key == update.observed_key_id,
            None => update.observed_key_id.is_empty(),
        }
        && match update.expected_route {
            Some(route) => {
                update.observed_routes.len() == 1 && update.observed_routes[0].as_str() == route
            }
            None => update.observed_routes.is_empty(),
        }
}
