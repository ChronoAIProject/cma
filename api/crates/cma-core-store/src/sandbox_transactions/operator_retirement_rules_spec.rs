verus! {

pub open spec fn operator_predecessor_clear_rule(
    unchanged: bool, provision: bool, reuse_cleanup: bool, clear: bool,
) -> bool {
    clear == (unchanged && !(provision || reuse_cleanup))
}

pub open spec fn creates_sandbox_rule(kind: MajorOpKind, creates: bool) -> bool {
    creates == (kind is ProvisionSandbox || kind is ClaimPreparedSandbox)
}

pub open spec fn adopted_create_rollback_rule(create: &CreateRollback<'_>, adopted: bool) -> bool {
    let rolling_back = create.provisioning && create.kind is ProvisionSandbox
        && create.phase is FencingRollback;
    let same_dispatch = (create.dispatch_operation matches Some(id) && id@ == create.operation@)
        && (create.dispatch_origin matches Some(fence) && fence as int == create.origin as int);
    adopted == (rolling_back && create.detached_authority && same_dispatch)
}

pub open spec fn create_dispatch_clear_rule(
    in_flight: bool, adopted_rollback: bool, dispatched: bool, clear: bool,
) -> bool {
    !clear == (in_flight && dispatched && !adopted_rollback)
}

pub open spec fn same_mint_dispatch(marker: MintMarker<'_>, debt_key: &str, prepared: bool) -> bool {
    match marker {
        MintMarker::Absent => !prepared,
        MintMarker::Key(key) => prepared && key@ == debt_key@,
        MintMarker::Invalid => false,
    }
}

pub open spec fn create_guard_clear_rule(facts: &CreateGuardFacts<'_>, clear: bool) -> bool {
    match facts.guard {
        GuardEvidence::Refused => !clear,
        GuardEvidence::Missing => clear == (facts.marker is Absent
            && (!facts.in_flight || !facts.managed_credential)),
        GuardEvidence::Stored { debt_key, status, prepared } => {
            let settled = status matches Some(status) && status@ == "settled"@;
            let pending = status matches Some(status) && status@ == "guard_pending"@;
            clear == (same_mint_dispatch(facts.marker, debt_key, prepared)
                && (settled || (pending && (prepared ==> facts.adopted_rollback))))
        },
    }
}

}
