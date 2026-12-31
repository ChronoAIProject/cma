use cma_sandbox_domain::revive::SandboxReviveFailureClass;
use vstd::prelude::*;

verus! {

pub fn check_revive_failure_tag() {
    use SandboxReviveFailureClass::*;
    let restore = RestoreFailed.as_str();
    let provision = ProvisioningFailed.as_str();
    let runtime = RuntimeLost.as_str();
    assert(restore@ == "restore_failed"@ && provision@ == "provisioning_failed"@ && runtime@ == "runtime_lost"@); // checks revive_failure_tag_rule with revive_failure_client::check_revive_failure_tag in revive_failure::revive_failures_keep_the_original_class_and_detail
}

pub fn check_revive_typed_failure(detail: String) {
    let ghost before = detail@;
    let failure = SandboxReviveFailureClass::RestoreFailed.with_detail(detail);
    assert(failure.class@ == "restore_failed"@ && failure.detail@ == before); // checks revive_typed_failure_rule with revive_failure_client::check_revive_typed_failure in revive_failure::revive_failures_keep_the_original_class_and_detail
}

}
