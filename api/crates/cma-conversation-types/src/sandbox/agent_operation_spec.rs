verus! {

pub open spec fn approval_label(kind: AgentApprovalDecision, label: &str) -> bool {
    &&& (kind is Allow) ==> label@ == "allow"@
    &&& (kind is Deny) ==> label@ == "deny"@
    &&& (kind is Abort) ==> label@ == "abort"@
}

pub open spec fn operation_kind_tag(kind: AgentOperationKind, tag: &str) -> bool {
    &&& (kind is SendMessage) ==> tag@ == "send_message"@
    &&& (kind is Steer) ==> tag@ == "steer"@
    &&& (kind is Interrupt) ==> tag@ == "interrupt"@
    &&& (kind is AnswerApproval) ==> tag@ == "answer_approval"@
    &&& (kind is UpdateSettings) ==> tag@ == "update_settings"@
    &&& (kind is RefreshContext) ==> tag@ == "refresh_context"@
}

}
