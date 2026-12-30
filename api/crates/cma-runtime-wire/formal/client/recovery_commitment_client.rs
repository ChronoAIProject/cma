mod recovery_commitment_client {
    use cma_runtime_wire::{
        agent_capacity_recovery::{
            confirm, confirm_with_prompt, original_open_agrees, output_agrees, prompt_coordinates,
            recovery_coordinates, recovery_hash_ready, recovery_native_state, recovery_output_valid,
            recovery_request_is_valid, request_echo_agrees,
            state_agrees, CapacityRecoveryConfirmation, CapacityRecoveryError, CapacityRecoveryRequest,
            CapacityRecoveryResult, ConfirmedAgentState, RetainedOutputBoundary,
        },
        prompt_identity::{prompt_identity_text, PromptIdentity},
    };
    use vstd::prelude::*;
    use vstd::utf8::encode_utf8;

    verus! {

    spec fn identifier(text: Seq<char>, width: nat) -> bool {
        let edge_space = text.len() > 0 && (text.first().is_whitespace() || text.last().is_whitespace());
        let bad = exists |i: int| 0 <= i < text.len() && {
            let c = #[trigger] text[i] as u32;
            c <= 31 || 127 <= c <= 159
        };
        !edge_space && !bad && 0 < encode_utf8(text).len() <= width
    }

    spec fn digest(text: Seq<char>, width: nat) -> bool {
        let b = encode_utf8(text);
        let bad = exists |i: int| 0 <= i < b.len() && !(48 <= #[trigger] b[i] <= 57 || 97 <= b[i] <= 102);
        b.len() == width && !bad
    }

    spec fn home(text: Seq<char>) -> bool {
        let b = encode_utf8(text);
        let bad = exists |i: int| 0 <= i < b.len() && {
            let byte = #[trigger] b[i];
            !(48 <= byte <= 57 || 65 <= byte <= 90 || 97 <= byte <= 122 || byte == 45 || byte == 95)
        };
        b.len() == 43 && !bad
    }

    spec fn request_refused(r: &CapacityRecoveryRequest) -> bool {
        let t = &r.target;
        let bad_turn = match t.active_turn { Some(turn) => turn == 0 || turn == u64::MAX, None => false };
        r.writer_fence == 0 || r.writer_fence == u64::MAX || bad_turn
        || t.provision_generation == 0 || t.conversation_generation == 0
        || !identifier(r.operation_key@, 256) || !identifier(t.sandbox_id@, 256)
        || !identifier(t.agent_id@, 256) || !identifier(t.runtime.0@, 512)
        || !identifier(t.conversation_id@, 512) || !home(t.home_identity@)
        || !digest(r.challenge@, 32) || !digest(t.boot_id@, 32) || !digest(t.original_open_sha256@, 64)
        || encode_utf8(t.original_open_operation@) != b"agent:"@ + encode_utf8(t.agent_id@) + b":open:v1"@
    }

    spec fn records_differ(left: &CapacityRecoveryRequest, right: &CapacityRecoveryRequest) -> bool {
        let l = &left.target;
        let r = &right.target;
        left.operation_key@ != right.operation_key@ || left.challenge@ != right.challenge@
            || left.writer_fence != right.writer_fence || l.sandbox_id@ != r.sandbox_id@
            || l.agent_id@ != r.agent_id@ || l.runtime.0@ != r.runtime.0@ || l.boot_id@ != r.boot_id@
            || l.provision_generation != r.provision_generation || l.home_identity@ != r.home_identity@
            || l.conversation_id@ != r.conversation_id@ || l.conversation_generation != r.conversation_generation
            || l.original_open_operation@ != r.original_open_operation@ || l.original_open_sha256@ != r.original_open_sha256@
            || l.active_turn != r.active_turn
    }

    spec fn state_refused(state: &ConfirmedAgentState, prompt: Option<&PromptIdentity>) -> bool {
        match (state, prompt) {
            (ConfirmedAgentState::Idle, None) => false,
            (ConfirmedAgentState::Working { prompt_id }, Some(expected)) =>
                prompt_id@ != prompt_identity_text(expected),
            (ConfirmedAgentState::WaitingApproval { prompt_id, approval_id }, Some(expected)) =>
                !identifier(approval_id@, 512) || prompt_id@ != prompt_identity_text(expected),
            _ => true,
        }
    }

    spec fn output_refused(o: &RetainedOutputBoundary) -> bool {
        !identifier(o.stream_id@, 256)
            || o.observed_through == u64::MAX || o.observed_through < o.acknowledged_through
            || o.first_retained as int != o.acknowledged_through as int + 1
    }

    pub fn check_recovery_request(r: &CapacityRecoveryRequest) {
        let verdict = r.validate();
        assert(verdict == if request_refused(r) { Err(CapacityRecoveryError::IdentityConflict) } else { Ok(()) }); // checks recovery_request_admission with check_recovery_request in recovery_proof::recovery_validates_the_original_open_and_all_request_fields
    }

    pub fn check_original_open(operation: &[u8], agent: &[u8]) {
        let accepted = original_open_agrees(operation, agent);
        let ghost valid_names = b"agent:"@ + agent@ + b":open:v1"@;
        assert(accepted == (operation@ == valid_names)); // checks original_open_matches with check_original_open in recovery_proof::recovery_validates_the_original_open_and_all_request_fields
    }

    pub fn check_recovery_prompt(r: &CapacityRecoveryRequest) {
        let coordinates = prompt_coordinates(r);
        let ghost observed = match coordinates {
            Some((conversation, generation, turn)) => r.target.active_turn == Some(turn)
                && conversation@ == r.target.conversation_id@ && generation == r.target.conversation_generation,
            None => r.target.active_turn.is_none(),
        };
        assert(observed); // checks recovery_prompt_coordinates with check_recovery_prompt in recovery_proof::recovery_confirmation_keeps_identity_state_output_refusal_order
    }

    pub fn check_recovery_echo(left: &CapacityRecoveryRequest, right: &CapacityRecoveryRequest) {
        let echo = request_echo_agrees(left, right);
        assert(echo == !records_differ(left, right)); // checks recovery_echo_matches with check_recovery_echo in recovery_proof::recovery_confirmation_keeps_identity_state_output_refusal_order
    }

    pub fn check_recovery_state(state: &ConfirmedAgentState, prompt: Option<&PromptIdentity>) {
        let accepted = state_agrees(state, prompt);
        assert(accepted == !state_refused(state, prompt)); // checks recovery_state_confirms with check_recovery_state in recovery_proof::recovery_confirmation_keeps_identity_state_output_refusal_order
        let idle = state_agrees(&ConfirmedAgentState::Idle, None);
        let working = ConfirmedAgentState::Working { prompt_id: "prompt".to_owned() };
        let unrequested = state_agrees(&working, None);
        assert(idle && !unrequested);
    }

    pub fn check_recovery_output(output: &RetainedOutputBoundary) {
        let accepted = output_agrees(output);
        assert(accepted == !output_refused(output)); // checks recovery_output_confirms with check_recovery_output in recovery_proof::recovery_confirmation_keeps_identity_state_output_refusal_order
        assert(output.acknowledged_through == u64::MAX ==> !accepted);
    }

    pub fn check_recovery_confirmation(
        c: &CapacityRecoveryConfirmation, r: &CapacityRecoveryRequest, prompt: Option<&PromptIdentity>,
    ) {
        let verdict = confirm(c, r, prompt);
        proof! {
            assert(request_refused(r) == !recovery_request_is_valid(r));
            assert(records_differ(r, &c.request) == (recovery_coordinates(r) != recovery_coordinates(&c.request)));
            assert(state_refused(&c.native_state, prompt) == !recovery_native_state(&c.native_state, prompt));
            assert(output_refused(&c.output) == !recovery_output_valid(&c.output));
        }
        let ghost bad_identity = request_refused(r) || records_differ(r, &c.request);
        let ghost bad_state = prompt.is_some() != r.target.active_turn.is_some() || state_refused(&c.native_state, prompt);
        let ghost expected: CapacityRecoveryResult<()> = if bad_identity {
            Err(CapacityRecoveryError::IdentityConflict)
        } else if bad_state {
            Err(CapacityRecoveryError::StateUnconfirmed)
        } else if output_refused(&c.output) {
            Err(CapacityRecoveryError::OutputUnconfirmed)
        } else {
            Ok(())
        };
        assert(verdict == expected); // checks recovery_confirmation_result with check_recovery_confirmation in recovery_proof::recovery_confirmation_keeps_identity_state_output_refusal_order
    }


    pub fn check_recovery_hash_wrapper<'a, F>(
        c: &CapacityRecoveryConfirmation, r: &'a CapacityRecoveryRequest, hash: F,
    ) where F: FnOnce(&'a String, u64, u64) -> PromptIdentity
        requires recovery_hash_ready(r, hash),
    {
        let decision = confirm_with_prompt(c, r, hash);
        assert(request_refused(r) || records_differ(&c.request, r) ==> decision == Err(CapacityRecoveryError::IdentityConflict)); // checks recovery_confirmation_with_hash with check_recovery_hash_wrapper in recovery_proof::recovery_confirmation_keeps_identity_state_output_refusal_order
    }

    }
}
