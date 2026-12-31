use cma_conversation_domain::transcript_records::{
    is_private_prefix_notice, AGENT_LOG_CAPACITY_FAILURE,
};

#[test]
fn only_the_original_capacity_notice_exposes_a_private_prefix() {
    let notice = "This Agent cannot continue because its conversation history is full. Some partial output could not be saved in the conversation history. It is retained privately; contact support to recover it through an operator export.";
    assert!(is_private_prefix_notice(AGENT_LOG_CAPACITY_FAILURE, notice));
    assert!(!is_private_prefix_notice("agent_turn_failed", notice));
    assert!(!is_private_prefix_notice(
        AGENT_LOG_CAPACITY_FAILURE,
        "history is full"
    ));
    assert!(!is_private_prefix_notice(
        AGENT_LOG_CAPACITY_FAILURE,
        &format!("{notice} ")
    ));
}
