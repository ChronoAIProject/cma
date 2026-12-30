use crate::{
    bounded_text::valid,
    prompt_identity::PromptIdentity,
    stale_turn::{SealedOutput, StaleTurnSeal, StaleTurnTarget, SEAL_VERSION, UNWRITTEN_VERSION},
    stale_turn_evidence_rules::{ascii_hex_has_width, stream_evidence_matches, valid_stream_with},
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("stale_turn_match_rules_spec.rs");

// Rule — Check the exact identifiers and nonzero coordinates of the requested stop target.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures stale_target_admission(target, parsed_stream, result)))]
pub fn target_allowed(target: &StaleTurnTarget, parsed_stream: bool) -> bool {
    valid(target.sandbox_id.as_str(), 256, false)
        && valid(target.slot.0.as_str(), 256, false)
        && valid(target.runtime.0.as_str(), 512, false)
        && ascii_hex_has_width(target.runtime_boot.as_str().as_bytes(), 32)
        && target.runtime_generation != 0
        && valid(target.conversation_id.as_str(), 1024, false)
        && target.conversation_generation != 0
        && valid(target.command_id.as_str(), 256, false)
        && target.operation_sequence != 0
        && target.turn_sequence != 0
        && target.writer_epoch != 0
        && match &target.stream_id {
            None => true,
            Some(stream) => {
                stream_evidence_matches(stream.as_str().as_bytes().len(), parsed_stream)
            }
        }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum SealMatching<'a> {
    AdmittedStop(&'a str),
    Sealed,
    Unwritten,
}

// Rule — Admit only the version for the requested seal use and bind its stop key or stream.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures stale_use_admission(seal, expected, use_case, result)))]
pub fn seal_use_allowed(
    seal: &StaleTurnSeal,
    expected: &StaleTurnTarget,
    use_case: SealMatching<'_>,
) -> bool {
    match use_case {
        SealMatching::AdmittedStop(key) => {
            seal.stop_receipt_id.as_str() == key && seal.version == SEAL_VERSION
        }
        SealMatching::Sealed => seal.version == SEAL_VERSION,
        SealMatching::Unwritten => {
            seal.version == UNWRITTEN_VERSION && expected.stream_id.is_some()
        }
    }
}

// Rule — A producer seal binds every field of the same target.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures stale_target_echo(left, right, result)))]
pub fn target_echo_agrees(left: &StaleTurnTarget, right: &StaleTurnTarget) -> bool {
    left.sandbox_id.as_str() == right.sandbox_id.as_str()
        && left.slot.0.as_str() == right.slot.0.as_str()
        && left.runtime.0.as_str() == right.runtime.0.as_str()
        && left.runtime_boot.as_str() == right.runtime_boot.as_str()
        && left.runtime_generation == right.runtime_generation
        && left.conversation_id.as_str() == right.conversation_id.as_str()
        && left.conversation_generation == right.conversation_generation
        && left.command_id.as_str() == right.command_id.as_str()
        && left.operation_sequence == right.operation_sequence
        && left.turn_sequence == right.turn_sequence
        && left.writer_epoch == right.writer_epoch
        && match (&left.stream_id, &right.stream_id) {
            (None, None) => true,
            (Some(left), Some(right)) => left.as_str() == right.as_str(),
            _ => false,
        }
}

// Rule — Bind the prompt, stop receipt, stream spelling and through position to the validated target.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures stale_seal_payload(seal, expected, prompt, parsed_output_stream, result)))]
pub fn seal_payload_agrees(
    seal: &StaleTurnSeal,
    expected: &StaleTurnTarget,
    prompt: &PromptIdentity,
    parsed_output_stream: bool,
) -> bool {
    if seal.prompt_id.as_str() != prompt.as_str()
        || !valid(seal.stop_receipt_id.as_str(), 256, false)
    {
        return false;
    }
    match &seal.output {
        SealedOutput::Empty { stream_id } => {
            stream_evidence_matches(stream_id.as_str().as_bytes().len(), parsed_output_stream)
                && match &expected.stream_id {
                    Some(expected) => expected.as_str() == stream_id.as_str(),
                    None => true,
                }
        }
        SealedOutput::Through { source } => {
            stream_evidence_matches(
                source.stream_id.as_str().as_bytes().len(),
                parsed_output_stream,
            ) && match &expected.stream_id {
                Some(expected) => expected.as_str() == source.stream_id.as_str(),
                None => true,
            } && source.native_conversation_id.as_str() == expected.conversation_id.as_str()
                && 0 < source.cursor
                && source.cursor < u64::MAX
                && ascii_hex_has_width(source.payload_sha256.as_str().as_bytes(), 64)
        }
    }
}

// Rule — Resolve the optional stream with the UUID library only after the other target constraints hold.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires stale_target_probe_ready(target, parse),
    ensures stale_target_with_parser(target, parse, result),
))]
pub fn target_allowed_with<'a>(
    target: &'a StaleTurnTarget,
    parse: impl Fn(&'a String) -> bool,
) -> bool {
    if !target_allowed(target, true) {
        return false;
    }
    match &target.stream_id {
        None => true,
        Some(stream) => valid_stream_with(stream, parse),
    }
}

// Rule — Bind all producer evidence and use only the observed UUID and prompt digest for this target.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires stale_match_probes_ready(seal, expected, parse, hash),
    ensures stale_target_match_observed(seal, expected, parse, hash, result),
))]
pub fn matches_target<'a, P, H>(
    seal: &'a StaleTurnSeal,
    expected: &'a StaleTurnTarget,
    parse: P,
    hash: H,
) -> bool
where
    P: Fn(&'a String) -> bool + Copy,
    H: FnOnce(&'a String, u64, u64) -> PromptIdentity,
{
    if !target_echo_agrees(&seal.target, expected) || !target_allowed_with(expected, parse) {
        return false;
    }
    let prompt = hash(
        &expected.conversation_id,
        expected.conversation_generation,
        expected.turn_sequence,
    );
    if seal.prompt_id.as_str() != prompt.as_str()
        || !valid(seal.stop_receipt_id.as_str(), 256, false)
    {
        return false;
    }
    let stream = match &seal.output {
        SealedOutput::Empty { stream_id } => stream_id,
        SealedOutput::Through { source } => &source.stream_id,
    };
    let parsed = valid_stream_with(stream, parse);
    seal_payload_agrees(seal, expected, &prompt, parsed)
}

// Rule — Match the exact admitted version and full retained target evidence.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires stale_match_probes_ready(seal, expected, parse, hash),
    ensures admitted_stop_matches_rule(seal, expected, key, parse, hash, result),
))]
pub fn admitted_stop_matches<'a, P, H>(
    seal: &'a StaleTurnSeal,
    expected: &'a StaleTurnTarget,
    key: &str,
    parse: P,
    hash: H,
) -> bool
where
    P: Fn(&'a String) -> bool + Copy,
    H: FnOnce(&'a String, u64, u64) -> PromptIdentity,
{
    seal_use_allowed(seal, expected, SealMatching::AdmittedStop(key))
        && matches_target(seal, expected, parse, hash)
}

// Rule — Match the exact sealed version and full retained target evidence.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires stale_match_probes_ready(seal, expected, parse, hash),
    ensures sealed_matches_rule(seal, expected, parse, hash, result),
))]
pub fn sealed_matches<'a, P, H>(
    seal: &'a StaleTurnSeal,
    expected: &'a StaleTurnTarget,
    parse: P,
    hash: H,
) -> bool
where
    P: Fn(&'a String) -> bool + Copy,
    H: FnOnce(&'a String, u64, u64) -> PromptIdentity,
{
    seal_use_allowed(seal, expected, SealMatching::Sealed)
        && matches_target(seal, expected, parse, hash)
}

// Rule — Match the exact unwritten version and full retained target evidence.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires stale_match_probes_ready(seal, expected, parse, hash),
    ensures unwritten_matches_rule(seal, expected, parse, hash, result),
))]
pub fn unwritten_matches<'a, P, H>(
    seal: &'a StaleTurnSeal,
    expected: &'a StaleTurnTarget,
    parse: P,
    hash: H,
) -> bool
where
    P: Fn(&'a String) -> bool + Copy,
    H: FnOnce(&'a String, u64, u64) -> PromptIdentity,
{
    seal_use_allowed(seal, expected, SealMatching::Unwritten)
        && matches_target(seal, expected, parse, hash)
}
