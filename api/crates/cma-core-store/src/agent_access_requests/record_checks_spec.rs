verus! {

pub open spec fn request_envelope_identity(
    envelope_id: Option<&str>, record_id: &str, matches: bool,
) -> bool {
    &&& (envelope_id.is_none() ==> !matches)
    &&& (envelope_id.is_some() ==> (matches <==> envelope_id.unwrap()@ == record_id@))
}

pub open spec fn connection_binding_identity(
    request_sandbox: &str,
    expected_revision: Option<u64>,
    connection_present: bool,
    binding: Option<(&str, u64)>,
    matches: bool,
) -> bool {
    &&& (binding.is_none() ==> matches)
    &&& (binding.is_some() ==> {
        let (sandbox, revision) = binding.unwrap();
        &&& (matches ==> connection_present)
        &&& (matches ==> sandbox@ == request_sandbox@)
        &&& (matches ==> expected_revision == Some(revision))
        &&& (connection_present && sandbox@ == request_sandbox@ && expected_revision == Some(revision)
            ==> matches)
    })
}


pub open spec fn runtime_custody_matches(
    phase: super::AgentAccessPhase,
    fence: Option<u64>,
    pause: bool,
    revive: bool,
    grant: bool,
    hot: Option<HotRuntimeEvidence>,
    valid: bool,
) -> bool {
    valid <==> {
        &&& (phase is Updating ==> hot.is_some())
        &&& (hot.is_none() && fence.is_some() ==> fence.unwrap() > 0 && revive)
        &&& (hot.is_some() ==> {
            let retained = hot.unwrap();
            &&& (phase is Updating || phase is Notifying || phase is Succeeded || phase is Failed)
            &&& (pause, revive, grant) == (false, false, true)
            &&& retained.next_authority != 0
            &&& retained.provision_generation.is_some()
            &&& retained.delivered_runtime_matches_or_absent
        })
    }
}


pub open spec fn stored_identity_matches(
    id: &str, request_id: &str, retry_of: Option<&str>, valid: bool,
) -> bool {
    &&& (valid ==> id@ == request_id@)
    &&& (id@ == request_id@ ==> match retry_of {
        Some(previous) => valid <==> previous@ != id@,
        None => valid,
    })
}

pub open spec fn header_evidence_matches(
    core: HeaderIdentity, conversation: Seq<u8>, timestamps: (&str, &str), valid: bool,
) -> bool {
    let current = (core.body_digest@, core.agent@, core.sandbox@);
    let retained = (core.expected_digest@, core.creation_agent@, core.creation_sandbox@);
    valid <==> {
        &&& current == retained
        &&& 1 <= conversation.len() <= 512
        &&& super::owner_authority::control_free_text(conversation, true)
        &&& 0 < timestamps.0@.len()
        &&& 0 < timestamps.1@.len()
    }
}

pub open spec fn delivered_runtime_matches(
    generation: Option<u64>, runtime_present: bool, valid: bool,
) -> bool {
    &&& (generation.is_none() ==> valid)
    &&& (generation.is_some() ==> (valid <==> runtime_present && generation != Some(0)))
}

pub open spec fn delivered_notification_phase(
    phase: super::AgentAccessPhase, hot: bool, valid: bool,
) -> bool {
    &&& (valid ==> hot)
    &&& (hot ==> (valid <==> phase is Notifying || phase is Succeeded || phase is Failed))
}

pub open spec fn retained_progress_matches(observed: ProgressMatches, accepted: bool) -> bool {
    let identity = (observed.renewed_from, observed.sandbox_operation_fence,
        observed.delivered_conversation_generation);
    let receipts = seq![
        observed.notification_intent, observed.hot_update, observed.pause_operation_id,
        observed.grant_generation_floor, observed.revive_operation_id, observed.delivered_credential,
        observed.delivered_runtime, observed.notification_command_id,
    ];
    accepted <==> identity == (true, true, true)
        && forall |i: int| 0 <= i < receipts.len() ==> receipts[i] != Some(false)
}

pub open spec fn approved_value_matches<T, E>(
    value: Option<T>, conflict: E, result: Result<T,E>,
) -> bool {
    &&& (value.is_none() ==> result == Err(conflict))
    &&& (value.is_some() ==> result == Ok(value.unwrap()))
}

pub open spec fn additive_scope_matches<T>(replacement: Option<T>, additive: bool) -> bool {
    additive <==> replacement == None
}

pub open spec fn notification_retry_matches(attempt: Option<u32>, suffix: Option<u32>) -> bool {
    &&& (suffix.is_some() <==> attempt.is_some() && attempt != Some(0u32))
    &&& (suffix.is_some() ==> suffix == attempt)
}

pub open spec fn notification_dispatch_matches(turn: Option<u64>, steer: bool) -> bool {
    &&& (turn.is_none() ==> !steer)
    &&& (turn.is_some() ==> steer)
}

pub open spec fn record_revision_matches(revision: u64, valid: bool) -> bool {
    valid <==> revision > 0
}

}
