verus! {
pub open spec fn cold_workspace_parent_accepts_rule(status: SandboxStatus, accepted: bool) -> bool {
    accepted <==> status is Provisioning
}

pub open spec fn cold_workspace_receipt_field_rule(computed: Option<&str>, original: &str, accepted: bool) -> bool {
    accepted <==> (computed is Some && computed.unwrap()@ == original@)
}
}
