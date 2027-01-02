verus! {

pub open spec fn operation_equal(left: Option<(String, u64)>, right: Option<(String, u64)>) -> bool {
    match (left, right) {
        (Some((left_id, left_fence)), Some((right_id, right_fence))) =>
            left_id@ == right_id@ && left_fence == right_fence,
        (None, None) => true,
        _ => false,
    }
}

pub open spec fn source_equal(left: &UsageCheckpointAuthority, right: &UsageCheckpointAuthority) -> bool {
    left.sandbox_id@ == right.sandbox_id@ && left.owner@ == right.owner@
        && left.created_at@ == right.created_at@ && left.retired == right.retired
        && left.generation == right.generation && operation_equal(left.operation, right.operation)
}

pub open spec fn checkpoint_authority_rule(
    captured: Option<&UsageCheckpointAuthority>,
    current: Option<&UsageCheckpointAuthority>,
    plan: CheckpointAuthorityPlan,
) -> bool {
    let changed = match (captured, current) {
        (Some(before), Some(after)) => !source_equal(before, after),
        (Some(_), None) => true,
        (None, _) => false,
    };
    match plan {
        CheckpointAuthorityPlan::Unchanged => captured is None && current is None,
        CheckpointAuthorityPlan::Superseded => changed,
        CheckpointAuthorityPlan::ObserveUnfenced =>
            !changed && (current matches Some(current) && (current.retired || current.generation is None)),
        CheckpointAuthorityPlan::FenceGeneration(generation) =>
            !changed && (current matches Some(current) && !current.retired && current.generation == Some(generation)),
    }
}

}
