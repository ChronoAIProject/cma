mod create_publication_cases {
    use cma_operation_runner::fenced_timeout::RollbackCause;
    use cma_sandbox_domain::{lease::OpExecPhase, status::SandboxStatus};
    use layer2_core::sandbox::store::create_publication_rules::{
        create_failure_description, create_success_revision,
    };
    use vstd::prelude::*;

    verus! {

    pub fn check_create_success_revision(
        sandbox: &str, target: &str, status: SandboxStatus, phase: OpExecPhase,
        generation: u64, revision: u64,
    ) {
        let found = create_success_revision(sandbox, target, status, phase, generation, revision);
        assert((found is Some) <==> sandbox@ == target@ && status is Provisioning && phase is Executing && generation == 1 && revision < u64::MAX); // checks create_success_revision_result with create_publication_cases::check_create_success_revision in only_the_exact_executing_create_advances_the_parent
        if let Some(next) = found {
            assert(next as int == revision as int + 1);
        }
        let last = create_success_revision("s", "s", SandboxStatus::Provisioning, OpExecPhase::Executing, 1, u64::MAX - 1);
        assert(last == Some(u64::MAX));
        let overflow = create_success_revision("s", "s", SandboxStatus::Provisioning, OpExecPhase::Executing, 1, u64::MAX);
        assert(overflow is None);
        let rollback = create_success_revision("s", "s", SandboxStatus::Provisioning, OpExecPhase::FencingRollback, 1, 7);
        assert(rollback is None);
    }

    pub fn check_create_failure_description(cause: RollbackCause) {
        let (class, detail) = create_failure_description(cause);
        assert(cause is Deadline ==> class@ == "sandbox_create_timeout"@); // checks create_failure_description_result with create_publication_cases::check_create_failure_description in rollback_keeps_each_exact_create_diagnostic
        assert(cause is EffectRefused ==> class@ == "sandbox_create_refused"@);
        assert(cause is CreateCredentialExpiry ==> class@ == "terminal_security"@);
        assert(cause is CreateCredentialExpiry ==> detail@ == "The managed Sandbox credential expires within the safety margin"@);
        assert(!(cause is CreateCredentialExpiry) ==> detail@ == "Sandbox creation did not complete"@);
    }

    }
}
