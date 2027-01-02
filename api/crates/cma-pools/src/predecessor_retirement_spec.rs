use vstd::string::StringSliceAdditionalSpecFns;
verus! {

/// The stored authority, the native claim and the row name one member in every field.
pub open spec fn one_detached_member(
    stored: &DetachedMember<'_>, origin: &DetachedMember<'_>, row: &DetachedRow<'_>,
) -> bool {
    &&& stored.claim@ == row.claim@ && origin.claim@ == stored.claim@
    &&& row.same_receipt && row.same_request && row.generation == 1
    &&& origin.claim_uid@ == stored.claim_uid@
    &&& stored.sandbox is Some && origin.sandbox is Some && origin.sandbox->0@ == stored.sandbox->0@
    &&& origin.sandbox_uid@ == stored.sandbox_uid@
    &&& origin.volume@ == stored.volume@ && origin.volume_uid@ == stored.volume_uid@
    &&& origin.pool@ == stored.pool@
    &&& origin.image@ == stored.image@
    &&& row.image is Some && row.image->0@ == stored.image@
}

pub open spec fn detached_member_rule(
    stored: &DetachedMember<'_>, origin: &DetachedMember<'_>, row: &DetachedRow<'_>, agrees: bool,
) -> bool {
    agrees <==> one_detached_member(stored, origin, row)
}

pub open spec fn cleanup_fields_rule(unchanged: Seq<bool>, kept: bool) -> bool {
    kept <==> forall |field: int| 0 <= field < unchanged.len() ==> #[trigger] unchanged[field]
}

pub open spec fn cleanup_identities_rule(stored: usize, expected: usize, missing: bool) -> bool {
    missing <==> stored != expected
}

pub open spec fn cleanup_waits_rule(status: OutboxStatus, waits: bool) -> bool {
    waits <==> status is Pending
}

/// The receipt is the one of the claim name, or the one of its name and its UID.
pub open spec fn names_ended_claim(evidence: &str, claim: &EndedClaim<'_>) -> bool {
    ||| evidence@ == claim.absent@
    ||| claim.uid matches Some(uid) && uid@.len() > 0 && evidence@ == claim.absent@ + ":uid:"@ + uid@
}

pub open spec fn claim_absent(receipt: &CleanupReceipt<'_>, claim: &EndedClaim<'_>) -> bool {
    &&& receipt.evidence is Some && names_ended_claim(receipt.evidence->0, claim)
    &&& equal_member(receipt.member, claim.member)
}

pub open spec fn equal_member(stored: Option<&str>, member: Option<&str>) -> bool {
    match (stored, member) {
        (Some(stored), Some(member)) => stored@ == member@,
        (None, None) => true,
        _ => false,
    }
}

pub open spec fn claim_absence_rule(receipt: &CleanupReceipt<'_>, claim: &EndedClaim<'_>, proved: bool) -> bool {
    proved <==> claim_absent(receipt, claim)
}

pub open spec fn predecessor_owner_rule(sandbox_exists: bool, refusal: Option<PredecessorRefusal>) -> bool {
    if sandbox_exists {
        refusal == Some(PredecessorRefusal::Owned)
    } else {
        refusal is None
    }
}

pub open spec fn stored_guard(status: Option<&str>) -> PredecessorGuard {
    match status {
        Some(status) => if status@ == "guard_pending"@ || status@ == "pending"@ {
            PredecessorGuard::Open
        } else if status@ == "settled"@ {
            PredecessorGuard::Settled
        } else {
            PredecessorGuard::Ended
        },
        None => PredecessorGuard::Ended,
    }
}

pub open spec fn predecessor_guard_rule(status: Option<&str>, guard: PredecessorGuard) -> bool {
    guard == stored_guard(status)
}

pub open spec fn next_predecessor_step(
    guard: PredecessorGuard, lease: bool, absent: bool, adopted: bool,
) -> PredecessorStep {
    match guard {
        PredecessorGuard::Open => if lease {
            PredecessorStep::EndClaim
        } else {
            PredecessorStep::Refuse(PredecessorRefusal::LeaseMissing)
        },
        PredecessorGuard::Settled => if lease {
            PredecessorStep::Refuse(PredecessorRefusal::LeaseRemains)
        } else if absent {
            PredecessorStep::Delete
        } else if adopted {
            PredecessorStep::CheckRetirement
        } else {
            PredecessorStep::Refuse(PredecessorRefusal::AdoptionUnproved)
        },
        PredecessorGuard::Ended => PredecessorStep::Refuse(PredecessorRefusal::GuardEnded),
    }
}

pub open spec fn predecessor_step_rule(
    guard: PredecessorGuard, lease: bool, absent: bool, adopted: bool, step: PredecessorStep,
) -> bool {
    step == next_predecessor_step(guard, lease, absent, adopted)
}

pub open spec fn next_retirement_step(debt: Option<RetirementDebt<'_>>) -> RetirementStep {
    match debt {
        None => RetirementStep::Start,
        Some(debt) => match debt.status {
            Some(status) => if status@ == "pending"@ && debt.same_member {
                RetirementStep::Wait
            } else if status@ == "settled"@ && debt.absent {
                RetirementStep::Delete
            } else {
                RetirementStep::Refuse
            },
            None => RetirementStep::Refuse,
        },
    }
}

pub open spec fn retirement_step_rule(debt: Option<RetirementDebt<'_>>, step: RetirementStep) -> bool {
    step == next_retirement_step(debt)
}

pub open spec fn predecessor_refusal_rule(refusal: PredecessorRefusal, reason: &str) -> bool {
    reason@ == match refusal {
        PredecessorRefusal::Owned => "predecessor_prepared_is_owned"@,
        PredecessorRefusal::LeaseMissing => "predecessor_prepared_lease_unproven"@,
        PredecessorRefusal::LeaseRemains => "predecessor_prepared_lease_remains"@,
        PredecessorRefusal::AdoptionUnproved => "predecessor_prepared_adoption_unproven"@,
        PredecessorRefusal::GuardEnded => "predecessor_prepared_guard_terminal"@,
    }
}

}
