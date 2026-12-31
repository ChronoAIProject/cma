verus! {

pub open spec fn delete_predecessor_result(
    revision: u64,
    expected_revision: u64,
    status: &str,
    has_turn: bool,
    has_stop: bool,
    agent: &str,
    worktree_agent: Option<&str>,
    qualified: bool,
) -> bool {
    let quiescent = !(has_turn || has_stop);
    let current = (status@, revision) == ("deleting"@, expected_revision);
    let owns_checkout = worktree_agent matches Some(bound) && bound@ == agent@;
    qualified == (quiescent && current && owns_checkout)
}

pub open spec fn delete_purge_result(
    authority: PurgeAuthority,
    request: PurgeRequest,
    receipt: PurgeReceipt,
    qualified: bool,
) -> bool {
    let operation = (authority.write_fence, authority.operation@, authority.agent@);
    let request_matches = (request.fence, request.operation@, request.slot@) == operation;
    let receipt_matches = (receipt.fence, receipt.operation@, receipt.slot@) == operation;
    let checkout_matches = request.checkout matches Some(checkout)
        && (checkout.workspace@, checkout.worktree@)
            == (authority.checkout.workspace@, authority.checkout.worktree@);
    let scope_matches = request.provenance matches Some(provenance)
        && provenance.origin_fence == authority.origin_fence
        && (provenance.workspace matches Some(workspace) && workspace@ == authority.workspace@)
        && provenance.sandbox@ == authority.sandbox@
        && authority.generation == Some(provenance.generation)
        && (authority.boot matches Some(boot) && boot@ == provenance.boot@)
        && (authority.home matches Some(home) && home@ == provenance.home@);
    qualified == (request_matches && receipt_matches && checkout_matches && scope_matches
        && authority.sandbox_status@ == "active"@)
}

}
