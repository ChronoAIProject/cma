verus! {

pub open spec fn approval_label(kind: AgentApprovalDecision, label: &str) -> bool {
    &&& (kind is Allow) ==> label@ == "allow"@
    &&& (kind is Deny) ==> label@ == "deny"@
    &&& (kind is Abort) ==> label@ == "abort"@
}

pub open spec fn operation_wire_tag(kind: AgentOperationKind, result: &str) -> bool {
    let expected = match kind {
        AgentOperationKind::SendMessage => "send_message",
        AgentOperationKind::Steer => "steer",
        AgentOperationKind::Interrupt => "interrupt",
        AgentOperationKind::AnswerApproval => "answer_approval",
        AgentOperationKind::UpdateSettings => "update_settings",
        AgentOperationKind::RefreshContext => "refresh_context",
    };
    result@ == expected@
}

}
