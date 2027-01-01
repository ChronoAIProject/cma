verus! {

pub open spec fn binding_fence_rule(matched: u64, same: Option<bool>, fence: BindingFence) -> bool {
    match fence {
        BindingFence::Changed => matched != 1,
        BindingFence::Counted => matched == 1 && same is None,
        BindingFence::OtherIdentity => matched == 1 && same == Some(false),
        BindingFence::Held => matched == 1 && same == Some(true),
    }
}

pub open spec fn binding_sandbox_removed_rule(row: Option<RemovedSandbox<'_>>, removed: bool) -> bool {
    removed == match row {
        None => true,
        Some(row) => row.sandboxes.0@ == row.sandboxes.1@
            && row.owners.0@ == row.owners.1@
            && row.status is Retired,
    }
}

pub open spec fn rotated_runtime(sandbox: RotatedSandbox) -> Option<u64> {
    if sandbox.status is Active {
        match sandbox.live {
            Some(generation) => if generation > 0 { Some(generation) } else { None },
            None => None,
        }
    } else if sandbox.status is Paused {
        Some(sandbox.retained)
    } else {
        None
    }
}

pub open spec fn rotation_generation_rule(sandbox: RotatedSandbox, answer: RotationGeneration) -> bool {
    let readable = sandbox.stored is Some && sandbox.stored->0 >= 0;
    match answer {
        RotationGeneration::Refused => rotated_runtime(sandbox) is None,
        RotationGeneration::Unreadable => rotated_runtime(sandbox) is Some && !readable,
        RotationGeneration::Inconsistent => rotated_runtime(sandbox) is Some && readable
            && sandbox.stored->0 as int != rotated_runtime(sandbox)->0 as int,
        RotationGeneration::Captured(generation) => rotated_runtime(sandbox) == Some(generation) && readable
            && sandbox.stored->0 as int == generation as int,
    }
}

pub open spec fn rotation_written_rule(sandbox: TransitionOutcome, binding: Option<u64>, stands: bool) -> bool {
    stands == (sandbox is Applied && (binding is None || binding == Some(1u64)))
}

pub open spec fn binding_commit_confirmed_rule<E>(outcome: &CommitResolution<E>, confirmed: bool) -> bool {
    confirmed <==> outcome is Committed
}

}
