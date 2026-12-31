//! REST admission rules for revocation and account export requests.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("release_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum RevocationAdmissionError {
    Invalid,
    Unavailable,
}

/// Accept a share identifier only if it fits the byte limit and contains text.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures share_identifier_rule(value, result)))]
pub fn share_identifier(value: &str) -> bool {
    let bytes = value.as_bytes();
    if bytes.len() > 128 {
        return false;
    }
    let mut chars = value.chars();
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant bytes@ == value.spec_bytes(), bytes.len() <= 128,
            inspected_share_text(value@, vstd::std_specs::iter::IteratorSpec::remaining(&chars)),
        decreases vstd::std_specs::iter::IteratorSpec::remaining(&chars).len()
    ))]
    loop {
        let Some(character) = chars.next() else {
            return false;
        };
        if !character.is_whitespace() {
            return true;
        }
    }
}

/// Invalid share input wins even when there is no configured revocation port.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures revocation_admission_rule(service, share, revision, result)))]
pub fn revocation_admission<S>(
    service: Option<S>,
    share: &str,
    revision: u64,
) -> Result<S, RevocationAdmissionError> {
    if !share_identifier(share) || revision == 0 || revision > i64::MAX as u64 {
        return Err(RevocationAdmissionError::Invalid);
    }
    match service {
        Some(service) => Ok(service),
        None => Err(RevocationAdmissionError::Unavailable),
    }
}

/// The Link response can carry only a 64-byte ASCII hexadecimal operation ID.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures revocation_link_rule(operation@, result)))]
pub fn revocation_link_allowed(operation: &[u8]) -> bool {
    if operation.len() != 64 {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant operation.len() == 64, index <= 64,
            forall|i: int| 0 <= i < index ==> revocation_hex_byte(#[trigger] operation@[i]),
        decreases operation.len() - index
    ))]
    while index < operation.len() {
        let byte = operation[index];
        if !(byte.is_ascii_digit()
            || (b'A'..=b'F').contains(&byte)
            || (b'a'..=b'f').contains(&byte))
        {
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ExportAdmissionError {
    OwnerSessionRequired,
    InvalidQuery,
}

/// Require personal authority before revealing a malformed export query.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures export_admission_rule(authority, query, result)))]
pub fn export_query<A, Q, E>(
    authority: Option<A>,
    query: Result<Q, E>,
) -> Result<(A, Q), ExportAdmissionError> {
    let Some(authority) = authority else {
        return Err(ExportAdmissionError::OwnerSessionRequired);
    };
    match query {
        Ok(query) => Ok((authority, query)),
        Err(_) => Err(ExportAdmissionError::InvalidQuery),
    }
}

/// Only a canonical optional Agent cursor may reach the inventory service.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures export_cursor_rule(cursor, result)))]
pub fn export_cursor_allowed(cursor: Option<&[u8]>) -> bool {
    match cursor {
        Some(value) => crate::embed_identifier_valid(value),
        None => true,
    }
}

/// The retained transcript package includes a complete continuation or refuses.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures export_window_rule(turn, after, through, result)))]
pub fn export_window(
    turn: Option<u64>,
    after: Option<u64>,
    through: Option<u64>,
) -> Option<(u64, u64, u64)> {
    match (turn, after, through) {
        (Some(turn), Some(after), Some(through)) => Some((turn, after, through)),
        _ => None,
    }
}

// The maximum includes JSON Lines delimiters.
#[cfg_attr(verus_keep_ghost, verus_verify)]
const MAX_PAYLOAD_BYTES: usize = 1024 * 1024;

/// Extend the bounded payload only when the entire next write fits.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures export_append_rule(written, new, result)))]
pub fn export_append_allowed(written: usize, new: usize) -> bool {
    written <= MAX_PAYLOAD_BYTES && new <= MAX_PAYLOAD_BYTES - written
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum RevocationPartsError<B, K> {
    Body(B),
    Key(K),
}

/// Revocation routes surface the decoded-body refusal before missing key refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures revocation_parts_rule(body, key, result)))]
pub fn revocation_parts<B, K, BE, KE>(
    body: Result<B, BE>,
    key: Result<K, KE>,
) -> Result<(B, K), RevocationPartsError<BE, KE>> {
    let body = match body {
        Ok(body) => body,
        Err(error) => return Err(RevocationPartsError::Body(error)),
    };
    match key {
        Ok(key) => Ok((body, key)),
        Err(error) => Err(RevocationPartsError::Key(error)),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ShareAction<S, M> {
    Revoke(S),
    SetMode(S, M),
}

/// Keep the exact share identity and the submitted optional replacement mode.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures share_action_rule(share_id, mode, result)))]
pub fn share_action<S, M>(share_id: S, mode: Option<M>) -> ShareAction<S, M> {
    match mode {
        Some(mode) => ShareAction::SetMode(share_id, mode),
        None => ShareAction::Revoke(share_id),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct ExportTranscriptWindow {
    pub turn: Option<u64>,
    pub after: Option<u64>,
    pub through: Option<u64>,
    pub limit: u16,
}

/// Bind continuation evidence to the exact requested Agent. Initial requests
/// default to 32 records; an explicit limit is forwarded for domain validation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures transcript_request_rule(agent, cursor_agent, turn, after, through, limit, result)))]
pub fn export_transcript_request(
    agent: &str,
    cursor_agent: Option<&str>,
    turn: Option<u64>,
    after: Option<u64>,
    through: Option<u64>,
    limit: Option<u16>,
) -> Option<ExportTranscriptWindow> {
    if !crate::embed_identifier_valid(agent.as_bytes())
        || !crate::transcript_continuation(agent, cursor_agent, (turn, after, through), limit)
    {
        return None;
    }
    Some(ExportTranscriptWindow {
        turn,
        after,
        through,
        limit: limit.unwrap_or(32),
    })
}
