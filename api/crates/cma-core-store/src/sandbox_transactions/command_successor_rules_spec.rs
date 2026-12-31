verus! {

pub open spec fn lost_revive_placement_rule(
    current_revision: u64, owner: &str, scope_revision: u64, member: &str,
    shards: Seq<u16>, shard: u16, accepted: bool,
) -> bool {
    accepted == (current_revision == scope_revision && member@ == owner@
        && exists|i: int| 0 <= i < shards.len() && #[trigger] shards[i] == shard)
}

pub open spec fn lifecycle_admission_action_rule(kind: MajorOpKind, action: &str) -> bool {
    &&& (kind is PauseSandbox) ==> (action@ == "pause.admit"@)
    &&& !(kind is PauseSandbox) ==> (action@ == "revive.admit"@)
}

} // verus!
