use cma_runtime::install_replay_plan::*;
use cma_runtime::install_state_rules::InstallRequestView;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {
    pub fn check_install_operation_id(operation: &str) {
        proof! { reveal_strlit(""); }
        let empty = install_operation_id_allowed("");
        let result = install_operation_id_allowed(operation);
        assert(!empty && (result ==> operation.spec_bytes().len() <= 256)); // checks install_operation_id_rule with install_replay_plan_client::check_install_operation_id in install_replay_plan::installation_operation_id_contract
    }

    pub fn check_install_request_digest(stored: &[u8]) {
        let exact = install_request_digest_matches(stored, stored);
        let a: &[u8] = b"a";
        let b: &[u8] = b"bc";
        assert(a@.len() == 1 && b@.len() == 2);
        let foreign = install_request_digest_matches(a, b);
        assert(exact && !foreign); // checks install_request_digest_rule with install_replay_plan_client::check_install_request_digest in install_replay_plan::installation_request_digest_contract
    }

    pub fn check_install_begin() {
        let absent = install_begin::<u8>(None);
        let retained = install_begin(Some(7u8));
        assert(absent is Claim && match retained { InstallBegin::Replay(record) => record == 7, _ => false }); // checks install_begin_rule with install_replay_plan_client::check_install_begin in install_replay_plan::installation_dispatch_contract
    }

    pub fn check_ordinary_install_replay() {
        use cma_runtime::admission::{InstallAction, InstallPhase};
        let empty: [String; 0] = [];
        let request = InstallRequestView {
            operation: b"op", digest: b"d", commands: &empty, timeout: 2, total_timeout: 5, output_limit: 8,
        };
        let altered = InstallRequestView {
            operation: b"op", digest: b"d", commands: &empty, timeout: 2, total_timeout: 6, output_limit: 8,
        };
        let exact = ordinary_install_replay(InstallPhase::Completed, Some(request), request);
        let changed = ordinary_install_replay(InstallPhase::Completed, Some(altered), request);
        let inherited = ordinary_install_replay(InstallPhase::Inherited, None, request);
        assert(exact == InstallAction::ReturnReceipt && changed == InstallAction::Mismatch && inherited == InstallAction::ModeConflict); // checks ordinary_install_replay_rule with install_replay_plan_client::check_ordinary_install_replay in install_replay_plan::installation_dispatch_contract
    }

    pub fn check_install_execution() {
        let completed = install_execution::<u8, u8>(Ok(17));
        let failed = install_execution::<u8, u8>(Err((19, false)));
        let uncertain = install_execution::<u8, u8>(Err((21, true)));
        assert(completed == InstallExecution::Completed(17u8) && failed == InstallExecution::Failed(19u8) && uncertain is Indeterminate); // checks install_execution_rule with install_replay_plan_client::check_install_execution in install_replay_plan::installation_dispatch_contract
    }

    pub fn check_setup_checkout_scope(operation: &[u8], checkout: &[cma_runtime::filesystem_rules::PathPart<'_>], name: &[u8]) {
        let absent = setup_checkout_scope(operation, None, checkout, Some(name));
        let accepted = setup_checkout_scope(operation, Some(checkout), checkout, Some(name));
        assert(!absent && (accepted ==> operation@.len() == 64 && name@.len() > 0)); // checks setup_checkout_scope_rule with install_replay_plan_client::check_setup_checkout_scope in install_replay_plan::installation_setup_contract
    }

    pub fn check_setup_finish() {
        let wait = setup_finish(SetupResult::TerminalFailure, true, Some(7u8));
        let verify = setup_finish(SetupResult::Completed, true, Some(7u8));
        let remove = setup_finish(SetupResult::RetryableFailure, true, Some(7u8));
        assert(wait is WaitForExplicitJoin && verify == SetupFinish::CheckSiblingProcesses(7u8) && remove is RemoveActive); // checks setup_finish_rule with install_replay_plan_client::check_setup_finish in install_replay_plan::installation_setup_contract
    }

    pub fn check_setup_worker_finality() {
        let failed = setup_worker_finality(Err((19u8, false)));
        let uncertain = setup_worker_finality(Err((21u8, true)));
        assert(failed.is_ok() && uncertain == Err(21u8)); // checks setup_worker_finality_rule with install_replay_plan_client::check_setup_worker_finality in install_replay_plan::installation_setup_contract
    }

    pub fn check_detached_setup_join() {
        let init = detached_setup_join(1);
        let other = detached_setup_join(2);
        assert(init && !other); // checks detached_setup_join_rule with install_replay_plan_client::check_detached_setup_join in install_replay_plan::installation_setup_contract
    }

    pub fn check_setup_snapshot_needed() {
        let empty = setup_snapshot_needed(0);
        let command = setup_snapshot_needed(1);
        assert(!empty && command); // checks setup_snapshot_needed_rule with install_replay_plan_client::check_setup_snapshot_needed in install_replay_plan::installation_setup_contract
    }

    pub fn check_install_hash_header() {
        let fields = install_hash_header(5, 9, 11, 2);
        assert(fields@[1] == InstallHashField::Long(5) && fields@[2] == InstallHashField::Long(9) && fields@[3] == InstallHashField::Short(11) && fields@[4] == InstallHashField::Short(2)); // checks install_hash_header_rule with install_replay_plan_client::check_install_hash_header in install_replay_plan::installation_hash_contract
    }

    pub fn check_setup_registry_admission() {
        let free = setup_registry_admits::<u8>(None);
        let occupied = setup_registry_admits(Some(7u8));
        assert(free && !occupied); // checks setup_registry_admission_rule with install_replay_plan_client::check_setup_registry_admission in install_replay_plan::installation_setup_contract
    }

    pub fn check_setup_process_snapshot() {
        let observed = setup_process_snapshot::<u8, u8>(Ok(7), 0);
        let failed = setup_process_snapshot::<u8, u8>(Err(9), 0);
        assert(observed == (7u8, None) && failed == (0u8, Some(9u8))); // checks setup_process_snapshot_rule with install_replay_plan_client::check_setup_process_snapshot in install_replay_plan::installation_setup_contract
    }

    pub fn check_setup_namespace_inputs() {
        let supported = setup_namespace_inputs(true, 7u8, 9u8);
        let unsupported = setup_namespace_inputs(false, 7u8, 9u8);
        assert(supported == Some((7u8, 9u8)) && unsupported.is_none()); // checks setup_namespace_inputs_rule with install_replay_plan_client::check_setup_namespace_inputs in install_replay_plan::installation_setup_contract
    }
}
