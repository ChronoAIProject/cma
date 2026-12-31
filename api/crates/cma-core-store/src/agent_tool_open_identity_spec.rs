verus! {

pub open spec fn tool_open_initial_rule(
    incarnation: Option<u64>, status: AgentStatus, operation: Option<MajorOpKind>, valid: bool,
) -> bool {
    valid == (incarnation == Some(1u64) && !(status is Restarting)
        && !(operation matches Some(kind) && kind is RestartAgent))
}

pub open spec fn tool_open_conversation_rule(
    requested: Option<&str>, observed: Option<&str>, valid: bool,
) -> bool {
    valid == match (requested, observed) {
        (None, _) => true,
        (Some(requested), Some(observed)) => requested@ == observed@,
        _ => false,
    }
}

pub open spec fn tool_open_generation_rule(agent: Option<u64>, sandbox: Option<u64>, valid: bool) -> bool {
    valid == (agent matches Some(value) && sandbox == Some(value))
}

pub open spec fn tool_open_read_rule(status: AgentStatus, route: ToolOpenRead) -> bool {
    let pending = status is Starting || status is Restarting;
    let published = status is Ready || status is Working || status is WaitingApproval;
    match route {
        ToolOpenRead::Pending => pending,
        ToolOpenRead::Published => published,
        ToolOpenRead::Absent => !pending && !published,
    }
}

pub open spec fn tool_open_published_row_rule(
    status: AgentStatus, reuse_cleanup: bool, history_seal: bool, valid: bool,
) -> bool {
    valid == (!reuse_cleanup && !history_seal && (status is Ready || status is Working || status is WaitingApproval))
}

pub open spec fn tool_open_settlement_rule(
    settled: OpenSettlement, operation: &str, fence: u64, revision: u64, valid: bool,
) -> bool {
    valid == match (settled.operation, settled.fence, settled.generation) {
        (Some(observed_operation), Some(observed_fence), Some(generation)) =>
            observed_operation@ == operation@ && observed_fence == fence && generation <= revision,
        _ => false,
    }
}

pub open spec fn tool_open_workspace_rule(retained: Option<&str>, observed: Option<&str>, valid: bool) -> bool {
    valid == (retained matches Some(expected) && observed matches Some(actual) && actual@ == expected@)
}

pub open spec fn tool_open_origin_rule(origin: u64, write: u64, valid: bool) -> bool {
    valid == (0 < origin && origin <= write)
}

pub open spec fn tool_open_restart_reply_rule(
    observed: RestartOpenReply, expected: RestartOpenReply, valid: bool,
) -> bool {
    let expected_identity = (expected.fence, expected.effect@, expected.agent@);
    let actual_identity = (observed.fence, observed.effect@, observed.agent@);
    let conversation_matches = match (observed.conversation, expected.conversation) {
        (Some(reopened), Some(requested)) => reopened@ == requested@,
        _ => false,
    };
    valid == (actual_identity == expected_identity && conversation_matches)
}

}
