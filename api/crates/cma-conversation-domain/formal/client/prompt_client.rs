use cma_conversation_domain::prompt_progress::{
    approval_position, conversation_source_is_current, output_observes_first_message, output_observes_operation,
    queued_dispatch_match, tool_text_is_cut, turn_settles_first_message, valid_failure_class, ConversationSource,
    DispatchMatch, FirstMessageStage, OperationEvidence,
};

verus! {

pub fn check_observed_operation() {
    let prompt = output_observes_operation(OperationEvidence::Prompt, true, false, DeliveryStage::Fenced);
    let stopped = output_observes_operation(OperationEvidence::Interruption, false, true, DeliveryStage::Written);
    let other = output_observes_operation(OperationEvidence::Interruption, true, false, DeliveryStage::Written);
    let settings = output_observes_operation(OperationEvidence::Unseen, true, true, DeliveryStage::Written);
    let known = output_observes_operation(OperationEvidence::Prompt, true, true, DeliveryStage::Observed);
    assert(prompt && stopped && !other && !settings && !known); // checks observed_operation_rule with check_observed_operation in prompt_progress::output_proves_only_its_own_operation
}

pub fn check_observed_first_message() {
    let written = output_observes_first_message(FirstMessageStage::Written, true);
    let silent = output_observes_first_message(FirstMessageStage::Written, false);
    let queued = output_observes_first_message(FirstMessageStage::Queued, true);
    let known = output_observes_first_message(FirstMessageStage::Observed, true);
    assert(written && !silent && !queued && !known); // checks observed_first_message_rule with check_observed_first_message in prompt_progress::a_first_message_is_observed_once
}

pub fn check_settled_first_message() {
    let observed = turn_settles_first_message(FirstMessageStage::Observed);
    let uncertain = turn_settles_first_message(FirstMessageStage::Uncertain);
    let queued = turn_settles_first_message(FirstMessageStage::Queued);
    let failed = turn_settles_first_message(FirstMessageStage::Failed);
    assert(observed && uncertain && !queued && !failed); // checks settled_first_message_rule with check_settled_first_message in prompt_progress::a_turn_end_settles_a_dispatched_message
}

pub fn check_dispatch_match() {
    let nothing: [usize; 0] = [];
    let single = [3usize];
    let double = [3usize, 5];
    let none = queued_dispatch_match(&nothing);
    let one = queued_dispatch_match(&single);
    let two = queued_dispatch_match(&double);
    assert(single@[0] == 3 && none is None && one == DispatchMatch::One(3) && two is Ambiguous); // checks dispatch_match_rule with check_dispatch_match in prompt_progress::one_operation_dispatches_one_message
}

pub fn check_failure_class() {
    let named = valid_failure_class(" a");
    let blank = valid_failure_class(" ");
    proof {
        reveal_strlit(" a");
        reveal_strlit(" ");
        assert(" a"@ =~= seq![' ', 'a']);
        assert(" "@ =~= seq![' ']);
        assert(!'a'.is_whitespace() && ' '.is_whitespace());
        reveal_with_fuel(vstd::utf8::encode_utf8, 4);
        assert(" a".spec_bytes().len() == 2);
        assert(!(" a"@[1]).is_whitespace());
    }
    assert(named && !blank); // checks failure_class_rule with check_failure_class in prompt_progress::a_failure_class_is_visible_and_short
}

pub fn check_cut_tool_text() {
    let fits = tool_text_is_cut(3, 1, 4);
    let over = tool_text_is_cut(4, 1, 4);
    assert(!fits && over); // checks cut_tool_text_rule with check_cut_tool_text in prompt_progress::tool_output_is_cut_after_the_limit
}

pub fn check_approval_position() {
    let ended = [false, true, true];
    let open = [false, false];
    let before = approval_position(&ended);
    let last = approval_position(&open);
    assert(!ended@[0] && ended@[1] && !open@[0] && !open@[1] && before == 1 && last == 2); // checks approval_position_rule with check_approval_position in prompt_progress::approvals_resolve_before_the_turn_ends
}

pub fn check_conversation_source() {
    let same = ConversationSource { same_agent: true, same_sandbox: true, same_workspace: true, same_worktrees: true, same_owner: true };
    let current = conversation_source_is_current(same);
    let agent = conversation_source_is_current(ConversationSource { same_agent: false, ..same });
    let sandbox = conversation_source_is_current(ConversationSource { same_sandbox: false, ..same });
    let workspace = conversation_source_is_current(ConversationSource { same_workspace: false, ..same });
    let worktree = conversation_source_is_current(ConversationSource { same_worktrees: false, ..same });
    let owner = conversation_source_is_current(ConversationSource { same_owner: false, ..same });
    assert(current && !agent && !sandbox && !workspace && !worktree && !owner); // checks conversation_source_rule with check_conversation_source in prompt_progress::a_moved_agent_releases_no_read
}

}
