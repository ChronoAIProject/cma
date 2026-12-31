verus! {

pub open spec fn child_parent_step_rule(status: SandboxStatus, step: ParentStep) -> bool {
    step is Revive <==> status is Paused
}

pub open spec fn child_revival_epoch_rule(stored: StoredEpoch, epoch: Option<u64>) -> bool {
    match stored {
        StoredEpoch::Absent => epoch == Some(0u64),
        StoredEpoch::Number(number) if number > 0 => epoch matches Some(epoch) && epoch as int == number as int,
        _ => epoch is None,
    }
}

}
