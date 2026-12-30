use crate::bounded_text::bounded_text_rule;
use crate::prompt_identity::prompt_identity_text;
use crate::stale_turn_evidence_rules::{stale_hex_byte, stream_parser_ready};

verus! {

pub open spec fn target_coordinates(target: &StaleTurnTarget) -> (Seq<char>, Seq<char>, Seq<char>, Seq<char>, u64, Seq<char>, u64, Seq<char>, u64, u64, u64, Option<Seq<char>>) {
    (target.sandbox_id@, target.slot.0@, target.runtime.0@, target.runtime_boot@,
        target.runtime_generation, target.conversation_id@, target.conversation_generation,
        target.command_id@, target.operation_sequence, target.turn_sequence, target.writer_epoch,
        match &target.stream_id { Some(stream) => Some(stream@), None => None })
}

pub open spec fn stale_target_echo(left: &StaleTurnTarget, right: &StaleTurnTarget, result: bool) -> bool {
    result == (target_coordinates(left) == target_coordinates(right))
}

pub open spec fn stale_hex(bytes: Seq<u8>, width: usize) -> bool {
    bytes.len() == width && (forall |i: int| 0 <= i < width ==> stale_hex_byte(#[trigger] bytes[i]))
}

pub open spec fn target_identifies_stop(target: &StaleTurnTarget, parsed: bool) -> bool {
    &&& bounded_text_rule(target.sandbox_id@, 256, false)
    &&& bounded_text_rule(target.slot.0@, 256, false)
    &&& bounded_text_rule(target.runtime.0@, 512, false)
    &&& bounded_text_rule(target.conversation_id@, 1024, false)
    &&& bounded_text_rule(target.command_id@, 256, false)
    &&& stale_hex(vstd::utf8::encode_utf8(target.runtime_boot@), 32)
    &&& target.runtime_generation > 0
    &&& target.conversation_generation > 0
    &&& target.operation_sequence > 0
    &&& target.turn_sequence > 0
    &&& target.writer_epoch > 0
    &&& match &target.stream_id {
        None => true,
        Some(stream) => parsed && vstd::utf8::encode_utf8(stream@).len() == 36,
    }
}

pub open spec fn stale_target_admission(target: &StaleTurnTarget, parsed: bool, result: bool) -> bool {
    result == target_identifies_stop(target, parsed)
}

pub open spec fn stale_use_admission(
    seal: &StaleTurnSeal, expected: &StaleTurnTarget, use_case: SealMatching<'_>, result: bool,
) -> bool {
    result == match use_case {
        SealMatching::AdmittedStop(key) => (seal.version, seal.stop_receipt_id@) == (1u32, key@),
        SealMatching::Sealed => seal.version == 1,
        SealMatching::Unwritten => seal.version == 2 && expected.stream_id.is_some(),
    }
}

pub open spec fn stale_seal_evidence(
    seal: &StaleTurnSeal, expected: &StaleTurnTarget, prompt: &PromptIdentity, parsed: bool,
) -> bool {
    let stream = match &seal.output {
        SealedOutput::Empty { stream_id } => stream_id,
        SealedOutput::Through { source } => &source.stream_id,
    };
    &&& prompt_identity_text(prompt) == seal.prompt_id@
    &&& bounded_text_rule(seal.stop_receipt_id@, 256, false)
    &&& parsed
    &&& vstd::utf8::encode_utf8(stream@).len() == 36
    &&& match &expected.stream_id { Some(expected_stream) => expected_stream@ == stream@, None => true }
    &&& match &seal.output {
        SealedOutput::Empty { .. } => true,
        SealedOutput::Through { source } =>
            source.native_conversation_id@ == expected.conversation_id@
            && 0 < source.cursor < u64::MAX
            && stale_hex(vstd::utf8::encode_utf8(source.payload_sha256@), 64),
    }
}

pub open spec fn stale_seal_payload(
    seal: &StaleTurnSeal, expected: &StaleTurnTarget, prompt: &PromptIdentity, parsed: bool, result: bool,
) -> bool {
    result == stale_seal_evidence(seal, expected, prompt, parsed)
}


#[verifier::prophetic]
pub open spec fn stale_target_probe_ready<'a, P: Fn(&'a String) -> bool>(target: &'a StaleTurnTarget, parse: P) -> bool {
    match &target.stream_id {
        Some(stream) => target_identifies_stop(target, true) ==> stream_parser_ready(stream, parse),
        None => true,
    }
}

#[verifier::prophetic]
pub open spec fn stale_target_with_parser<'a, P: Fn(&'a String) -> bool>(
    target: &'a StaleTurnTarget, parse: P, result: bool,
) -> bool {
    if !target_identifies_stop(target, true) {
        !result
    } else {
        match &target.stream_id {
            None => result,
            Some(stream) => parse.ensures((stream,), result),
        }
    }
}

pub open spec fn seal_output_stream(seal: &StaleTurnSeal) -> &String {
    match &seal.output {
        SealedOutput::Empty { stream_id } => stream_id,
        SealedOutput::Through { source } => &source.stream_id,
    }
}

#[verifier::prophetic]
pub open spec fn stale_match_probes_ready<'a, P, H>(seal: &'a StaleTurnSeal, target: &'a StaleTurnTarget, parse: P, hash: H) -> bool
where P: Fn(&'a String) -> bool, H: FnOnce(&'a String, u64, u64) -> PromptIdentity,
{
    &&& stale_target_probe_ready(target, parse)
    &&& parse.requires((seal_output_stream(seal),))
    &&& hash.requires((&target.conversation_id, target.conversation_generation, target.turn_sequence))
}

#[verifier::prophetic]
pub open spec fn stale_target_match_observed<'a, P, H>(
    seal: &'a StaleTurnSeal, target: &'a StaleTurnTarget, parse: P, hash: H, result: bool,
) -> bool
where P: Fn(&'a String) -> bool, H: FnOnce(&'a String, u64, u64) -> PromptIdentity,
{
    if target_coordinates(&seal.target) != target_coordinates(target) {
        !result
    } else if stale_target_with_parser(target, parse, false) && !result {
        true
    } else {
        stale_target_with_parser(target, parse, true)
        && exists |prompt: PromptIdentity|
            #[trigger] hash.ensures((&target.conversation_id, target.conversation_generation, target.turn_sequence), prompt)
            && if !stale_seal_evidence(seal, target, &prompt, true) {
                !result
            } else {
                parse.ensures((seal_output_stream(seal),), result)
            }
    }
}

#[verifier::prophetic]
pub open spec fn admitted_stop_matches_rule<'a, P, H>(
    seal: &'a StaleTurnSeal, target: &'a StaleTurnTarget, key: &str, parse: P, hash: H, result: bool,
) -> bool
where P: Fn(&'a String) -> bool, H: FnOnce(&'a String, u64, u64) -> PromptIdentity,
{
    if seal.version != 1 || key@ != seal.stop_receipt_id@ {
        !result
    } else {
        stale_target_match_observed(seal, target, parse, hash, result)
    }
}

#[verifier::prophetic]
pub open spec fn sealed_matches_rule<'a, P, H>(
    seal: &'a StaleTurnSeal, target: &'a StaleTurnTarget, parse: P, hash: H, result: bool,
) -> bool
where P: Fn(&'a String) -> bool, H: FnOnce(&'a String, u64, u64) -> PromptIdentity,
{
    if seal.version != 1 { !result } else { stale_target_match_observed(seal, target, parse, hash, result) }
}

#[verifier::prophetic]
pub open spec fn unwritten_matches_rule<'a, P, H>(
    seal: &'a StaleTurnSeal, target: &'a StaleTurnTarget, parse: P, hash: H, result: bool,
) -> bool
where P: Fn(&'a String) -> bool, H: FnOnce(&'a String, u64, u64) -> PromptIdentity,
{
    if seal.version != 2 || target.stream_id.is_none() {
        !result
    } else {
        stale_target_match_observed(seal, target, parse, hash, result)
    }
}

}
