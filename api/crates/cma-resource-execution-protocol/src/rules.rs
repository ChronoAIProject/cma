use super::{Generation, ProtocolError, ProtocolResult, MAX_MESSAGE_BYTES};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

// Rule — Refuse an envelope larger than 32 KiB before decoding.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures size_result(length, r)))]
pub fn check_message_size(length: usize) -> ProtocolResult<()> {
    if length > MAX_MESSAGE_BYTES {
        return Err(ProtocolError::Capacity);
    }
    Ok(())
}

// Rule — Refuse oversized input before decoding. Otherwise retain the decoded value or report invalid identity.
#[cfg_attr(verus_keep_ghost, verus_spec(r => requires length <= 32768 ==> decode.requires(()), ensures bounded_result(length, decode, r)))]
pub fn decode_bounded<T, E, F>(length: usize, decode: F) -> ProtocolResult<T>
where
    F: FnOnce() -> Result<T, E>,
{
    check_message_size(length)?;
    match decode() {
        Ok(value) => Ok(value),
        Err(_) => Err(ProtocolError::InvalidIdentity),
    }
}

// Rule — Require exactly 64 lowercase hexadecimal bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures digest_result(bytes@, r)))]
pub fn check_digest_text(bytes: &[u8]) -> ProtocolResult<()> {
    if bytes.len() != 64 {
        return Err(ProtocolError::InvalidIdentity);
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant index <= bytes.len(), hex_prefix(bytes@, index as int), decreases bytes.len() - index))]
    while index < bytes.len() {
        let byte = bytes[index];
        if !(byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)) {
            return Err(ProtocolError::InvalidIdentity);
        }
        index += 1;
    }
    Ok(())
}

// Rule — Return the complete input text on a valid digest and InvalidIdentity otherwise.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures digest_input_result(value, result)))]
pub fn check_digest_input(value: &str) -> ProtocolResult<&str> {
    check_digest_text(value.as_bytes())?;
    Ok(value)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ClosingBinding<C, S> {
    Channel { authority: C, watermark: Generation },
    Share { family: S, watermark: Generation },
}

// Rule — A share revision cannot exceed the policy revision.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures revision_result(share, policy, r)))]
pub fn check_share_revision(share: u64, policy: u64) -> ProtocolResult<()> {
    if share > policy {
        return Err(ProtocolError::InvalidIdentity);
    }
    Ok(())
}

// Rule — Channel closing checks its authority. Share closing requires a grant and checks its family.
#[cfg_attr(verus_keep_ghost, verus_spec(r => requires closing_comparisons_available(binding, granted_family, channel_matches, family_matches), ensures closing_binding_result(binding, granted_family, channel_matches, family_matches, r)))]
pub fn select_closing_binding<C, S, FC, FS>(
    binding: ClosingBinding<C, S>,
    granted_family: Option<S>,
    channel_matches: FC,
    family_matches: FS,
) -> Option<(bool, Generation)>
where
    FC: FnOnce(C) -> bool,
    FS: FnOnce(S, S) -> bool,
{
    match (binding, granted_family) {
        (
            ClosingBinding::Channel {
                authority,
                watermark,
            },
            _,
        ) => Some((channel_matches(authority), watermark)),
        (ClosingBinding::Share { family, watermark }, Some(granted)) => {
            Some((family_matches(family, granted), watermark))
        }
        (ClosingBinding::Share { .. }, None) => None,
    }
}

// Rule — Only a matching closing binding supplies the closing watermark.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures closing_result(closing, r)))]
pub fn choose_watermark(closing: Option<(bool, Generation)>) -> ProtocolResult<Generation> {
    match closing {
        Some((true, watermark)) => Ok(watermark),
        _ => Err(ProtocolError::EvidenceMismatch),
    }
}

// Rule — The authenticated sender must match the sender in the request.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures sender_result(matches, r)))]
pub fn check_sender(matches: bool) -> ProtocolResult<()> {
    if !matches {
        return Err(ProtocolError::AudienceMismatch);
    }
    Ok(())
}

// Rule — The supplied evidence must equal the retained evidence.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures evidence_result(matches, r)))]
pub fn check_evidence(matches: bool) -> ProtocolResult<()> {
    if !matches {
        return Err(ProtocolError::EvidenceMismatch);
    }
    Ok(())
}

// Rule — Reject a sender mismatch before a request mismatch, then return the closing result unchanged.
#[cfg_attr(verus_keep_ghost, verus_spec(r => requires request_callbacks_ready(sender_matches, retained, closing), ensures request_evidence_result(sender_matches, retained, closing, r)))]
pub fn check_request_evidence<R, C>(
    sender_matches: bool,
    retained: R,
    closing: C,
) -> ProtocolResult<Generation>
where
    R: FnOnce() -> bool,
    C: FnOnce() -> ProtocolResult<Generation>,
{
    check_sender(sender_matches)?;
    check_evidence(retained())?;
    closing()
}

// Rule — The receipt names the closing watermark and retained barrier, stops strictly later and closes submitters.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures fence_result(durable, closing, recorded, barrier, stop, closed, r)))]
pub fn check_receipt_fence(
    durable: u64,
    closing: u64,
    recorded: u64,
    barrier: u64,
    stop: u64,
    closed: bool,
) -> ProtocolResult<()> {
    if durable != closing || recorded != barrier || stop <= barrier || !closed {
        return Err(ProtocolError::EvidenceMismatch);
    }
    Ok(())
}

// Rule — A nonblank identifier occupies at most 128 bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures id_shape_result(blank, length, r)))]
pub fn check_id_shape(blank: bool, length: usize) -> ProtocolResult<()> {
    if blank || length > 128 {
        return Err(ProtocolError::InvalidIdentity);
    }
    Ok(())
}

// Rule — A control character anywhere in the identifier invalidates it.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures id_control_result(has_control, r)))]
pub fn check_id_control(has_control: bool) -> ProtocolResult<()> {
    if has_control {
        return Err(ProtocolError::InvalidIdentity);
    }
    Ok(())
}

// Rule — Require a nonblank identifier of at most 128 bytes with no control characters.
#[cfg_attr(verus_keep_ghost, verus_spec(r => requires id_scan_ready(blank, length, scan), ensures opaque_id_result(blank, length, scan, r)))]
pub fn check_opaque_id<F>(blank: bool, length: usize, scan: F) -> ProtocolResult<()>
where
    F: FnOnce() -> bool,
{
    check_id_shape(blank, length)?;
    check_id_control(scan())
}

// Rule — Return the original text if it fits 128 UTF-8 bytes, is nonblank, and contains no control scalar.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures opaque_text_result(value, result)))]
pub fn check_opaque_text(value: &str) -> ProtocolResult<&str> {
    let bytes = value.as_bytes();
    let byte_len = bytes.len();
    let mut nonblank = false;
    let mut has_control = false;
    if byte_len <= 128 {
        let characters = value.chars();
        #[cfg_attr(
            verus_keep_ghost,
            verus_spec(
                scalars =>
                invariant opaque_text_prefix(
                    value@, vstd::std_specs::iter::IteratorSpec::remaining(&scalars.iter),
                    nonblank, has_control,
                ),
                ensures
                    nonblank == opaque_nonblank(value@, value@.len() as int),
                    has_control == opaque_has_control(value@, value@.len() as int),
                decreases vstd::std_specs::iter::IteratorSpec::remaining(&scalars.iter).len()
            )
        )]
        for scalar in characters {
            nonblank = nonblank || !scalar.is_whitespace();
            // Unicode General Category Cc consists of these two ranges.
            has_control |= matches!(scalar, '\0'..='\u{1f}' | '\u{7f}'..='\u{9f}');
        }
    }
    check_opaque_id(
        !nonblank,
        byte_len,
        #[cfg_attr(verus_keep_ghost, verus_spec(result: bool => ensures result == has_control))]
        || has_control,
    )?;
    Ok(value)
}

// Rule — Preserve the decoder's error or check the decoded unsigned value as a generation.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures generation_decode_result(decoded, r)))]
pub fn check_decoded_generation<E>(
    decoded: Result<u64, E>,
) -> Result<ProtocolResult<Generation>, E> {
    Ok(Generation::new(decoded?))
}

// Rule — Preserve the decoder error or validated value, or convert the exact validation refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(result => requires identity_error_converter_ready(custom), ensures identity_decode_outcome(decoded, custom, result)))]
pub fn finish_identity_decode<T, E, F>(
    decoded: Result<ProtocolResult<T>, E>,
    custom: F,
) -> Result<T, E>
where
    F: FnOnce(ProtocolError) -> E,
{
    match decoded {
        Err(error) => Err(error),
        Ok(Ok(value)) => Ok(value),
        Ok(Err(refusal)) => Err(custom(refusal)),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct IdentityExpectation(pub &'static str);

impl IdentityExpectation {
    // Projection — Return the complete text supplied to the visitor's formatter.
    #[cfg_attr(verus_keep_ghost, verus_spec(text => ensures identity_expectation_text(self, text)))]
    pub fn as_str(&self) -> &'static str {
        self.0
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum Diagnostic {
    OpaqueIdDebug,
    OpaqueIdExpected,
    DigestDebug,
    DigestExpected,
}

// Rule — Select the complete fixed diagnostic for each identity formatter.
#[cfg_attr(verus_keep_ghost, verus_spec(text => ensures diagnostic_text_rule(diagnostic, text)))]
pub fn diagnostic_text(diagnostic: Diagnostic) -> &'static str {
    match diagnostic {
        Diagnostic::OpaqueIdDebug => "OpaqueId([redacted])",
        Diagnostic::OpaqueIdExpected => "a bounded opaque identifier",
        Diagnostic::DigestDebug => "Digest([redacted])",
        Diagnostic::DigestExpected => "a lowercase SHA-256 digest",
    }
}
