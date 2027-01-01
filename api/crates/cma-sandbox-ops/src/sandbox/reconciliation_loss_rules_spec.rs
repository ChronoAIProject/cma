verus! {

pub open spec fn startup_page_progress_rule<Cursor, E>(
    current: bool, first_error: Option<E>, items: usize, prefix: usize,
    deferred: usize, next: Option<Cursor>, progress: StartupPageProgress<Cursor, E>,
) -> bool {
    let active = current && first_error is None;
    let retry = deferred != 0 || (prefix == 0 && items != 0);
    match progress {
        StartupPageProgress::AuthorityLost => !current,
        StartupPageProgress::Error(error) => current && first_error == Some(error),
        StartupPageProgress::Retry => active && retry,
        StartupPageProgress::ContinueAt(index) => active && !retry && prefix < items
            && index as int + 1 == prefix as int,
        StartupPageProgress::Finished(cursor) => active && !retry && prefix >= items && cursor == next,
    }
}

pub open spec fn retain_lost_binding_rule(home: bool, runtime: Option<&[u8]>, retain: bool) -> bool {
    retain <==> (
        home && runtime is Some
            && crate::rules::prefix_matches(runtime.unwrap()@, b"agent-sandbox:"@)
    )
}

pub open spec fn registered_loss_publisher_rule<T>(
    publisher: Option<(T, bool)>,
    selected: Option<T>,
) -> bool {
    match selected {
        Some(port) => publisher == Some((port, true)),
        None => !(publisher is Some && publisher.unwrap().1),
    }
}

pub open spec fn handled_loss_rule(outcome: LossKind, handled: bool) -> bool {
    !handled <==> (outcome is Superseded || outcome is NotEligible || outcome is Error)
}

pub open spec fn startup_loss_page_rule(
    registered: bool,
    started: Option<u64>,
    placement_revision: u64,
    startup: bool,
) -> bool {
    !startup <==> (!registered || started == Some(placement_revision))
}

pub open spec fn completed_loss_revision_rule<Cursor>(
    placement_revision: u64,
    page: &StartupPage<Cursor>,
    completed: Option<u64>,
) -> bool {
    &&& (completed == Some(placement_revision)) <==>
        (match page {
            StartupPage::Settled { next } => next.is_none(),
            _ => false,
        })
    &&& completed.is_some() ==> completed.unwrap() == placement_revision
}


pub open spec fn binding_page_action_rule<Cursor>(
    page: &StartupPage<Cursor>, retries: u8, orphan_fence: Option<u64>,
    action: &BindingPageAction<Cursor>,
) -> bool {
    use crate::rules::Phase;

    let attempts = if retries == u8::MAX { u8::MAX as int } else { retries as int + 1 };
    match action {
        BindingPageAction::Settled { next, phase } =>
            (page matches StartupPage::Settled { next: original } && *next == *original)
            && (phase is None <==> next is Some)
            && (phase == &Some(Phase::OrphanInventory) <==> next is None && orphan_fence is Some)
            && (phase == &Some(Phase::PlatformSpend) <==> next is None && orphan_fence is None),
        BindingPageAction::Retry { attempts: observed } =>
            page is Retry && attempts < 3 && *observed as int == attempts,
        BindingPageAction::Exhausted { attempts: observed, phase } =>
            page is Retry && attempts >= 3 && *observed as int == attempts
                && *phase == Phase::PlatformSpend,
        BindingPageAction::AuthorityLost => page is AuthorityLost,
    }
}


pub open spec fn reconciliation_placement_rule(
    admitted: u64, current: Option<(u64, &[u16])>, bucket: u16, allowed: bool,
) -> bool {
    allowed <==> (current matches Some((revision, buckets)) && revision == admitted
        && exists|index: int| 0 <= index < buckets@.len() && #[trigger] buckets@[index] == bucket)
}

pub open spec fn reconciliation_rank_zero_rule<View>(
    admitted: u64, observed: Option<(View, u64, bool)>, selected: Option<View>,
) -> bool {
    &&& (selected is Some <==> observed is Some
        && observed.unwrap().1 == admitted && observed.unwrap().2)
    &&& (selected is Some ==> selected.unwrap() == observed.unwrap().0)
}

pub open spec fn reconciliation_orphan_fence_rule(
    lease_revision: u64, lease_fence: u64, current_revision: u64, current_fence: Option<u64>,
    allowed: bool,
) -> bool {
    allowed <==> lease_revision == current_revision && current_fence == Some(lease_fence)
}

pub open spec fn reconciliation_orphan_member_rule(
    lease_member: &str, current_member: Option<&str>, allowed: bool,
) -> bool {
    allowed <==> current_member is Some && current_member.unwrap()@ == lease_member@
}

pub open spec fn reconciliation_unscoped_orphan_rule(test_fixture: bool, fence: u64, allowed: bool) -> bool {
    allowed <==> test_fixture && fence == 0
}


pub open spec fn reconciliation_confirmation_rule<Error>(
    confirmed: bool, conflict: Error, result: Result<(), Error>,
) -> bool {
    &&& (result == Ok(()) <==> confirmed)
    &&& (result == Err(conflict) <==> !confirmed)
}

pub open spec fn reconciliation_entry_rule(
    test_fixture: bool, router_present: bool, revision: Option<u64>,
    retained: Option<Option<u64>>, entry: ReconciliationEntry,
) -> bool {
    let admitted = revision is Some || (test_fixture && !router_present);
    let stale = retained is Some && retained.unwrap() != revision;
    match entry {
        ReconciliationEntry::Refused => !admitted,
        ReconciliationEntry::Reuse => admitted && !stale,
        ReconciliationEntry::Reset => admitted && stale,
    }
}

pub open spec fn reconciliation_step_deadline_rule(
    scoped: bool, phase: crate::rules::Phase, bounded: bool,
) -> bool {
    !bounded <==> scoped && phase == crate::rules::Phase::Authority
}

pub open spec fn orphan_scan_entry_rule(
    phase: crate::rules::Phase, disabled: bool, scoped: bool, fence: Option<u64>,
    entry: OrphanScanEntry,
) -> bool {
    let orphan = crate::rules::orphan_phase_rule(phase, true);
    match entry {
        OrphanScanEntry::RunPhase => !orphan || (!scoped && !disabled),
        OrphanScanEntry::ConfirmClaim => orphan && scoped && !disabled && fence is Some,
        OrphanScanEntry::Withdraw => orphan && (disabled || (scoped && fence is None)),
    }
}

pub open spec fn orphan_inventory_reset_rule(
    phase: crate::rules::Phase, authorized: bool, next: Option<crate::rules::Phase>,
) -> bool {
    use crate::rules::Phase;
    let orphan = crate::rules::orphan_phase_rule(phase, true);
    &&& (next is None <==> !orphan)
    &&& (next == Some(Phase::OrphanInventory) <==> orphan && authorized)
    &&& (next == Some(Phase::PlatformSpend) <==> orphan && !authorized)
}

pub open spec fn orphan_home_lease_rule(
    scope: Option<(&str, u64)>, fence: Option<u64>, lease: Result<OrphanHomeLease<'_>, ()>,
) -> bool {
    match lease {
        Err(()) => scope is Some && fence is None,
        Ok(lease) => {
            &&& scope is None ==> lease.member@ == "fixture-member"@
                && lease.revision == 0 && lease.fence == 0
            &&& scope is Some ==> lease.member@ == scope.unwrap().0@
                && lease.revision == scope.unwrap().1 && fence == Some(lease.fence)
        }
    }
}

pub open spec fn orphan_custody_page_end_rule<Cursor>(
    next: &Option<Cursor>, phase: Option<crate::rules::Phase>,
) -> bool {
    &&& (phase is None <==> next is Some)
    &&& (phase == Some(crate::rules::Phase::Runtimes) <==> next is None)
}

pub open spec fn orphan_custody_read_rule<Page, Error>(
    read: Result<Page, OrphanCustodyFailure<Error>>, result: Result<Option<Page>, Error>,
) -> bool {
    match result {
        Ok(Some(page)) => read == Ok(page),
        Ok(None) => read matches Err(OrphanCustodyFailure::Corrupt),
        Err(error) => read == Err(OrphanCustodyFailure::Other(error)),
    }
}

pub open spec fn reconciliation_binding_phase_rule(phase: crate::rules::Phase, binding: bool) -> bool {
    binding <==> phase == crate::rules::Phase::Inventory || phase == crate::rules::Phase::Authority
}

pub open spec fn reconciliation_queue_refresh_rule(
    refreshing: bool, phase: crate::rules::Phase, queue: bool,
) -> bool {
    queue <==> !refreshing && phase != crate::rules::Phase::Inventory && phase != crate::rules::Phase::Authority
}

pub open spec fn reconciliation_refresh_finish_rule(
    refresh: Option<crate::rules::Phase>, sweep: crate::rules::Phase,
    result: ReconciliationRefreshFinish,
) -> bool {
    let pending = refresh == Some(crate::rules::Phase::Inventory)
        || refresh == Some(crate::rules::Phase::Authority);
    &&& (result.clear_refresh <==> refresh is Some && !pending)
    &&& (result.complete <==> sweep == crate::rules::Phase::Complete && !pending)
}

pub open spec fn orphan_fence_change_rule(
    original: Option<u64>, renewed: Option<u64>, change: OrphanFenceChange,
) -> bool {
    match change {
        OrphanFenceChange::Unchanged => original == renewed,
        OrphanFenceChange::Lost => original is Some && renewed is None,
        OrphanFenceChange::Acquired(fence) => original != renewed && renewed == Some(fence),
    }
}

pub open spec fn orphan_renewed_fence_rule(
    renewed: u64, leader_current: bool, selected: Option<u64>,
) -> bool {
    &&& (selected == Some(renewed) <==> leader_current)
    &&& (selected is None <==> !leader_current)
}

}
