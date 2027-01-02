use crate::work_claim_authority::rules::{
    above, at_least, is_nullish, or_default, server_time_passes, server_time_rule, whole_number,
    ServerTimeTest, StoredValue,
};
verus! {

pub open spec fn row_shard_rule(stored: Option<i64>, expected: u16, current: bool) -> bool {
    current <==> (stored matches Some(value) && value as int == expected as int)
}

pub open spec fn stored_epoch_rule(stored: StoredEpoch, epoch: ObservedEpoch) -> bool {
    &&& (epoch is Malformed <==> stored is Malformed)
    &&& (epoch is Negative <==> (stored matches StoredEpoch::Integer(value) && value <= -1))
    &&& (stored is Absent ==> epoch == ObservedEpoch::Known(0))
    &&& (stored matches StoredEpoch::Integer(value) ==> value >= 0 ==>
        (epoch matches ObservedEpoch::Known(known) && known as int == value as int))
}

pub open spec fn runtime_is_started(runtime: ReceiverRuntime<'_>) -> bool {
    &&& runtime.runtime@.len() > 0
    &&& (runtime.generation matches Some(generation) && generation as int >= 1)
    &&& (runtime.boot matches Some(boot) && boot@.len() > 0)
}

pub open spec fn receiver_generation_rule(evidence: ReceiverEvidence<'_>, generation: Option<u64>) -> bool {
    &&& (generation is Some <==> {
        &&& evidence.status is Active
        &&& evidence.shard_is_owned
        &&& evidence.current_protocol == evidence.protocol
        &&& evidence.member@.len() > 0
        &&& (evidence.runtime matches Some(runtime) && runtime_is_started(runtime))
    })
    &&& (generation is Some ==> (evidence.runtime matches Some(runtime) && runtime.generation == generation))
}

pub open spec fn receiver_fence_rule(operation: Option<u64>, unnumbered: u64, fence: u64) -> bool {
    &&& (operation is Some ==> operation == Some(fence))
    &&& (operation is None ==> fence == unnumbered)
}

pub open spec fn due_delivery_rule(purpose: ActiveReceiverPurpose, bound: bool) -> bool {
    bound <==> purpose is CredentialDelivery
}

pub open spec fn grant_is_fresh_rule(expires_at_ms: i64, server_now_ms: i64, term_ms: i64, fresh: bool) -> bool {
    term_ms >= 0 ==> (fresh <==> expires_at_ms as int >= server_now_ms as int + term_ms as int / 2 + 1)
}

pub open spec fn next_epoch_rule(observed: u64, next: Option<u64>) -> bool {
    &&& (next is None <==> observed == u64::MAX)
    &&& (next matches Some(epoch) ==> epoch as int == observed as int + 1)
}

/// The stored receiver. `expires_at` is its end when that is an integer.
pub struct StoredReceiver {
    pub bson_type: Seq<char>,
    pub member_is_text: bool,
    pub epoch_is_integer: bool,
    pub expires_at: Option<int>,
    pub same_runtime: bool,
}

pub open spec fn receiver_has(form: ReceiverForm, receiver: StoredReceiver) -> bool {
    match form {
        ReceiverForm::Object => receiver.bson_type == "object"@,
        ReceiverForm::MemberText => receiver.member_is_text,
        ReceiverForm::EpochInteger => receiver.epoch_is_integer,
        ReceiverForm::ExpiryInteger => receiver.expires_at is Some,
    }
}

pub open spec fn receiver_replaced(plan: TakeoverPlan, receiver: StoredReceiver, now: int) -> bool {
    receiver.bson_type == plan.absent_types@[0]@ || receiver.bson_type == plan.absent_types@[1]@ || (
        receiver_has(plan.forms@[0], receiver) && receiver_has(plan.forms@[1], receiver)
        && receiver_has(plan.forms@[2], receiver) && receiver_has(plan.forms@[3], receiver)
        && (!receiver.same_runtime || server_time_passes(
            ServerTimeTest { refuse_unreadable: false, operator: plan.ended_operator },
            Some(receiver.expires_at->Some_0), now,
        ))
    )
}

pub open spec fn takeover_rule(plan: TakeoverPlan) -> bool {
    forall |receiver: StoredReceiver, now: int| #[trigger] receiver_replaced(plan, receiver, now) <==> (
        receiver.bson_type == "missing"@ || receiver.bson_type == "null"@ || (
            receiver.bson_type == "object"@ && receiver.member_is_text && receiver.epoch_is_integer
            && (receiver.expires_at matches Some(end) && (end < now + 1 || !receiver.same_runtime))
        )
    )
}

/// The stored credential. MongoDB refuses the whole query when the debts or the grants are no list.
pub struct StoredDelivery {
    pub pending: bool,
    pub source: StoredValue,
    pub debts: nat,
    /// A time that `$convert` can read.
    pub issued_at: Option<int>,
    pub expires_at: Option<int>,
    pub generation_floor: StoredValue,
    /// The floor of the last grant.
    pub grant_floor: StoredValue,
    pub generation: StoredValue,
    pub maintenance_until: StoredValue,
}

pub open spec fn or_else(value: Option<int>, other: int) -> int {
    match value {
        Some(value) => value,
        None => other,
    }
}

/// A time that cannot be read counts as now.
pub open spec fn reason_holds(reason: DeliveryReason, row: StoredDelivery, now: int) -> bool {
    match reason {
        DeliveryReason::RevokeDebt => row.debts > 0,
        DeliveryReason::IssuedBefore { age_ms } => or_else(row.issued_at, now) <= now - age_ms,
        DeliveryReason::ExpiresWithin { margin_ms } => or_else(row.expires_at, now) <= now + margin_ms,
        DeliveryReason::GenerationFloor =>
            at_least(
                or_default(row.generation_floor, or_default(row.grant_floor, StoredValue::Integer(0))),
                or_default(row.generation, StoredValue::Integer(1)),
            ),
    }
}

pub open spec fn delivery_due(plan: DeliveryPlan, row: StoredDelivery, now: int) -> bool {
    let source = or_default(row.source, StoredValue::Text(plan.default_source@));
    !above(or_default(row.maintenance_until, StoredValue::Integer(0)), now) && (row.pending || (
        (source == StoredValue::Text(plan.managed_sources@[0]@) || source == StoredValue::Text(plan.managed_sources@[1]@))
        && (reason_holds(plan.reasons@[0], row, now) || reason_holds(plan.reasons@[1], row, now)
            || reason_holds(plan.reasons@[2], row, now) || reason_holds(plan.reasons@[3], row, now))
    ))
}

pub open spec fn credential_is_managed(row: StoredDelivery) -> bool {
    is_nullish(row.source) || row.source == StoredValue::Text("managed"@)
        || row.source == StoredValue::Text("managed_connection"@)
}

/// The stored hold beside the credential it belongs to.
pub struct StoredRenewal {
    pub retry_at: StoredValue,
    pub held_generation: StoredValue,
    pub generation: StoredValue,
    pub held_floor: StoredValue,
    pub generation_floor: StoredValue,
    /// The floor of the last grant.
    pub grant_floor: StoredValue,
}

/// `$eq` compares whole numbers by value and everything else with its type.
pub open spec fn same_stored(left: StoredValue, right: StoredValue) -> bool {
    match (whole_number(left), whole_number(right)) {
        (Some(left), Some(right)) => left == right,
        (None, None) => left == right,
        _ => false,
    }
}

pub open spec fn renewal_reason_holds(reason: RenewalReason, row: StoredRenewal, now: int) -> bool {
    match reason {
        RenewalReason::RetryReached => !above(or_default(row.retry_at, StoredValue::Integer(0)), now),
        RenewalReason::GenerationChanged => !same_stored(row.held_generation, row.generation),
        RenewalReason::FloorChanged => !same_stored(
            row.held_floor,
            or_default(row.generation_floor, or_default(row.grant_floor, StoredValue::Integer(0))),
        ),
    }
}

pub open spec fn renewal_is_due(reasons: [RenewalReason; 3], row: StoredRenewal, now: int) -> bool {
    renewal_reason_holds(reasons@[0], row, now) || renewal_reason_holds(reasons@[1], row, now)
        || renewal_reason_holds(reasons@[2], row, now)
}

pub open spec fn renewal_rule(reasons: [RenewalReason; 3]) -> bool {
    forall |row: StoredRenewal, now: int| #[trigger] renewal_is_due(reasons, row, now) <==> {
        let floor = if is_nullish(row.generation_floor) { row.grant_floor } else { row.generation_floor };
        ||| (if is_nullish(row.retry_at) { now >= 0 } else { !above(row.retry_at, now) })
        ||| !same_stored(row.held_generation, row.generation)
        ||| !same_stored(row.held_floor, or_default(floor, StoredValue::Integer(0)))
    }
}

pub open spec fn delivery_rule(rotation_age_ms: i64, expiry_margin_ms: i64, plan: DeliveryPlan) -> bool {
    forall |row: StoredDelivery, now: int| #[trigger] delivery_due(plan, row, now) <==> {
        let floor = if is_nullish(row.generation_floor) { row.grant_floor } else { row.generation_floor };
        &&& (if is_nullish(row.maintenance_until) { now >= 0 } else { !above(row.maintenance_until, now) })
        &&& (row.pending || (credential_is_managed(row) && (
            row.debts != 0
            || now - or_else(row.issued_at, now) >= rotation_age_ms
            || or_else(row.expires_at, now) - now <= expiry_margin_ms
            || at_least(or_default(floor, StoredValue::Integer(0)), or_default(row.generation, StoredValue::Integer(1)))
        )))
    }
}

pub open spec fn terminated_owner_roster_result<T,E>(observed: Result<Vec<T>, E>, result: Result<Option<Vec<T>>, E>) -> bool {
    match observed {
        Ok(owners) => {
            if owners@.len() == 0 {
                result == Ok(None)
            } else {
                result matches Ok(Some(selected)) && selected@ == owners@
            }
        },
        Err(error) => result == Err(error),
    }
}
}
