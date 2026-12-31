verus! {

pub open spec fn numbered_claim_fence_rule(fields: ClaimFenceFields) -> bool {
    &&& fields.current@ == "$op_lease.op_fence"@
    &&& fields.claimed_current@ == "$workspace_operation_claim.op_fence"@
    &&& fields.admitted@ == "$op_lease.admitted_fence"@
    &&& fields.claimed_admitted@ == "$workspace_operation_claim.admitted_fence"@
    &&& fields.origin@ == "$workspace_operation_claim.originating_fence"@
}

pub open spec fn numbered_claim_labels_rule(labels: WorkspaceClaimLabels) -> bool {
    &&& labels.creating.0@ == "preparing"@
    &&& labels.creating.1@ == "create_workspace"@
    &&& labels.removing.0@ == "removing"@
    &&& labels.removing.1@ == "remove_workspace"@
    &&& labels.phases@[0]@ == "executing"@
    &&& labels.phases@[1]@ == "fencing_rollback"@
}

pub open spec fn numbered_live_claim_rule(fields: LiveClaimFields) -> bool {
    &&& fields.fences.0@ == "$workspace_operation_claim.work_fence"@
    &&& fields.fences.1@ == "$record.work.lease.fence"@
    &&& fields.holders.0@ == "$op_lease.owner_member"@
    &&& fields.holders.1@ == "$record.work.lease.holder"@
    &&& fields.expiry@ == "$op_lease.lease_until_ms"@
    &&& fields.clock@ == "$$NOW"@
}

/// One stored field. `Other` is every other BSON type, a null in a date field and a double included.
pub enum StoredField {
    Missing,
    Null,
    Integer(int),
    Text(Seq<char>),
    Object,
    Other,
}

/// The stored row: one value for each field.
pub type StoredClaim = spec_fn(ClaimField) -> StoredField;

/// MongoDB sorts missing and null below every number, and texts and objects above.
pub open spec fn above(value: StoredField, bound: int) -> bool {
    match value {
        StoredField::Missing | StoredField::Null => false,
        StoredField::Integer(number) => number > bound,
        StoredField::Text(_) | StoredField::Object => true,
        StoredField::Other => arbitrary(),
    }
}

pub open spec fn within_fence(row: StoredClaim, field: ClaimField) -> bool {
    row(field) matches StoredField::Integer(number) && number > 0
        && (row(ClaimField::Fence) matches StoredField::Integer(fence) && number <= fence)
}

pub open spec fn claim_test_passes(test: ClaimTest, row: StoredClaim) -> bool {
    match test {
        ClaimTest::Object(field) => row(field) is Object,
        ClaimTest::Integer(field) => row(field) is Integer,
        ClaimTest::Text(field) => row(field) is Text,
        ClaimTest::NotEmpty(field) => !(row(field) matches StoredField::Text(text) && text.len() == 0),
        ClaimTest::Positive(field) => above(row(field), 0),
        ClaimTest::Same(left, right) => row(left) == row(right),
        ClaimTest::WithinFence(field) => within_fence(row, field),
        ClaimTest::DefaultedSame(field, default, expected) =>
            (if row(field) is Missing || row(field) is Null { row(default) } else { row(field) }) == row(expected),
        ClaimTest::BothOrNeither(left, right) =>
            (row(left) is Missing && row(right) is Missing)
            || (within_fence(row, left) && within_fence(row, right) && row(left) == row(right)),
        ClaimTest::StatusOfKind(pairs) =>
            (row(ClaimField::Status), row(ClaimField::Kind))
                == (StoredField::Text(pairs@[0].0@), StoredField::Text(pairs@[0].1@))
            || (row(ClaimField::Status), row(ClaimField::Kind))
                == (StoredField::Text(pairs@[1].0@), StoredField::Text(pairs@[1].1@)),
        ClaimTest::PhaseIn(phases) =>
            row(ClaimField::Phase) == StoredField::Text(phases@[0]@)
            || row(ClaimField::Phase) == StoredField::Text(phases@[1]@),
    }
}

pub open spec fn claim_bound(binding: ClaimBinding, row: StoredClaim) -> bool {
    &&& claim_test_passes(binding.shape@[0], row)
    &&& claim_test_passes(binding.shape@[1], row)
    &&& claim_test_passes(binding.shape@[2], row)
    &&& claim_test_passes(binding.shape@[3], row)
    &&& claim_test_passes(binding.shape@[4], row)
    &&& claim_test_passes(binding.shape@[5], row)
    &&& claim_test_passes(binding.shape@[6], row)
    &&& claim_test_passes(binding.shape@[7], row)
    &&& claim_test_passes(binding.shape@[8], row)
    &&& claim_test_passes(binding.shape@[9], row)
    &&& claim_test_passes(binding.shape@[10], row)
    &&& claim_test_passes(binding.fences@[0], row)
    &&& claim_test_passes(binding.fences@[1], row)
    &&& claim_test_passes(binding.fences@[2], row)
    &&& claim_test_passes(binding.fences@[3], row)
    &&& claim_test_passes(binding.fences@[4], row)
    &&& claim_test_passes(binding.fences@[5], row)
    &&& claim_test_passes(binding.fences@[6], row)
    &&& claim_test_passes(binding.custody@[0], row)
    &&& claim_test_passes(binding.custody@[1], row)
    &&& claim_test_passes(binding.custody@[2], row)
    &&& claim_test_passes(binding.custody@[3], row)
    &&& claim_test_passes(binding.custody@[4], row)
}

/// The operation that admitted the claim: the admitted fence when both sides store one, else the current one.
pub open spec fn admission_fence(row: StoredClaim, current: int, origin: int) -> bool {
    match row(ClaimField::AdmittedFence) {
        StoredField::Missing => row(ClaimField::ClaimedAdmittedFence) is Missing && origin == current,
        StoredField::Integer(admitted) =>
            row(ClaimField::ClaimedAdmittedFence) == StoredField::Integer(admitted) && origin == admitted,
        _ => false,
    }
}

/// The whole meaning of a bound operation, without its evaluation order.
pub open spec fn operation_is_claimed(row: StoredClaim) -> bool {
    &&& row(ClaimField::Operation) is Object && row(ClaimField::Claim) is Object
    &&& row(ClaimField::LeaseUntil) is Integer
    &&& row(ClaimField::Deadline) is Integer && row(ClaimField::Deadline) == row(ClaimField::ClaimedDeadline)
    &&& (row(ClaimField::WorkFence) matches StoredField::Integer(work) && work >= 1)
    &&& (row(ClaimField::OperationId) matches StoredField::Text(id) && id.len() != 0)
    &&& row(ClaimField::OperationId) == row(ClaimField::ClaimedOperationId)
    &&& row(ClaimField::Kind) == row(ClaimField::ClaimedKind)
    &&& ((row(ClaimField::Status) == StoredField::Text("preparing"@)
            && row(ClaimField::Kind) == StoredField::Text("create_workspace"@))
        || (row(ClaimField::Status) == StoredField::Text("removing"@)
            && row(ClaimField::Kind) == StoredField::Text("remove_workspace"@)))
    &&& (row(ClaimField::Fence) matches StoredField::Integer(current)
        && row(ClaimField::ClaimedFence) == StoredField::Integer(current)
        && (row(ClaimField::OriginatingFence) matches StoredField::Integer(origin)
            && 1 <= origin <= current && admission_fence(row, current, origin)))
    &&& row(ClaimField::Owner) == row(ClaimField::ClaimedOwner)
    &&& row(ClaimField::Phase) == row(ClaimField::ClaimedPhase)
    &&& (row(ClaimField::Phase) == StoredField::Text("executing"@)
        || row(ClaimField::Phase) == StoredField::Text("fencing_rollback"@))
}

pub open spec fn claim_binding_rule(binding: ClaimBinding) -> bool {
    forall |row: StoredClaim| #[trigger] claim_bound(binding, row) <==> operation_is_claimed(row)
}

pub open spec fn claim_live(live: LiveClaim, row: StoredClaim, until: int, now: int) -> bool {
    &&& row(live.same@[0].0) == row(live.same@[0].1)
    &&& row(live.same@[1].0) == row(live.same@[1].1)
    &&& server_time_passes(
        ServerTimeTest { refuse_unreadable: false, operator: live.lease_operator }, Some(until), now,
    )
}

/// `until` is the lease end, an integer in every bound operation.
pub open spec fn live_claim_rule(live: LiveClaim) -> bool {
    forall |row: StoredClaim, until: int, now: int| #[trigger] claim_live(live, row, until, now) <==> (
        row(ClaimField::WorkFence) == row(ClaimField::RecordFence)
        && row(ClaimField::Owner) == row(ClaimField::RecordHolder)
        && until >= now + 1
    )
}

/// The times of one renewal in milliseconds. `stored` is the work expiry when it can be read.
pub struct RenewalTimes {
    pub lease_until: int,
    pub stored: Option<int>,
    pub requested: int,
    pub now: int,
    pub term: int,
}

pub open spec fn renewed_deadline(plan: NumberedRenewal, times: RenewalTimes) -> int {
    let kept = match times.stored {
        Some(stored) => choose_time(plan.kept@, stored, times.requested),
        None => times.requested,
    };
    choose_time(plan.capped@, kept, times.now + times.term)
}

pub open spec fn gate_opens(plan: NumberedRenewal, gate: RenewalGate, times: RenewalTimes) -> bool {
    match gate {
        RenewalGate::LeaseDoesNotShrink => times.lease_until <= times.now + times.term,
        RenewalGate::RequestIsLater => times.requested > times.now,
        RenewalGate::DeadlineIsALaterSecond => renewed_deadline(plan, times) / 1000 > times.now / 1000,
    }
}

/// `None` when the row is left as it is.
pub open spec fn renewal_result(plan: NumberedRenewal, times: RenewalTimes) -> Option<int> {
    if gate_opens(plan, plan.gates@[0], times) && gate_opens(plan, plan.gates@[1], times)
        && gate_opens(plan, plan.gates@[2], times) {
        Some(renewed_deadline(plan, times))
    } else {
        None
    }
}

/// The later of the stored expiry and the request, but not after the term.
pub open spec fn capped_expiry(times: RenewalTimes) -> int {
    let end = times.now + times.term;
    let later = if times.stored matches Some(stored) && stored > times.requested { times.stored->Some_0 } else { times.requested };
    if end < later { end } else { later }
}

pub open spec fn numbered_renewal_rule(plan: NumberedRenewal) -> bool {
    &&& forall |times: RenewalTimes| #[trigger] renewal_result(plan, times) == (
        if times.lease_until <= times.now + times.term && times.requested > times.now
            && capped_expiry(times) / 1000 > times.now / 1000 {
            Some(capped_expiry(times))
        } else {
            None
        }
    )
    &&& plan.copies@[0]@ == "work_lease_expires_at"@
    &&& plan.copies@[1]@ == "record.work.lease.expires_at"@
}
}
