mod stale_turn_match_client {
    use cma_runtime_wire::{
        prompt_identity::{prompt_identity_text, PromptIdentity},
        runtime::RuntimeHandle,
        stale_turn::{
            admitted_stop_matches, matches_target, seal_payload_agrees, seal_use_allowed, sealed_matches,
            stale_match_probes_ready, stale_target_probe_ready, target_allowed, target_allowed_with,
            target_echo_agrees, unwritten_matches,
            SealedOutput, SealMatching, StaleTurnSeal, StaleTurnTarget,
        },
        AgentSlot,
    };
    use vstd::prelude::*;
    use vstd::utf8::encode_utf8;

    verus! {

    spec fn fits(text: Seq<char>, limit: nat) -> bool {
        let bad = exists |i: int| 0 <= i < text.len() && {
            let c = #[trigger] text[i] as u32;
            c <= 31 || 127 <= c <= 159
        };
        0 < encode_utf8(text).len() <= limit && !bad
    }

    spec fn hex(text: Seq<char>, width: int) -> bool {
        let bytes = encode_utf8(text);
        let bad = exists |i: int| 0 <= i < bytes.len() && {
            let b = #[trigger] bytes[i];
            !(48 <= b <= 57 || 65 <= b <= 70 || 97 <= b <= 102)
        };
        bytes.len() == width && !bad
    }

    spec fn compatible_stream(expected: &Option<String>, observed: Seq<char>) -> bool {
        match expected {
            Some(stream) => stream@ == observed,
            None => true,
        }
    }

    pub fn check_stale_target_admission(target: &StaleTurnTarget, parsed: bool) {
        let accepted = target_allowed(target, parsed);
        let ghost invalid_stream = match &target.stream_id {
            Some(stream) => !parsed || encode_utf8(stream@).len() != 36,
            None => false,
        };
        let ghost observed = accepted == (fits(target.sandbox_id@, 256) && fits(target.slot.0@, 256)
            && fits(target.runtime.0@, 512) && fits(target.conversation_id@, 1024)
            && fits(target.command_id@, 256) && hex(target.runtime_boot@, 32)
            && target.runtime_generation > 0 && target.conversation_generation > 0
            && target.operation_sequence > 0 && target.turn_sequence > 0 && target.writer_epoch > 0
            && !invalid_stream);
        assert(observed); // checks stale_target_admission with check_stale_target_admission in stale_turn_match::stale_target_keeps_exact_field_bounds
    }

    pub fn check_stale_use_admission(seal: &StaleTurnSeal, target: &StaleTurnTarget, key: &str) {
        let admitted = seal_use_allowed(seal, target, SealMatching::AdmittedStop(key));
        let sealed = seal_use_allowed(seal, target, SealMatching::Sealed);
        let unwritten = seal_use_allowed(seal, target, SealMatching::Unwritten);
        let ghost observed = sealed == (seal.version == 1) && unwritten == (seal.version == 2 && target.stream_id.is_some())
            && admitted == (sealed && key@ == seal.stop_receipt_id@);
        assert(observed); // checks stale_use_admission with check_stale_use_admission in stale_turn_match::stale_seal_matches_only_its_version_key_and_target
        assert(!(sealed && unwritten));
    }

    pub fn check_stale_target_echo(left: &StaleTurnTarget, right: &StaleTurnTarget) {
        let accepted = target_echo_agrees(left, right);
        let ghost unequal_stream = match (&left.stream_id, &right.stream_id) {
            (None, None) => false,
            (Some(left), Some(right)) => left@ != right@,
            _ => true,
        };
        let ghost observed = accepted == !(left.sandbox_id@ != right.sandbox_id@ || left.slot.0@ != right.slot.0@
            || left.runtime.0@ != right.runtime.0@ || left.runtime_boot@ != right.runtime_boot@
            || left.runtime_generation != right.runtime_generation || left.conversation_id@ != right.conversation_id@
            || left.conversation_generation != right.conversation_generation || left.command_id@ != right.command_id@
            || left.operation_sequence != right.operation_sequence || left.turn_sequence != right.turn_sequence
            || left.writer_epoch != right.writer_epoch || unequal_stream);
        assert(observed); // checks stale_target_echo with check_stale_target_echo in stale_turn_match::stale_seal_matches_only_its_version_key_and_target
    }

    pub fn check_stale_seal_payload(
        seal: &StaleTurnSeal, target: &StaleTurnTarget, prompt: &PromptIdentity, parsed: bool,
    ) {
        let accepted = seal_payload_agrees(seal, target, prompt, parsed);
        let ghost output = match &seal.output {
            SealedOutput::Empty { stream_id } =>
                compatible_stream(&target.stream_id, stream_id@) && encode_utf8(stream_id@).len() == 36,
            SealedOutput::Through { source } =>
                compatible_stream(&target.stream_id, source.stream_id@)
                && encode_utf8(source.stream_id@).len() == 36
                && source.native_conversation_id@ == target.conversation_id@
                && 0 < source.cursor < u64::MAX && hex(source.payload_sha256@, 64),
        };
        let ghost observed = accepted == (parsed && output && seal.prompt_id@ == prompt_identity_text(prompt)
            && fits(seal.stop_receipt_id@, 256));
        assert(observed); // checks stale_seal_payload with check_stale_seal_payload in stale_turn_match::stale_seal_requires_prompt_receipt_and_exact_output_position
    }

    fn empty_target(epoch: u64) -> (target: StaleTurnTarget)
        ensures target == (StaleTurnTarget {
            sandbox_id: target.sandbox_id, slot: target.slot, runtime: target.runtime,
            runtime_boot: target.runtime_boot, runtime_generation: 1, conversation_id: target.conversation_id,
            conversation_generation: 2, command_id: target.command_id, operation_sequence: 3,
            turn_sequence: 4, writer_epoch: epoch, stream_id: None,
        }),
        target.sandbox_id@ == ""@,
    {
        StaleTurnTarget {
            sandbox_id: "".to_owned(), slot: AgentSlot("".to_owned()), runtime: RuntimeHandle("".to_owned()),
            runtime_boot: "".to_owned(), runtime_generation: 1, conversation_id: "".to_owned(),
            conversation_generation: 2, command_id: "".to_owned(), operation_sequence: 3,
            turn_sequence: 4, writer_epoch: epoch, stream_id: None,
        }
    }

    pub fn check_literal_target_and_seal_refusals() {
        let left = empty_target(5);
        let right = empty_target(6);
        let same = target_echo_agrees(&left, &left);
        let different = target_echo_agrees(&left, &right);
        let invalid = target_allowed(&left, true);
        let seal = StaleTurnSeal {
            version: 2, target: empty_target(5), prompt_id: "".to_owned(),
            stop_receipt_id: "stop-key".to_owned(), output: SealedOutput::Empty { stream_id: "".to_owned() },
        };
        let wrapped = seal_use_allowed(&seal, &left, SealMatching::Unwritten);
        let sealed = seal_use_allowed(&seal, &left, SealMatching::Sealed);
        proof! { reveal_strlit(""); }
        assert(same && !different && !invalid && !wrapped && !sealed);
    }


    pub fn check_stale_parser<'a, P: Fn(&'a String) -> bool>(target: &'a StaleTurnTarget, parse: P)
        requires stale_target_probe_ready(target, parse),
    {
        let accepted = target_allowed_with(target, parse);
        assert(target.writer_epoch == 0 ==> !accepted); // checks stale_target_with_parser with check_stale_parser in stale_turn_match::stale_target_keeps_exact_field_bounds
    }

    pub fn check_stale_matched_evidence<'a, P, H>(seal: &'a StaleTurnSeal, target: &'a StaleTurnTarget, parse: P, hash: H)
        where P: Fn(&'a String) -> bool + Copy, H: FnOnce(&'a String, u64, u64) -> PromptIdentity
        requires stale_match_probes_ready(seal, target, parse, hash),
    {
        let accepted = matches_target(seal, target, parse, hash);
        assert(seal.target.writer_epoch != target.writer_epoch ==> !accepted); // checks stale_target_match_observed with check_stale_matched_evidence in stale_turn_match::stale_seal_requires_prompt_receipt_and_exact_output_position
    }

    pub fn check_admitted_stop_wrapper<'a, P, H>(seal: &'a StaleTurnSeal, target: &'a StaleTurnTarget, key: &str, parse: P, hash: H)
        where P: Fn(&'a String) -> bool + Copy, H: FnOnce(&'a String, u64, u64) -> PromptIdentity
        requires stale_match_probes_ready(seal, target, parse, hash),
    {
        let accepted = admitted_stop_matches(seal, target, key, parse, hash);
        assert((seal.version != 1 || seal.stop_receipt_id@ != key@) ==> !accepted); // checks admitted_stop_matches_rule with check_admitted_stop_wrapper in stale_turn_match::stale_seal_matches_only_its_version_key_and_target
    }

    pub fn check_sealed_wrapper<'a, P, H>(seal: &'a StaleTurnSeal, target: &'a StaleTurnTarget, parse: P, hash: H)
        where P: Fn(&'a String) -> bool + Copy, H: FnOnce(&'a String, u64, u64) -> PromptIdentity
        requires stale_match_probes_ready(seal, target, parse, hash),
    {
        let accepted = sealed_matches(seal, target, parse, hash);
        assert(seal.version != 1 ==> !accepted); // checks sealed_matches_rule with check_sealed_wrapper in stale_turn_match::stale_seal_matches_only_its_version_key_and_target
    }

    pub fn check_unwritten_wrapper<'a, P, H>(seal: &'a StaleTurnSeal, target: &'a StaleTurnTarget, parse: P, hash: H)
        where P: Fn(&'a String) -> bool + Copy, H: FnOnce(&'a String, u64, u64) -> PromptIdentity
        requires stale_match_probes_ready(seal, target, parse, hash),
    {
        let accepted = unwritten_matches(seal, target, parse, hash);
        assert((seal.version != 2 || target.stream_id.is_none()) ==> !accepted); // checks unwritten_matches_rule with check_unwritten_wrapper in stale_turn_match::stale_seal_matches_only_its_version_key_and_target
    }

    }
}
