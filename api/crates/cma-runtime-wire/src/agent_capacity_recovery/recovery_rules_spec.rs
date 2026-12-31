use crate::{
    bounded_text::bounded_text_rule, prompt_identity::prompt_identity_text,
    runtime_ledger_maintenance::ledger_hex_rule, runtime_status::home_identity_rule,
};

verus! {

pub open spec fn original_open_matches(operation: Seq<u8>, agent: Seq<u8>, accepted: bool) -> bool {
    accepted == (operation == b"agent:"@ + agent + b":open:v1"@)
}

pub open spec fn recovery_coordinates(request: &CapacityRecoveryRequest) -> (Seq<char>, u64, Seq<char>, Seq<char>, Seq<char>, Seq<char>, Seq<char>, u64, Seq<char>, Seq<char>, u64, Seq<char>, Seq<char>, Option<u64>) {
    let t = &request.target;
    (request.operation_key@, request.writer_fence, request.challenge@, t.sandbox_id@, t.agent_id@,
     t.runtime.0@, t.boot_id@, t.provision_generation, t.home_identity@, t.conversation_id@,
     t.conversation_generation, t.original_open_operation@, t.original_open_sha256@, t.active_turn)
}

pub open spec fn recovery_request_is_valid(r: &CapacityRecoveryRequest) -> bool {
    let t = &r.target;
    &&& 0 < r.writer_fence < u64::MAX
    &&& t.provision_generation > 0
    &&& t.conversation_generation > 0
    &&& match t.active_turn { Some(turn) => 0 < turn < u64::MAX, None => true }
    &&& bounded_text_rule(r.operation_key@, 256, true)
    &&& bounded_text_rule(t.sandbox_id@, 256, true)
    &&& bounded_text_rule(t.agent_id@, 256, true)
    &&& bounded_text_rule(t.runtime.0@, 512, true)
    &&& bounded_text_rule(t.conversation_id@, 512, true)
    &&& ledger_hex_rule(vstd::utf8::encode_utf8(r.challenge@), 32)
    &&& ledger_hex_rule(vstd::utf8::encode_utf8(t.boot_id@), 32)
    &&& ledger_hex_rule(vstd::utf8::encode_utf8(t.original_open_sha256@), 64)
    &&& home_identity_rule(vstd::utf8::encode_utf8(t.home_identity@))
    &&& vstd::utf8::encode_utf8(t.original_open_operation@)
        == b"agent:"@ + vstd::utf8::encode_utf8(t.agent_id@) + b":open:v1"@
}

pub open spec fn recovery_request_admission(r: &CapacityRecoveryRequest, result: CapacityRecoveryResult<()>) -> bool {
    result == if recovery_request_is_valid(r) { Ok(()) } else { Err(CapacityRecoveryError::IdentityConflict) }
}

pub open spec fn recovery_echo_matches(r: &CapacityRecoveryRequest, echo: &CapacityRecoveryRequest, accepted: bool) -> bool {
    accepted == (recovery_coordinates(r) == recovery_coordinates(echo))
}

pub open spec fn recovery_prompt_coordinates(r: &CapacityRecoveryRequest, result: Option<(&String, u64, u64)>) -> bool {
    match (r.target.active_turn, result) {
        (Some(turn), Some((text, generation, sequence))) =>
            (text, generation, sequence) == (&r.target.conversation_id, r.target.conversation_generation, turn),
        (None, None) => true,
        _ => false,
    }
}

pub open spec fn recovery_native_state(state: &ConfirmedAgentState, prompt: Option<&PromptIdentity>) -> bool {
    let observer = match state {
        ConfirmedAgentState::Idle => None,
        ConfirmedAgentState::Working { prompt_id } => Some(prompt_id@),
        ConfirmedAgentState::WaitingApproval { prompt_id, .. } => Some(prompt_id@),
    };
    let planned = match prompt { Some(identity) => Some(prompt_identity_text(identity)), None => None };
    &&& observer == planned
    &&& match state {
        ConfirmedAgentState::WaitingApproval { approval_id, .. } => bounded_text_rule(approval_id@, 512, true),
        _ => true,
    }
}

pub open spec fn recovery_state_confirms(state: &ConfirmedAgentState, prompt: Option<&PromptIdentity>, accepted: bool) -> bool {
    accepted == recovery_native_state(state, prompt)
}

pub open spec fn recovery_output_valid(output: &RetainedOutputBoundary) -> bool {
    &&& bounded_text_rule(output.stream_id@, 256, true)
    &&& output.first_retained as int == output.acknowledged_through as int + 1
    &&& output.acknowledged_through <= output.observed_through < u64::MAX
}

pub open spec fn recovery_output_confirms(output: &RetainedOutputBoundary, accepted: bool) -> bool {
    accepted == recovery_output_valid(output)
}

pub open spec fn recovery_confirmation_result(
    c: &CapacityRecoveryConfirmation, r: &CapacityRecoveryRequest, prompt: Option<&PromptIdentity>,
    result: CapacityRecoveryResult<()>,
) -> bool {
    let identity = recovery_request_is_valid(r) && recovery_coordinates(&c.request) == recovery_coordinates(r);
    let state = prompt.is_some() == r.target.active_turn.is_some() && recovery_native_state(&c.native_state, prompt);
    let output = recovery_output_valid(&c.output);
    result == if !identity {
        Err(CapacityRecoveryError::IdentityConflict)
    } else if !state {
        Err(CapacityRecoveryError::StateUnconfirmed)
    } else if !output {
        Err(CapacityRecoveryError::OutputUnconfirmed)
    } else {
        Ok(())
    }
}


#[verifier::prophetic]
pub open spec fn recovery_hash_ready<'a, F: FnOnce(&'a String, u64, u64) -> PromptIdentity>(
    request: &'a CapacityRecoveryRequest, hash: F,
) -> bool {
    match request.target.active_turn {
        Some(turn) => hash.requires((&request.target.conversation_id, request.target.conversation_generation, turn)),
        None => true,
    }
}

#[verifier::prophetic]
pub open spec fn recovery_confirmation_with_hash<'a, F: FnOnce(&'a String, u64, u64) -> PromptIdentity>(
    c: &CapacityRecoveryConfirmation, r: &'a CapacityRecoveryRequest, hash: F, result: CapacityRecoveryResult<()>,
) -> bool {
    if !recovery_request_is_valid(r) || recovery_coordinates(&c.request) != recovery_coordinates(r) {
        result == Err(CapacityRecoveryError::IdentityConflict)
    } else {
        match r.target.active_turn {
            None => recovery_confirmation_result(c, r, None, result),
            Some(turn) => exists |prompt: PromptIdentity|
                #[trigger] hash.ensures((&r.target.conversation_id, r.target.conversation_generation, turn), prompt)
                && recovery_confirmation_result(c, r, Some(&prompt), result),
        }
    }
}

}
