verus! {

pub open spec fn ready_open_rule(proof: ProvedOpen<'_>, asked: AskedOpen<'_>, proved: bool) -> bool {
    proved <==> {
        &&& asked.kind is StartAgent && asked.phase is Executing
        &&& proof.agent@ == asked.agent@ && proof.effect@ == asked.effect@
        &&& proof.fence == asked.fence
        &&& proof.generation as int == match asked.generation { Some(before) => before + 1, None => 1 }
    }
}

pub open spec fn ready_tree_rule(
    tree: CheckedOut<'_>, path: &str, branch: &str, resolved: Option<&str>, stored: &str, proved: bool,
) -> bool {
    proved <==> {
        &&& tree.path@ == path@ && tree.branch@ == branch@
        &&& (resolved matches Some(resolved) && tree.base@ == resolved@)
        &&& stored@ == ""@ || stored@ == tree.base@
    }
}

pub open spec fn ready_proof_rule(
    proof: &ProvedOpen<'_>, asked: &AskedOpen<'_>, digest: bool, named: bool, tree: &CheckedOut<'_>, expected: &ExpectedTree<'_>, proved: bool,
) -> bool {
    proved <==> {
        &&& ready_open_rule(*proof, *asked, true)
        &&& digest && named
        &&& ready_tree_rule(*tree, expected.path, expected.branch, expected.resolved, expected.stored, true)
    }
}

pub open spec fn ready_request_rule(
    provenance: bool, stored: OpenRequest<'_>, expected: OpenRequest<'_>, proved: bool,
) -> bool {
    proved <==> {
        &&& provenance
        &&& stored.operation@ == expected.operation@ && stored.agent@ == expected.agent@
        &&& stored.workspace@ == expected.workspace@ && stored.worktree@ == expected.worktree@
        &&& stored.base@ == expected.base@ && stored.digest@ == expected.digest@
    }
}

pub open spec fn ready_time_rule(changed: Option<u64>, now: Option<u64>, later: bool) -> bool {
    later <==> (changed matches Some(changed) && (now matches Some(now) ==> changed > now))
}

pub open spec fn ready_fence_rule(check: FenceCheck, refused: Option<ReadyAnswer>) -> bool {
    match check {
        FenceCheck::Current => refused is None,
        FenceCheck::StaleFence => refused == Some(ReadyAnswer::StaleFence),
        FenceCheck::Superseded => refused == Some(ReadyAnswer::Superseded),
    }
}

pub open spec fn ready_write_rule(outcome: TransitionOutcome, refused: Option<ReadyAnswer>) -> bool {
    match outcome {
        TransitionOutcome::Applied => refused is None,
        TransitionOutcome::StaleFence => refused == Some(ReadyAnswer::StaleFence),
        TransitionOutcome::Superseded => refused == Some(ReadyAnswer::Superseded),
    }
}

pub open spec fn ready_end_rule(released: TransitionOutcome, answer: ReadyAnswer) -> bool {
    if released is Applied { answer is Committed } else { answer is Superseded }
}

}
