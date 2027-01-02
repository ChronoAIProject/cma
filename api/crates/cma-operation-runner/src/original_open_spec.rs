use cma_runtime_wire::runtime_ledger_maintenance::ledger_hex_sha256_rule;
use cma_types::clock::utc_text_result;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn offline_optional_text_result(a: Option<&str>, b: Option<&str>, same: bool) -> bool {
    same <==> ((a is None && b is None) || (a matches Some(a) && b matches Some(b) && a@ == b@))
}

pub open spec fn offline_workspace_identity(a: OfflineWorkspace<'_>, b: OfflineWorkspace<'_>) -> bool {
    a.id@ == b.id@ && a.sandbox@ == b.sandbox@ && a.owner@ == b.owner@
        && a.created_at@ == b.created_at@ && a.name@ == b.name@ && a.path@ == b.path@
        && offline_optional_text_result(a.commit, b.commit, true)
}

pub open spec fn offline_open_scope_result(
    sandbox: OfflineParent<'_>, current: OfflineWorkspace<'_>, workspace: OfflineWorkspace<'_>,
    agent: OfflineAgent<'_>, tree: OfflineTree<'_>, exact_agent: bool, exact_tree: bool,
    path: bool, allowed: bool,
) -> bool {
    allowed <==> exact_agent && exact_tree && path
        && sandbox.id@ == agent.sandbox@ && sandbox.owner@ == agent.owner@
        && sandbox.status is Paused && !sandbox.runtime
        && workspace.id@ == agent.workspace@ && workspace.sandbox@ == sandbox.id@
        && workspace.owner@ == agent.owner@ && offline_workspace_identity(current, workspace)
        && tree.id@ == agent.tree@ && (tree.agent matches Some(id) && id@ == agent.id@)
        && tree.workspace@ == workspace.id@ && tree.sandbox@ == sandbox.id@ && tree.owner@ == agent.owner@
}

pub open spec fn offline_valid_startup_lease(lease: StartupLease<'_>) -> bool {
    lease.kind is StartAgent && lease.id@.len() > 0 && 0 < lease.origin <= lease.fence
}

pub open spec fn offline_startup_lease_result<'a>(
    published: Option<StartupLease<'a>>, current: Option<StartupLease<'a>>,
    result: Result<Option<StartupLease<'a>>, ()>,
) -> bool {
    let selected = if published is Some { published } else { current };
    let valid = selected is None || offline_valid_startup_lease(selected.unwrap());
    (valid && result == Ok(selected)) || (!valid && result is Err)
}

pub open spec fn offline_startup_unclaimed_result(
    lease: StartupLease<'_>, expected_owner: &str, unclaimed: bool,
) -> bool {
    unclaimed <==> offline_valid_startup_lease(lease) && lease.owner@ == expected_owner@
        && lease.fence == 1 && lease.origin == 1 && lease.phase is Executing
}

pub open spec fn offline_empty_journal(journal: OfflineStartupJournal) -> bool {
    !journal.receiver && !journal.first_release && !journal.first_interruption
}

pub open spec fn offline_open_pristine_result(
    status: WorktreeStatus, no_effects: bool, never_dispatched: bool,
    branch: &str, unmaterialized: &str, startup: Option<OfflineStartup>, absent: bool,
) -> bool {
    let unstarted = startup is None || (startup matches Some(stored)
        && !stored.pin && !stored.publication && offline_empty_journal(stored.journal)
        && (stored.lease_unclaimed is None || stored.lease_unclaimed.unwrap()));
    absent <==> status is Removed && no_effects && never_dispatched && branch@ == unmaterialized@ && unstarted
}

pub open spec fn offline_no_dispatch_result(observed: OfflineDispatch, absent: bool) -> bool {
    absent <==> !(observed.original_open || observed.work_lease || observed.work_receipts
        || observed.cleanup_debt || observed.cleanup_hold || observed.restart_order || observed.skills
        || observed.warm_conversation || observed.live_skills || observed.recovered_trees
        || observed.ready || observed.conversation || observed.generation || observed.active_turn
        || observed.operation || observed.queued)
}

pub open spec fn offline_pin_branch_matches(tree: OfflineTree<'_>, expected: OpenKey<'_>) -> bool {
    let bare = tree.branch@ == expected.unmaterialized@;
    let opened = tree.branch@ == expected.materialized@;
    match tree.status {
        WorktreeStatus::Creating | WorktreeStatus::Failed => bare,
        WorktreeStatus::Ready => opened,
        WorktreeStatus::Removing | WorktreeStatus::Removed => opened || bare,
    }
}

pub open spec fn offline_open_pin_result<'a>(
    pin: OpenPin<'a>,
    home: &str,
    workspace: OfflineWorkspace<'_>,
    tree: OfflineTree<'_>,
    expected: OpenKey<'_>,
    lease: Option<StartupLease<'_>>,
    proof: Option<OpenProof<'_>>,
    selected: Option<&'a str>,
) -> bool {
    let lease_matches = lease is None || (lease matches Some(row)
        && row.id@ == pin.operation@ && row.origin == pin.origin);
    let proof_matches = proof is None || (proof matches Some(row)
        && row.key@ == pin.key@ && row.digest@ == pin.digest@);
    let exact = pin.origin > 0 && pin.operation@.len() > 0
        && pin.key@ == expected.effect@ && pin.sandbox@ == tree.sandbox@
        && pin.home@ == home@ && (pin.workspace matches Some(id) && id@ == workspace.id@)
        && pin.tree@ == tree.id@ && pin.path@ == tree.path@ && pin.branch@ == expected.unmaterialized@
        && offline_pin_branch_matches(tree, expected)
        && (tree.agent matches Some(id) && id@ == pin.agent@)
        && pin.target_workspace@ == workspace.name@ && pin.target_tree@ == tree.name@
        && pin.base@.len() > 0 && pin.base@ == tree.base@
        && (workspace.commit matches Some(commit) && commit@ == pin.base@)
        && lease_matches && proof_matches;
    if exact { selected == Some(pin.key) } else { selected is None }
}

pub open spec fn offline_open_receipt_result(
    key: &str, digest: &str, received_key: &str, received_digest: &str,
    conversation: Option<&str>, selected: Option<&str>,
) -> bool {
    if key@ == received_key@ && digest@ == received_digest@ { selected == conversation }
    else { selected is None }
}

#[verifier::prophetic]
pub open spec fn offline_pinned_receipt_has_one_answer<'a, R, F: FnOnce(&'a R, &'a str) -> bool>(
    pin_key: &str, pin_digest: &str, receipt: Option<StoredOpenReceipt<'a, R>>,
    conversation: Option<&'a str>, validate: F,
) -> bool {
    receipt matches Some(stored) ==> {
        conversation matches Some(retained) ==> {
            let args = (stored.record, retained);
            pin_key@ == stored.key@ && pin_digest@ == stored.digest@ ==> {
                &&& validate.requires(args)
                &&& forall |a: bool, b: bool|
                    #[trigger] validate.ensures(args, a) && #[trigger] validate.ensures(args, b) ==> a == b
            }
        }
    }
}

#[verifier::prophetic]
pub open spec fn offline_pinned_receipt_result<'a, R, F: FnOnce(&'a R, &'a str) -> bool>(
    pin_key: &str, pin_digest: &str, receipt: Option<StoredOpenReceipt<'a, R>>,
    conversation: Option<&'a str>, validate: F, result: Result<(), ()>,
) -> bool {
    match (receipt, conversation) {
        (None, _) => result == Ok(()),
        (Some(stored), Some(retained)) if pin_key@ == stored.key@ && pin_digest@ == stored.digest@ => {
            &&& (result == Ok(()) || result == Err(()))
            &&& validate.ensures((stored.record, retained), result == Ok(()))
        },
        (Some(_), _) => result == Err(()),
    }
}

pub open spec fn offline_open_route_result(
    pin: Result<Option<&str>, ()>, published: bool, status: WorktreeStatus, route: OfflineOpenRoute<'_>,
) -> bool {
    match pin {
        Err(_) => route is Conflict,
        Ok(key) => if published {
            route is ReadPublication
        } else if key is None {
            route is CheckReservation
        } else if status is Removed {
            route matches OfflineOpenRoute::Pinned(None)
        } else {
            route matches OfflineOpenRoute::Pinned(replayed) && key == replayed
        },
    }
}

pub open spec fn offline_published_entry_result(
    current_lease: bool, published_home: &str, home: &str,
    workspace: OfflineWorkspace<'_>, tree: OfflineTree<'_>, ready: OfflineTree<'_>, accepted: bool,
) -> bool {
    accepted <==> !current_lease && published_home@ == home@
        && (tree.status is Ready || tree.status is Removing || tree.status is Removed)
        && ready.base@.len() > 0 && (workspace.commit matches Some(base) && base@ == tree.base@)
}

pub open spec fn offline_same_checkout_result(
    original: OfflineTree<'_>, current: OfflineTree<'_>, matches: bool,
) -> bool {
    matches <==> original.id@ == current.id@ && offline_optional_text_result(original.agent, current.agent, true)
        && original.workspace@ == current.workspace@ && original.sandbox@ == current.sandbox@
        && original.owner@ == current.owner@ && original.name@ == current.name@
        && original.path@ == current.path@ && original.base@ == current.base@
}

#[verifier::prophetic]
pub open spec fn published_open_receipt_comparison_ready<'a, R, F: FnOnce(&'a R, &'a R) -> bool>(
    constructed: Option<&'a R>, stored: Option<&'a R>, same: F,
) -> bool {
    constructed matches Some(receipt) ==> {
        stored matches Some(observed) ==> {
            let args = (observed, receipt);
            &&& same.requires(args)
            &&& same.ensures(args, *observed == *receipt)
            &&& forall |a: bool, b: bool|
                #[trigger] same.ensures(args, a) && #[trigger] same.ensures(args, b) ==> a == b
        }
    }
}

pub open spec fn published_open_receipt_result<R>(
    constructed: Option<&R>, stored: Option<&R>, result: PublishedOpenReceipt,
) -> bool {
    match (constructed, stored) {
        (None, _) => result is ConstructionRefused,
        (Some(_), None) => result is StoredAbsent,
        (Some(receipt), Some(stored)) => {
            &&& (result is Exact <==> *stored == *receipt)
            &&& (result is Mismatch <==> *stored != *receipt)
        },
    }
}

pub open spec fn offline_published_checkout_result(
    row: PublishedCheckout<'_, '_>, key: Result<Option<&str>, ()>,
) -> bool {
    let exact = (row.receipt is StoredAbsent || row.receipt is Exact)
        && row.source.status is Creating && row.source.branch@ == row.expected.unmaterialized@
        && offline_same_checkout_result(row.source, row.current, true)
        && row.ready.status is Ready && offline_same_checkout_result(row.ready, row.current, true)
        && row.ready.branch@ == row.current.branch@
        && row.proof.agent@ == row.agent@ && row.proof.fence == row.fence
        && row.proof.key@ == row.expected.effect@ && row.proof.path@ == row.current.path@
        && row.proof.branch@ == row.current.branch@ && row.current.branch@ == row.expected.materialized@
        && row.proof.base@ == row.current.base@;
    if !exact { key is Err } else {
        if row.current.status is Removed { key == Ok(None) } else { key == Ok(Some(row.proof.key)) }
    }
}

pub open spec fn offline_open_reserved_result(
    workspace: OfflineWorkspace<'_>, tree: OfflineTree<'_>, unmaterialized: &str,
    journal: OfflineStartupJournal, unclaimed: bool, never_dispatched: bool, reserved: bool,
) -> bool {
    reserved <==> tree.status is Creating && tree.branch@ == unmaterialized@
        && (tree.base@.len() == 0 || (workspace.commit matches Some(commit) && commit@ == tree.base@))
        && offline_empty_journal(journal) && unclaimed && never_dispatched
}

pub open spec fn original_open_receipt_start_result(
    authority: u64, origin: u64, generation: u64, allowed: bool,
) -> bool {
    allowed <==> 0 < generation && origin <= authority
}

pub open spec fn original_open_receipt_identity_result(
    key: &str, conversation: &str, binding: OriginalOpenIdentity<'_>, accepted: bool,
) -> bool {
    accepted <==> match binding {
        OriginalOpenIdentity::Legacy(expected) => key@ == expected@,
        OriginalOpenIdentity::Numbered(row) => row.origin != 0 && row.admitted_operation_nonblank
            && row.conversation_nonblank && row.conversation@ == conversation@ && row.expected_effect@ == key@,
    }
}

pub open spec fn original_open_receipt_fields(digest: &str, completed_at: &str) -> bool {
    ledger_hex_sha256_rule(digest.spec_bytes()) && !utc_text_result(completed_at, None)
}

#[verifier::prophetic]
pub open spec fn original_open_identity_has_one_answer<F: FnOnce() -> bool>(
    digest: &str, completed_at: &str, identity: F,
) -> bool {
    original_open_receipt_fields(digest, completed_at) ==> {
        &&& identity.requires(())
        &&& forall |a: bool, b: bool|
            #[trigger] identity.ensures((), a) && #[trigger] identity.ensures((), b) ==> a == b
    }
}

#[verifier::prophetic]
pub open spec fn original_open_receipt_validation_result<F: FnOnce() -> bool>(
    digest: &str, completed_at: &str, identity: F, accepted: bool,
) -> bool {
    if original_open_receipt_fields(digest, completed_at) {
        identity.ensures((), accepted)
    } else {
        !accepted
    }
}

}
