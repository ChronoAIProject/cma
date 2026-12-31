use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn observed_operation_rule(
    needed: OperationEvidence, prompt: bool, interruption: bool, stage: DeliveryStage, observes: bool,
) -> bool {
    let settled = stage is Observed || stage is NotWritten || stage is RuntimeLost;
    let shown = (needed is Prompt && prompt) || (needed is Interruption && interruption);
    observes <==> !settled && shown
}

pub open spec fn observed_first_message_rule(stage: FirstMessageStage, prompt: bool, observes: bool) -> bool {
    let known = stage is Queued || stage is Observed || stage is Completed || stage is Failed;
    observes <==> !known && prompt
}

pub open spec fn settled_first_message_rule(stage: FirstMessageStage, settles: bool) -> bool {
    !settles <==> stage is Queued || stage is Completed || stage is Failed
}

pub open spec fn dispatch_match_rule(matches: Seq<usize>, found: DispatchMatch) -> bool {
    match found {
        DispatchMatch::None => matches.len() == 0,
        DispatchMatch::One(index) => matches.len() == 1 && matches[0] == index,
        DispatchMatch::Ambiguous => matches.len() > 1,
    }
}

pub open spec fn failure_class_rule(class: &str, valid: bool) -> bool {
    valid <==> class.spec_bytes().len() <= 128
        && exists |i: int| 0 <= i < class@.len() && !(#[trigger] class@[i]).is_whitespace()
}

pub open spec fn cut_tool_text_rule(held: usize, added: usize, limit: usize, cut: bool) -> bool {
    limit < usize::MAX ==> (cut <==> held + added > limit)
}

pub open spec fn approval_position_rule(ends: Seq<bool>, position: usize) -> bool {
    &&& position <= ends.len()
    &&& forall |i: int| 0 <= i < position ==> !#[trigger] ends[i]
    &&& position < ends.len() ==> ends[position as int]
}

pub open spec fn conversation_source_rule(source: ConversationSource, current: bool) -> bool {
    let moved = !source.same_sandbox || !source.same_workspace || !source.same_worktrees;
    !current <==> moved || !source.same_agent || !source.same_owner
}

}
