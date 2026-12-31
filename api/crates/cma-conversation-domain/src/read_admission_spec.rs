verus! {

pub open spec fn agent_reader_rule(held: ReaderCapabilities, admitted: bool) -> bool {
    !admitted <==> !held.own_sandboxes && !held.binding_conversations && !held.read_all && !held.control_any
}

pub open spec fn visible_event_rule(scope: EventScope, audience: ResponseAudience, visible: bool) -> bool {
    let hidden = scope is Internal || (scope is Owner && !(audience is Personal))
        || (scope is Tools && audience is Shared);
    !visible <==> hidden
}

pub open spec fn approval_answer_rule(sender: ApprovalSender, retained: bool, answer: ApprovalAnswer) -> bool {
    &&& answer is Accept <==> sender is Person || (sender is Unnamed && retained)
    &&& answer is CheckKey <==> sender is KnownKey
}

pub open spec fn held_lineage_rule(held: HeldLineage, current: bool) -> bool {
    !current <==> !held.same_worktree || !held.same_workspace || !held.same_sandbox || !held.same_agent
}

pub open spec fn page_source_rule(through: Option<u64>, head: u64, source: PageSource) -> bool {
    match source {
        PageSource::Refuse => through is Some && head < through->Some_0,
        PageSource::Earlier(position) => through == Some(position) && position < head,
        PageSource::Current => through is None || through == Some(head),
    }
}

}
