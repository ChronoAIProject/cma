use cma_core_store::sandbox_transactions::revive_rollback::rules::{revive_rolls_back, spent_generation};
use cma_sandbox_domain::OpExecPhase;
use cma_operation_runner::fenced_timeout::OperationResource;
use cma_sandbox_domain::lease::MajorOpKind;
use vstd::prelude::*;

verus! {
    pub fn only_a_fenced_revive_is_rolled_back(agent: String, workspace: String) {
        let sandbox = OperationResource::Sandbox;
        let agent = OperationResource::Agent(agent);
        let workspace = OperationResource::Workspace(workspace);
        let own = revive_rolls_back(&sandbox, MajorOpKind::ReviveSandbox, OpExecPhase::FencingRollback);
        let child = revive_rolls_back(&agent, MajorOpKind::ReviveSandbox, OpExecPhase::FencingRollback);
        let part = revive_rolls_back(&workspace, MajorOpKind::ReviveSandbox, OpExecPhase::FencingRollback);
        let pause = revive_rolls_back(&sandbox, MajorOpKind::PauseSandbox, OpExecPhase::FencingRollback);
        let running = revive_rolls_back(&sandbox, MajorOpKind::ReviveSandbox, OpExecPhase::Executing);
        assert(own && !child && !part && !pause && !running); // checks revive_rolls_back_rule with revive_rollback_client::only_a_fenced_revive_is_rolled_back in revive_rollback::only_a_fenced_revive_is_rolled_back
    }

    pub fn an_issued_credential_spends_its_generation<T>(target: &T, generation: u64) {
        let spent = spent_generation(Some(target), generation);
        let unspent = spent_generation(None::<&T>, generation);
        assert(spent == Some(generation) && unspent is None); // checks spent_generation_rule with revive_rollback_client::an_issued_credential_spends_its_generation in revive_rollback::an_issued_credential_spends_its_generation
    }
}
