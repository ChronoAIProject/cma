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

pub open spec fn successor_name_rule<'a, 'b, C>(
    owner: Option<(u64, &'a str)>, authority: SuccessorAuthority<'b, C>, shard: u16, kind: MajorOpKind,
    revision: u64, named: Result<(&'a str, OperationName<C>), SuccessorRefusal>,
) -> bool {
    let placed = match authority {
        SuccessorAuthority::LostRevive { revision: scope, member, shards } =>
            lost_revive_placement_rule((owner->0).0, (owner->0).1, scope, member, shards@, shard, true),
        _ => true,
    };
    match named {
        Err(SuccessorRefusal::Unplaced) => owner is None,
        Err(SuccessorRefusal::Conflict) => owner is Some && authority is LostRevive
            && (!placed || revision == u64::MAX),
        Ok((member, name)) => {
            &&& owner is Some && member == (owner->0).1 && placed
            &&& match authority {
                SuccessorAuthority::Command => name matches OperationName::Admission(action)
                    && lifecycle_admission_action_rule(kind, action),
                SuccessorAuthority::Control(command) => name == OperationName::Control(command),
                SuccessorAuthority::LostRevive { .. } => name matches OperationName::Loss(next)
                    && next == revision + 1,
            }
        },
    }
}

} // verus!
