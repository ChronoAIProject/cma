verus! {

pub open spec fn refusal_owner_named_rule(
    owner_agent: &str, refused_agent: &str, epoch: u64, named: bool,
) -> bool {
    named == (owner_agent@ == refused_agent@ && epoch != 0)
}

pub open spec fn refusal_owner_fence_rule(
    records_owners: bool, named: Option<bool>, fence: RefusalOwnerFence,
) -> bool {
    &&& (fence is Fence) == (records_owners && named == Some(true))
    &&& (fence is Unowned) == (!records_owners && named is None)
}

pub open spec fn refused_agent_unchanged_rule(
    stored_sandbox: &str, sandbox: &str, stored_revision: u64, revision: u64,
    unchanged: bool,
) -> bool {
    unchanged == (stored_sandbox@ == sandbox@ && stored_revision == revision)
}

} // verus!
