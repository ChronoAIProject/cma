verus! {

pub open spec fn pending_status_read_rule(
    resource: ReferenceResource<'_>, intent: PendingDebtIntent, read: bool,
) -> bool {
    read <==> (resource is Sandbox && !(intent is Channel))
}

pub open spec fn pending_text_is(observed: Option<&str>, expected: &str) -> bool {
    observed is Some && observed.unwrap()@ == expected@
}

pub open spec fn pending_lease_exact(
    plan: PendingLease<'_>, statuses: Seq<&str>, operations: Seq<&str>, phase: &str, extra: PendingExtra<'_>,
) -> bool {
    plan.statuses@ =~= statuses
        && plan.operations@ =~= operations
        && plan.phase@ == phase@
        && plan.extra == extra
}

pub open spec fn pending_lease_rule(
    resource: ReferenceResource<'_>, intent: PendingDebtIntent, status: Option<&str>, plan: Option<PendingLease<'_>>,
) -> bool {
    let is_failed = pending_text_is(status, "failed");
    let is_paused = pending_text_is(status, "paused");
    match (resource, intent) {
        (ReferenceResource::Sandbox(sandbox), PendingDebtIntent::HomeGroup) if is_failed =>
            plan matches Some(plan) && pending_lease_exact(plan, seq!["failed"], seq!["provision_sandbox"], "fencing_rollback", PendingExtra::DispatchedHome(sandbox)),
        (ReferenceResource::Sandbox(_), intent) if is_failed && (intent is Home || intent is HomeReservation) =>
            plan matches Some(plan) && pending_lease_exact(plan, seq!["failed"], seq!["provision_sandbox", "claim_prepared_sandbox"], "fencing_rollback", PendingExtra::None),
        (ReferenceResource::Sandbox(_), PendingDebtIntent::Credential) if is_paused =>
            plan matches Some(plan) && pending_lease_exact(plan, seq!["paused"], seq!["revive_sandbox"], "fencing_rollback", PendingExtra::ReviveRollback),
        (ReferenceResource::Sandbox(_), _) =>
            plan matches Some(plan) && pending_lease_exact(plan, seq!["retiring"], seq!["retire_sandbox"], "executing", PendingExtra::None),
        (ReferenceResource::Workspace(_), PendingDebtIntent::Channel) =>
            plan matches Some(plan) && pending_lease_exact(plan, seq!["removing", "removed"], seq!["remove_workspace"], "executing", PendingExtra::None),
        (ReferenceResource::Agent(_), PendingDebtIntent::Channel) =>
            plan matches Some(plan) && pending_lease_exact(plan, seq!["deleting", "deleted"], seq!["delete_agent"], "executing", PendingExtra::None),
        _ => plan is None,
    }
}

pub open spec fn pending_sole_dispatch_rule<'a, T>(targets: &[Option<&'a T>], selected: Option<&'a T>) -> bool {
    selected == if targets@.len() == 1 { targets@[0] } else { None }
}

pub open spec fn pending_revive_cause_rule(cause: Option<&str>, allowed: bool) -> bool {
    allowed <==> (pending_text_is(cause, "deadline") || pending_text_is(cause, "effect_refused"))
}

pub open spec fn pending_revive_digest_rule(digest: Option<&str>, allowed: bool) -> bool {
    allowed <==> match digest {
        Some(digest) => exists|i: int| 0 <= i < digest@.len() && !(#[trigger] digest@[i]).is_whitespace(),
        None => false,
    }
}

pub open spec fn pending_dispatch_marker_matches(
    expected: PendingDispatchMarker<'_>, observed: Option<PendingDispatchMarker<'_>>,
) -> bool {
    match observed {
        None => false,
        Some(actual) => actual.field_count == expected.field_count
            && actual.operation@ == expected.operation@
            && actual.fence == expected.fence
            && actual.allocation@ == expected.allocation@
            && actual.generation == expected.generation
            && actual.digest@ == expected.digest@
            && actual.single_post == expected.single_post,
    }
}

pub open spec fn exact_pending_failed_home(
    sandbox: &str, original: PendingHomeOrigin<'_>, release: PendingHomeRelease<'_>,
    expected: Option<PendingDispatchMarker<'_>>, observed: [Option<PendingDispatchMarker<'_>>; 2],
) -> bool {
    (
        original.sandbox@ == sandbox@
        && pending_text_is(release.operation, original.operation)
        && release.fence == (if original.fence <= i64::MAX as u64 { Some(original.fence as i64) } else { None })
        && (expected matches Some(expected)
            && expected.field_count == 6
            && pending_dispatch_marker_matches(expected, observed@[0])
            && pending_dispatch_marker_matches(expected, observed@[1]))
    )
}
pub open spec fn pending_failed_home_rule(
    sandbox: &str, original: PendingHomeOrigin<'_>, release: PendingHomeRelease<'_>,
    expected: Option<PendingDispatchMarker<'_>>, observed: [Option<PendingDispatchMarker<'_>>; 2], allowed: bool,
) -> bool {
    allowed <==> exact_pending_failed_home(sandbox, original, release, expected, observed)
}

}
