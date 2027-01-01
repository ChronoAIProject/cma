use crate::agent_log_storage::{
    publication_admission::rules::exact_publication_request, rollout_slots::rules::slot_fingerprint_rule,
};

verus! {

pub open spec fn witness_shape_rule(witness: &StoredWitness, key: &str, result: bool) -> bool {
    result <==> {
        &&& witness.version == 1
        &&& witness.request.key@ == key@
        &&& witness_digest_rule(&witness.lineage, true)
        &&& witness_digest_rule(&witness.source, true)
        &&& witness_digest_rule(&witness.effect, true)
        &&& witness.expires is Some
        &&& exact_publication_request(&witness.request, witness.appended is Some, true)
    }
}

pub open spec fn witness_digest_rule(digest: &Fingerprint, result: bool) -> bool {
    result <==> digest.kind is Generic && digest.bytes@.len() == 32
}

pub open spec fn witness_time_rule(expires: Option<u64>, now: Option<u64>, result: LeaseTime) -> bool {
    match result {
        LeaseTime::Open => expires is Some && now is Some && now->0 < expires->0,
        LeaseTime::Ended => expires is Some && now is Some && expires->0 <= now->0,
        LeaseTime::Unknown => expires is None || now is None,
    }
}

pub open spec fn witness_expiry_rule(lease_until_ms: i64, deadline_at_ms: i64, result: Option<u64>) -> bool {
    match result {
        Some(ends) => ends <= lease_until_ms && ends <= deadline_at_ms
            && (ends == lease_until_ms || ends == deadline_at_ms),
        None => lease_until_ms < 0 || deadline_at_ms < 0,
    }
}

pub open spec fn witness_operation_rule(stored: &Request, given: &Request, result: bool) -> bool {
    result <==> {
        &&& stored.key@ == given.key@
        &&& slot_fingerprint_rule(&stored.digest, &given.digest, true)
        &&& stored.appended_at@ == given.appended_at@
    }
}

pub open spec fn witness_position_rule(witness: &Position, current: &Position, result: bool) -> bool {
    result <==> {
        &&& witness.incarnation@ == current.incarnation@
        &&& witness.revision == current.revision
        &&& witness.last_seq == current.last_seq
    }
}

pub open spec fn witness_lease(held: (u64, &str), lease: Option<LeaseFacts>) -> bool {
    &&& lease matches Some(found)
    &&& found.fence == held.0
    &&& found.expires_at matches Some(expires_at) && expires_at@ == held.1@
}

#[verifier::prophetic]
pub open spec fn witness_source_rule<'a, F: Fn(&'a str, &'a str) -> bool>(
    state: State, witness: &Position<'a>, held: (u64, &'a str), current: &Position<'a>,
    lease: Option<LeaseFacts<'a>>, holder: &str, now: &'a str, later: F, result: bool,
) -> bool {
    let unchanged = {
        &&& state is Admitted
        &&& witness_position_rule(witness, current, true)
        &&& witness_lease(held, lease)
        &&& lease->0.owner@ == holder@
    };
    if unchanged { later.ensures((held.1, now), result) } else { !result }
}

pub open spec fn witness_match_rule(
    witness: &Position, current: &Position, digests: (&Fingerprint, Option<&Fingerprint>),
    held: (u64, &str), lease: Option<LeaseFacts>, result: SourceMatch,
) -> bool {
    if !witness_position_rule(witness, current, true) {
        result is Differs
    } else {
        match digests.1 {
            None => result is Unreadable,
            Some(digest) => if slot_fingerprint_rule(digests.0, digest, true) && witness_lease(held, lease) {
                result is Matches
            } else {
                result is Differs
            },
        }
    }
}

pub open spec fn witness_effect(effects: (&Fingerprint, Option<&Fingerprint>)) -> bool {
    effects.1 matches Some(effect) && slot_fingerprint_rule(effects.0, effect, true)
}

pub open spec fn witness_replacement_rule(
    state: State, witness: &Position, current: &Position, effects: (&Fingerprint, Option<&Fingerprint>),
    fence: u64, lease_fence: Option<u64>, result: bool,
) -> bool {
    result <==> {
        &&& state is Retired
        &&& witness.revision < current.revision
        &&& witness.last_seq == current.last_seq
        &&& witness.incarnation@ == current.incarnation@
        &&& witness_effect(effects)
        &&& lease_fence matches Some(held) && fence < held
    }
}

pub open spec fn witness_fence_rule(
    state: State, adoption: bool, witness: &Position, current: &Position,
    effects: (&Fingerprint, Option<&Fingerprint>), result: ReplacementFence,
) -> bool {
    let retained = adoption && witness.incarnation@ == current.incarnation@ && witness.last_seq == current.last_seq;
    match state {
        State::Admitted => result is Refuse,
        State::Published => result is Allow,
        State::Retired => if !retained {
            result is Refuse
        } else if effects.1 is None {
            result is Unreadable
        } else if witness_effect(effects) {
            result is CheckLineage
        } else {
            result is Refuse
        },
    }
}

pub open spec fn witness_logs_rule(expected: u64, count: usize, last: u64, result: Option<Vec<u64>>) -> bool {
    match result {
        Some(positions) => {
            &&& expected + count == last
            &&& positions@.len() == count
            &&& forall |i: int| 0 <= i < count ==> #[trigger] positions@[i] == expected + i + 1
        },
        None => expected + count != last,
    }
}

pub open spec fn startup_step_rule(step: &StepFacts, result: bool) -> bool {
    result <==> {
        &&& step.status is Starting
        &&& step.original_open is Some
        &&& step.operation matches Some(operation) && operation.0 is StartAgent && operation.1 is Executing
    }
}

pub open spec fn pending_step_rule(step: &StepFacts, result: bool) -> bool {
    result <==> {
        &&& step.stopping is None
        &&& step.deleted_at is None
        &&& startup_step_rule(step, true) || {
            &&& step.status is Restarting
            &&& step.conversation is Some
            &&& step.operation matches Some(operation) && operation.0 is RestartAgent && operation.1 is Executing
        }
    }
}

pub open spec fn witness_claim_rule(state: Option<State>, adoption: bool, result: bool) -> bool {
    result <==> (state matches Some(stored) && (stored is Admitted || (stored is Retired && !adoption)))
}

pub open spec fn adoption_server_lease_rule(fence: u64, purpose: LeaseUse, plan: Option<ServerLease>) -> bool {
    match plan {
        None => fence > i64::MAX,
        Some(plan) => plan.fence as int == fence as int && plan.purpose == purpose,
    }
}

pub open spec fn adoption_effect_fields_rule<L>(fields: &EffectFields<L>) -> bool {
    fields.lease is None && fields.fence == 0 && fields.revision == 0 && fields.updated_at@.len() == 0
}

pub open spec fn adoption_published_state_rule(state: State, next: Option<State>) -> bool {
    if state is Admitted { next == Some(State::Published) } else { next is None }
}

}
