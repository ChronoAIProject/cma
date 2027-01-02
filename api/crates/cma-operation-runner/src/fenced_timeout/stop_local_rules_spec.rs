verus! {

pub open spec fn local_stop_result(input: LocalStop<'_>, result: bool) -> bool {
    let reserved = (input.agent_origin, input.sandbox_origin) matches (Some(a), Some(b)) && a@ == b@;
    let bootstrap = input.sandbox_status@ == "provisioning"@ || input.sandbox_status@ == "active"@;
    let unopened = input.worktree_status@ == "failed"@ || input.worktree_status@ == "creating"@;
    let profile = input.reserved_profile matches Some((id, revision))
        && id@ == input.workspace_profile.0@ && revision == input.workspace_profile.1;
    let empty = input.receipts == Some(0) && input.cleanup_debt == Some(0)
        && (forall |i: int| 0 <= i < 11 ==> !#[trigger] input.runtime_evidence@[i])
        && (forall |i: int| 0 <= i < 10 ==> !#[trigger] input.journal_markers@[i]);
    result <==> reserved && bootstrap && unopened && profile && empty
}

}
