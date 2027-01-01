use cma_sandbox_contract::runtime_request_audit::workspace_removal_audit;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn check_workspace_removal_audit() {
    let absent = workspace_removal_audit(None, "sandbox");
    let removal = workspace_removal_audit(Some(("workspace", "remove")), "sandbox");
    let ghost exact = removal.is_some()
        && removal.unwrap().workspace_id@ == "workspace"@
        && removal.unwrap().sandbox_id@ == "sandbox"@
        && removal.unwrap().rt_op_id@ == "remove"@;
    assert(absent.is_none() && exact); // checks workspace_removal_audit_rule with runtime_request_audit_client::check_workspace_removal_audit in boundary::wire_port::dispatch_emits_only_selected_removal_and_preserves_original_ids
}

}
