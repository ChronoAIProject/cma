verus! {

pub open spec fn epoch_ownership_rule(owned: bool, action: RetirementAccess) -> bool {
    (action is MarkOwned) == owned
}

pub open spec fn isolated_epoch_rotation_rule(
    active: Option<u64>, failed: u64, next: u64, result: Option<EpochRotation>,
) -> bool {
    &&& (result is None) == (active != Some(failed))
    &&& match result {
        None => true,
        Some(plan) => {
            &&& plan.replacement == next
            &&& plan.next as int == if next == u64::MAX { next as int } else { next as int + 1 }
        },
    }
}

}
