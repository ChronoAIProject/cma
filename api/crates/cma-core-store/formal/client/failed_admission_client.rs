use cma_core_store::sandbox_storage::failed_admission::rules::*;
use cma_sandbox_domain::status::SandboxStatus;
use vstd::prelude::*;

verus! {
    pub fn linked_failed_admission_history(sandbox: &str) {
        let query = failed_admission_history(sandbox);
        let named = failed_admission_history("sbx_fixture");
        let ghost exact = query.sandbox@ == sandbox@ && named.sandbox@ == "sbx_fixture"@
            && query.sequence_order == -1 && query.limit == 3
            && query.boundaries@[2]@ == "revived"@ && query.boundaries@[3]@ != "running"@;
        assert(exact); // checks failed_admission_history_rule with failed_admission_client::linked_failed_admission_history in failed_admission::failed_admission_reads_the_latest_three_boundaries
    }

    pub fn linked_applied_admission_receipt(sandbox: &str, at: &str) {
        let pause = applied_admission_receipt(sandbox, SandboxStatus::Pausing, at);
        let revive = applied_admission_receipt(sandbox, SandboxStatus::Reviving, at);
        let retire = applied_admission_receipt(sandbox, SandboxStatus::Retiring, at);
        let rotate = applied_admission_receipt("sbx_fixture", SandboxStatus::Rotating, "now");
        let ghost exact =
            (&pause matches Some(row) && row.sandbox@ == sandbox@ && row.at@ == at@
                && row.command@ == "pause"@ && row.limit == 2)
            && (&revive matches Some(row) && row.command@ == "revive"@)
            && (&retire matches Some(row) && row.command@ == "retire"@)
            && (rotate is None);
        assert(exact); // checks applied_admission_receipt_rule with failed_admission_client::linked_applied_admission_receipt in failed_admission::applied_receipt_is_bound_to_its_sandbox_command_and_time
    }
}
