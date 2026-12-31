verus! {

pub open spec fn private_prefix_notice_rule(class: &str, detail: &str, available: bool) -> bool {
    available == (class@ == "agent_log_capacity_exceeded"@
        && detail@ == "This Agent cannot continue because its conversation history is full. Some partial output could not be saved in the conversation history. It is retained privately; contact support to recover it through an operator export."@)
}

}
