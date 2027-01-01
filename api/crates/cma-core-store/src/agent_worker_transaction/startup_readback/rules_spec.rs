verus! {

pub open spec fn ready_receipt_rule(stored: ReadyReceipt<'_>, claimed: ReadyClaim<'_>, named: bool) -> bool {
    named <==> {
        &&& (stored.operation matches Some(operation) && operation@ == claimed.operation@)
        &&& (stored.member matches Some(member) && member@ == claimed.member@)
        &&& (stored.created_at matches Some(created_at) && created_at@ == claimed.created_at@)
        &&& (stored.request matches Some(request) && request@ == claimed.request@)
        &&& match stored.fence {
            Some(fence) => fence as int == claimed.fence as int,
            None => claimed.fence > i64::MAX,
        }
    }
}

pub open spec fn ready_repeated_rule(stored: RepeatedClaim, repeated: bool) -> bool {
    repeated <==> {
        &&& stored.worktree && stored.receiver && stored.proof
        &&& stored.first_command && stored.first_command_hold
    }
}

pub open spec fn ready_serving_rule(status: AgentStatus, opened: bool, serves: bool) -> bool {
    serves <==> opened && (status is Ready || status is Working || status is WaitingApproval)
}

pub open spec fn ready_answer_rule(
    stored: &ReadyReceipt<'_>, claimed: &ReadyClaim<'_>, same_agent: bool, status: AgentStatus, opened: bool, answers: bool,
) -> bool {
    answers <==> {
        &&& ready_receipt_rule(*stored, *claimed, true)
        &&& same_agent
        &&& ready_serving_rule(status, opened, true)
    }
}

pub open spec fn ready_settled_rule(provenance: bool, attached: bool, left: OpenRequest, settled: bool) -> bool {
    settled <==> provenance && attached && !left.provenance && !left.payload && !left.skills
}

pub open spec fn ready_skills_rule(named: Option<bool>, kept: bool) -> bool {
    kept <==> named != Some(false)
}

pub open spec fn ready_publication_rule<E>(
    provenance: bool, attached: bool, left: OpenRequest, named: Option<Result<bool, E>>, kept: Result<bool, E>,
) -> bool {
    let settled = ready_settled_rule(provenance, attached, left, true);
    match kept {
        Ok(true) => settled && (named is None || named == Some(Ok::<bool, E>(true))),
        Ok(false) => !settled || named == Some(Ok::<bool, E>(false)),
        Err(error) => settled && named == Some(Err::<bool, E>(error)),
    }
}

pub open spec fn ready_worktree_rule(
    parents: bool, status: WorktreeStatus, proved: bool, stored: bool, kept: bool,
) -> bool {
    kept <==> parents && status is Ready && proved && stored
}

pub open spec fn ready_command_rule(command: bool, hold: bool, kept: bool) -> bool {
    kept <==> command && hold
}

pub open spec fn ready_event_rule(sandbox: &str, expected: &str, kind: bool, named: bool) -> bool {
    named <==> sandbox@ == expected@ && kind
}

pub open spec fn ready_head_rule(
    claimed: u64, at_claim: StoredHead, at_ready: StoredHead, head: Option<u64>,
) -> bool {
    match head {
        Some(head) => {
            ||| at_claim is Absent && at_ready is Absent && head == claimed
            ||| {
                &&& (at_claim matches StoredHead::Number(at_claim) && at_claim as int == claimed as int)
                &&& (at_ready matches StoredHead::Number(at_ready) && at_ready as int == head as int)
                &&& head >= claimed
            }
        },
        None => !(at_claim is Absent && at_ready is Absent) && match (at_claim, at_ready) {
            (StoredHead::Number(at_claim), StoredHead::Number(at_ready)) =>
                at_claim as int != claimed as int || at_ready < at_claim,
            _ => true,
        },
    }
}

pub open spec fn ready_entries_rule(same: bool, last: u64, reached_to: u64, reached: bool) -> bool {
    reached <==> same && last <= reached_to
}

}
