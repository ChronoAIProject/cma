verus! {

pub open spec fn approval_label(kind: AgentApprovalDecision, label: &str) -> bool {
    &&& (kind is Allow) ==> label@ == "allow"@
    &&& (kind is Deny) ==> label@ == "deny"@
    &&& (kind is Abort) ==> label@ == "abort"@
}

}
