// The exact evidence that a removed checkout came from the first startup of its Agent.

verus! {

pub open spec fn removed_same_text(stored: Option<&str>, expected: &str) -> bool {
    stored matches Some(value) && value@ == expected@
}

pub open spec fn removed_checkout_stage(
    now: &RemovedCheckout<'_>,
    stage: &CheckoutStage<'_>,
    branch: &str,
    base_known: bool,
) -> bool {
    &&& stage.branch@ == branch@
    &&& stage.base_commit@ == now.base_commit@ || (!base_known && stage.base_commit@.len() == 0)
    &&& crate::delete_publication::checkout::offline_checkout_identity_rule(stage.identity, now.identity, true)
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
        &&& receipt.kept_open != Some(false)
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
        &&& removed_checkout_stage(now, creating, now.original_branch, false)
        &&& removed_checkout_stage(now, ready, now.opened_branch, true)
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

}
