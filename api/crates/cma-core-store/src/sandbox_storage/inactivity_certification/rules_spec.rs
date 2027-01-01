verus! {

pub open spec fn certification_action_rule<T>(
    evidence: Evidence<T>, seen: Progress, action: CertificationAction<T>,
) -> bool {
    &&& (action is ByteLimit) <==> evidence is ByteLimit
    &&& (action is AggregateBytes) <==> evidence is AggregateBytes
    &&& (action is Head) <==> evidence is Latest
    &&& (action is Defer) <==> (evidence is Preparing || evidence is Missing)
    &&& action matches CertificationAction::Head(head) ==> evidence == Evidence::Latest(head)
    &&& action matches CertificationAction::Defer(next) ==> {
        (next is Preparing <==> evidence is Preparing || seen is Preparing)
            && (next is Missing <==> evidence is Missing && !(seen is Preparing))
    }
}

/// Complete holds for the whole list. One Agent without a proof is enough against it, wherever it stands.
pub open spec fn certification_progress_rule(agents: &[Progress], progress: Progress) -> bool {
    &&& (progress is Complete <==> forall |i: int| 0 <= i < agents@.len() ==> #[trigger] agents@[i] is Complete)
    &&& (progress is Preparing <==> exists |i: int| 0 <= i < agents@.len() && #[trigger] agents@[i] is Preparing)
}

pub open spec fn next_certification_agent_rule<T>(
    previous: Option<&T>, agent: &QuietAgent, selected: bool,
) -> bool {
    selected <==> {
        &&& previous is None
        &&& (agent.status@ == "ready"@ || agent.status@ == "paused"@)
        &&& agent.work_settled
        &&& !(agent.worker_lease || agent.stop_requested || agent.active_turn)
        &&& agent.queued_messages == 0
        &&& agent.head >= 1
    }
}

pub open spec fn certification_completion_rule<T>(
    progress: Progress, budget: T, outcome: Completion<T>,
) -> bool {
    &&& (outcome is Certified) <==> progress is Complete
    &&& (outcome is Pending) <==> progress is Preparing
    &&& (outcome is Missing) <==> progress is Missing
    &&& outcome matches Completion::Missing(reason) ==> reason == budget
}

pub open spec fn preparation_label_rule(outcome: PreparationOutcome, label: &str) -> bool {
    &&& (label@ == "progress"@) <==> outcome is Progress
    &&& (label@ == "certified"@) <==> outcome is Certified
    &&& (label@ == "byte_limit"@) <==> outcome is ByteLimit
    &&& (label@ == "refused"@) <==> outcome is Refused
    &&& (label@ == "timeout"@) <==> outcome is Timeout
}

}
