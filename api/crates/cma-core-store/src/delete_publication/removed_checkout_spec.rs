// The exact evidence that a removed checkout came from the first startup of its Agent.

verus! {

pub open spec fn removed_same_text(stored: Option<&str>, expected: &str) -> bool {
    stored matches Some(value) && value@ == expected@
}

pub open spec fn removed_checkout_stage(
    now: &RemovedCheckout<'_>,
    stage: &CheckoutStage<'_>,
    branch: &str,
) -> bool {
    &&& stage.branch@ == branch@
    &&& stage.base_commit@ == now.base_commit@ || (stage.status is Creating && stage.base_commit@.len() == 0)
    &&& (exists |same: bool|
        #[trigger] crate::delete_publication::checkout::offline_checkout_identity_rule(stage.identity, now.identity, same)
        && same)
}

pub open spec fn removed_checkout_opened_rule(
    now: &RemovedCheckout<'_>,
    receipt: &StartupReceipt<'_>,
    process: &OpenedProcess<'_>,
    entry: &OpeningEntry<'_>,
    creating: &CheckoutStage<'_>,
    ready: &CheckoutStage<'_>,
    proved: bool,
) -> bool {
    let same_agent = process.agent@ == now.agent@ && entry.agent@ == now.agent@
        && removed_same_text(receipt.created_at, now.created_at);
    let same_effect = {
        &&& receipt.operation@ == now.operation@
        &&& process.key@ == now.key@
        &&& receipt.fence == Some(receipt.provenance_fence)
        &&& removed_same_text(receipt.request, process.request)
        &&& (receipt.kept_open matches Some(kept_open) ==> kept_open)
    };
    let same_conversation = entry.opened matches Some(opened)
        && opened.0@ == process.conversation@ && opened.1 == process.generation;
    let same_place = {
        &&& now.branch@ == now.opened_branch@
        &&& process.path@ == now.identity.path@
        &&& process.branch@ == now.branch@
        &&& process.base_commit@ == now.base_commit@
    };
    let stages = {
        &&& creating.status is Creating
        &&& ready.status is Ready
        &&& removed_checkout_stage(now, creating, now.original_branch)
        &&& removed_checkout_stage(now, ready, now.opened_branch)
    };
    proved <==> same_agent && same_effect && same_conversation && same_place && stages
}

pub open spec fn removed_checkout_provenance_result(
    observed: RemovedCheckoutProvenance,
    sandbox: &str,
    workspace: &str,
    home: &str,
    result: bool,
) -> bool {
    let scope = observed.origin_fence == 1 && observed.generation > 0 && observed.boot@.len() > 0
        && observed.sandbox@ == sandbox@
        && (observed.workspace matches Some(retained) && retained@ == workspace@);
    let same_home = observed.home@ == home@;
    &&& (scope && same_home ==> result)
    &&& (result ==> scope && same_home)
}

pub open spec fn removed_checkout_identity_result(
    observation: RemovedCheckoutIdentity,
    result: RemovedCheckoutIdentityAction,
) -> bool {
    let exact = (observation.slot_number matches Some(number) && number > 0)
        && observation.path@ == observation.expected_path@;
    let unmaterialized = observation.key is None && !observation.runtime_attachment
        && observation.branch@ == observation.original_branch@;
    let materialized = observation.key matches Some((bytes, _))
        && bytes@.len() == 64
        && (forall |i: int| 0 <= i < bytes@.len() ==> crate::rules::lower_hex_digit(bytes@[i]))
        && observation.base_commit@.len() > 0
        && (observation.workspace_commit matches Some(commit) && commit@ == observation.base_commit@);
    &&& (result is VerifyNoOpen <==> exact && unmaterialized)
    &&& (result is ReadStartup <==> exact && materialized)
    &&& (result is Refuse <==> !exact || !(unmaterialized || materialized))
    &&& (result matches RemovedCheckoutIdentityAction::ReadStartup(key) ==>
        observation.key matches Some((_, retained)) && key@ == retained@)
}

pub open spec fn removed_checkout_startup_read_result(
    startup_operation: &str,
    expected_key: &str,
    observed_key: &str,
    ready_field: bool,
    result: RemovedCheckoutStartupRead,
) -> bool {
    let original = startup_operation@.len() > 0 && expected_key@ == observed_key@;
    &&& (result is Refuse <==> !original)
    &&& (result is ReadyReceipt <==> original && ready_field)
    &&& (result is PendingOpen <==> original && !ready_field)
}

pub open spec fn pending_removed_checkout_result(
    observed: PendingCheckoutIdentity,
    expected: PendingCheckoutIdentity,
    branch: &str,
    original_branch: &str,
    opened_branch: &str,
    receipt: Option<(&str, &str)>,
    result: PendingCheckoutAction,
) -> bool {
    let current = observed.effect@ == expected.effect@ && observed.agent@ == expected.agent@
        && observed.workspace@ == expected.workspace@ && observed.worktree@ == expected.worktree@
        && observed.commit@ == expected.commit@
        && (branch@ == original_branch@ || branch@ == opened_branch@);
    let stored = receipt matches Some((effect, _)) && effect@ == expected.effect@;
    &&& (result is ReadProvenance <==> current && receipt is None)
    &&& (result is VerifyStoredDigest <==> current && stored)
    &&& (result is Refuse <==> !current || !(receipt is None || stored))
    &&& (result matches PendingCheckoutAction::VerifyStoredDigest(digest) ==>
        receipt matches Some((_, retained)) && digest@ == retained@)
}

}
