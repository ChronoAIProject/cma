use cma_sandbox_domain::status::SandboxStatus as ColdWorkspaceStatus;
use cma_sandbox_ops::worker::cold_workspace_rules::*;

verus! {
pub fn check_cold_workspace_parent_accepts_rule(status: ColdWorkspaceStatus) {
    let accepted = cold_workspace_parent_accepts(status);
    let provisioning = cold_workspace_parent_accepts(ColdWorkspaceStatus::Provisioning);
    let active = cold_workspace_parent_accepts(ColdWorkspaceStatus::Active);
    assert(provisioning && !active && (accepted <==> status == ColdWorkspaceStatus::Provisioning)); // checks cold_workspace_parent_accepts_rule with check_cold_workspace_parent_accepts_rule in bootstrap::cold_workspace_keeps_provisioning_as_the_only_parent_status
}
pub fn check_cold_workspace_receipt_field_rule(computed: Option<&str>, original: &str) {
    let accepted = cold_workspace_receipt_field(computed, original);
    let same = cold_workspace_receipt_field(Some(original), original);
    let missing = cold_workspace_receipt_field(None, original);
    assert(same && !missing && match computed { Some(value) => accepted == (value@ == original@), None => !accepted }); // checks cold_workspace_receipt_field_rule with check_cold_workspace_receipt_field_rule in bootstrap::cold_workspace_requires_exact_available_receipt_text
}
}
