verus! {

pub open spec fn admission_replay_snapshot_rule(read: ReplayRead, result: bool) -> bool {
    result == !(read is Transaction)
}

pub open spec fn reuse_binding_rule(binding: ReuseBinding<'_>, owner: &str, creation_key: &str, result: bool) -> bool {
    result == {
        &&& binding.version == Some(1i64) || binding.version == Some(2i64)
        &&& binding.has_publication == (binding.version == Some(2i64))
        &&& binding.owner matches Some(stored) && stored@ == owner@
        &&& binding.creation_key matches Some(stored) && stored@ == creation_key@
    }
}

pub open spec fn reuse_target_rule(fingerprint: Option<&str>, requested: &str, agent: Option<&str>, result: Result<&str, BindingRefusal>) -> bool {
    let same = fingerprint matches Some(stored) && stored@ == requested@;
    match result {
        Ok(target) => same && agent == Some(target),
        Err(BindingRefusal::OtherRequest) => !same,
        Err(BindingRefusal::NoAgent) => same && agent is None,
    }
}

pub open spec fn admission_startup_proof_rule(has_command: bool, operation: Option<&str>, result: StartupProof) -> bool {
    let starts = operation matches Some(kind) && kind@ == "start_agent"@;
    match result {
        StartupProof::Witness => has_command,
        StartupProof::Refused => !has_command && starts,
        StartupProof::Unneeded => !has_command && !starts,
    }
}

pub open spec fn admission_replay_answer_rule(fact: ReplayFact<'_>, result: ReplayAnswer) -> bool {
    match fact {
        ReplayFact::Absent { bound } => result == if bound { ReplayAnswer::Damaged } else { ReplayAnswer::NoReplay },
        ReplayFact::Bound { workspace, requested, same_profile } => result == if workspace@ == requested@ && same_profile { ReplayAnswer::Existing } else { ReplayAnswer::Damaged },
        ReplayFact::Keyed { same_request } => result == if same_request { ReplayAnswer::Existing } else { ReplayAnswer::Conflict },
    }
}

pub open spec fn created_receipt_rule(stored: CreatedAgreement, result: bool) -> bool {
    result == {
        &&& stored.workspace && stored.sandbox && stored.worktree && stored.agent
        &&& stored.startup == Some((true, true))
        &&& stored.provenance && stored.initial_log && stored.worktree_event && stored.agent_event
        &&& stored.revival != Some(false)
    }
}

pub open spec fn admission_readback_rule(fact: ReadbackFact<'_>, result: ReadbackAnswer) -> bool {
    let unknown = fact is Missing || (fact matches ReadbackFact::Reused { recorded, .. } && !recorded);
    let same = match fact {
        ReadbackFact::Missing => false,
        ReadbackFact::Existing { same } => same,
        ReadbackFact::Reused { agent, worktree, same_entry, .. } => agent.0@ == agent.1@ && worktree.0@ == worktree.1@ && same_entry,
    };
    result == if unknown { ReadbackAnswer::Unresolved } else if same { ReadbackAnswer::Confirmed } else { ReadbackAnswer::Other }
}

} // verus!
