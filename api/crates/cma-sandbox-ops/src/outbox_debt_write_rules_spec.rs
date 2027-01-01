verus! {

pub open spec fn debt_lease_text_rule(allowed: Seq<&str>, stored: &str, listed: bool) -> bool {
    listed <==> exists|i: int| 0 <= i < allowed.len() && (#[trigger] allowed[i])@ == stored@
}

pub open spec fn debt_parent_read_rule(
    kind: RetirementResourceKind, stored: Option<&str>, sandbox: &str, read: DebtParentRead,
) -> bool {
    let named = stored is Some && stored.unwrap()@ == sandbox@;
    match read {
        DebtParentRead::Itself => kind is Sandbox,
        DebtParentRead::Sandbox => !(kind is Sandbox) && named,
        DebtParentRead::Foreign => !(kind is Sandbox) && !named,
    }
}

pub open spec fn debt_row_lookup_rule(listed: Option<bool>, read: bool) -> bool {
    !read <==> listed == Some(false)
}

pub open spec fn guard_debt_stands_rule(existing: Option<OutboxStatus>, stands: bool) -> bool {
    !stands <==> existing is Some && !(existing.unwrap() is GuardPending)
}

pub open spec fn payable_debt_stands_rule(existing: Option<OutboxStatus>, stands: bool) -> bool {
    !stands <==> existing is Some && existing.unwrap() is GuardPending
}

pub open spec fn guard_resolution_write_rule(
    recorded: Option<bool>, current: OutboxStatus, due_at_ms: Option<i64>, write: GuardResolutionWrite,
) -> bool {
    let open = recorded is None && current is GuardPending;
    let led_here = if due_at_ms is Some { !(current is GuardPending) } else { current is Settled };
    let repeated = recorded == Some(true) && led_here;
    match write {
        GuardResolutionWrite::Write(next) => open
            && (next is Pending <==> due_at_ms is Some) && (next is Settled <==> due_at_ms is None),
        GuardResolutionWrite::Kept => repeated,
        GuardResolutionWrite::Superseded => !open && !repeated,
    }
}

pub open spec fn mint_dispatch_rule(current: OutboxStatus, recorded: Option<bool>, dispatch: MintDispatch) -> bool {
    match dispatch {
        MintDispatch::Superseded => !(current is GuardPending),
        MintDispatch::Reserve => current is GuardPending && recorded is None,
        MintDispatch::Existing => current is GuardPending && recorded == Some(true),
        MintDispatch::Conflict => current is GuardPending && recorded == Some(false),
    }
}

pub open spec fn dispatch_time_left_rule(lease_ms: i64, left: i64) -> bool {
    if lease_ms <= 0 { left == 0 } else { 2 * left <= lease_ms < 2 * left + 2 }
}

pub open spec fn mint_clears_guard_rule(recorded: Option<bool>, clears: bool) -> bool {
    clears <==> recorded == Some(true)
}

pub open spec fn rollback_slot_released_rule(released: Option<bool>, ready: bool) -> bool {
    ready <==> released == Some(true)
}

pub open spec fn rollback_guard_rule(recorded: bool, now_ms: i64, guard: RollbackGuard) -> bool {
    match guard {
        RollbackGuard::Activate { due_at_ms } => recorded && due_at_ms == now_ms,
        RollbackGuard::NeverDispatched => !recorded,
    }
}

pub open spec fn preemption_proof_rule(
    recorded: bool, write_fence: u64, retire_fence: u64, proved: PreemptionProof,
) -> bool {
    match proved {
        PreemptionProof::Stored => recorded,
        PreemptionProof::Direct => !recorded && retire_fence == write_fence + 1,
        PreemptionProof::Superseded => !recorded && retire_fence != write_fence + 1,
    }
}

pub open spec fn guard_handover_rule<M>(recorded: Option<M>, handover: GuardHandover<M>) -> bool {
    match handover {
        GuardHandover::Transfer(mint) => recorded == Some(mint),
        GuardHandover::NeverDispatched => recorded is None,
    }
}

pub open spec fn home_allocation_record_rule(owner: &str, pool: &str, record: HomeAllocationRecord) -> bool {
    match record {
        HomeAllocationRecord::PreparedHome => owner@ == pool@,
        HomeAllocationRecord::OwnSandbox => owner@ != pool@,
    }
}

pub open spec fn debt_batch_rule(debts: usize, sealed: bool, listed: bool, batch: DebtBatch) -> bool {
    match batch {
        DebtBatch::Empty => debts == 0 && !sealed,
        DebtBatch::Together => debts > 1 && listed,
        DebtBatch::EachAlone => !(debts == 0 && !sealed) && !(debts > 1 && listed),
    }
}

pub open spec fn debt_batch_together_rule(batch: DebtBatch, debts: usize, conflicts: Seq<bool>, together: bool) -> bool {
    together <==> batch is Together && debts == conflicts.len()
        && (forall|i: int| 0 <= i < conflicts.len() ==> !conflicts[i])
}

pub open spec fn credential_seal_write_rule(stored: Option<bool>, write: CredentialSealWrite) -> bool {
    match write {
        CredentialSealWrite::Write => stored is None,
        CredentialSealWrite::Kept => stored == Some(true),
        CredentialSealWrite::Conflict => stored == Some(false),
    }
}
}
