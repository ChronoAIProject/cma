use cma_runtime::workspace_journal_rules::*;
use vstd::prelude::*;

verus! {
    pub fn check_workspace_request_identity() {
        let fields = WorkspaceRequestIdentity { workspace: b"w", operation: b"o", digest: b"aa" };
        let corrupt: &[u8] = b"";
        assert(fields.digest@.len() == 2 && corrupt@.len() == 0);
        let accepted = workspace_request_identity_matches(fields, fields, fields.digest);
        let refused = workspace_request_identity_matches(fields, fields, corrupt);
        assert(accepted && !refused); // checks workspace_request_identity_rule with workspace_journal_rules_client::check_workspace_request_identity in workspace_journal_rules::journal_request_contract
    }

    pub fn check_workspace_request_name() {
        let missing: [u8; 0] = [];
        let allowed = [b'a'];
        let accepted = workspace_request_name_allowed(&allowed);
        let refused = workspace_request_name_allowed(&missing);
        assert(accepted && !refused); // checks workspace_request_name_rule with workspace_journal_rules_client::check_workspace_request_name in workspace_journal_rules::journal_request_contract
    }

    pub fn check_workspace_prepare_depth() {
        let accepted = workspace_prepare_depth_allowed(1_000);
        let refused = workspace_prepare_depth_allowed(1_001);
        assert(accepted && !refused); // checks workspace_prepare_depth_rule with workspace_journal_rules_client::check_workspace_prepare_depth in workspace_journal_rules::journal_request_contract
    }

    pub fn check_workspace_prepare_source(url: &str, reference: Option<&str>, commit: &str) {
        let cloned = workspace_prepare_check(WorkspacePrepareSource::Clone { url, reference }, true);
        let snapshot = workspace_prepare_check(WorkspacePrepareSource::Snapshot { url, reference }, true);
        let archive = workspace_prepare_check(WorkspacePrepareSource::Archive { url, commit }, true);
        assert(cloned == (WorkspacePrepareCheck::Git { url, reference, allow_local: true }) && snapshot == (WorkspacePrepareCheck::Git { url, reference, allow_local: false }) && archive == (WorkspacePrepareCheck::Archive { url, commit })); // checks workspace_prepare_source_rule with workspace_journal_rules_client::check_workspace_prepare_source in workspace_journal_rules::journal_validation_contract
    }

    pub fn check_workspace_optional_receipt() {
        let absent = workspace_optional_receipt_allowed(None);
        let denied = workspace_optional_receipt_allowed(Some(false));
        assert(absent && !denied); // checks workspace_optional_receipt_rule with workspace_journal_rules_client::check_workspace_optional_receipt in workspace_journal_rules::journal_validation_contract
    }

    pub fn check_workspace_stored_failure() {
        let missing = workspace_stored_failure(None, None);
        let retryable = workspace_stored_failure(
            Some(WorkspaceStoredFailure { code: b"failure", detail: "detail", retryable: true }), None,
        );
        assert(missing == WorkspaceFailureDisposition::Missing && retryable == WorkspaceFailureDisposition::Invalid); // checks workspace_stored_failure_rule with workspace_journal_rules_client::check_workspace_stored_failure in workspace_journal_rules::journal_validation_contract
    }

    pub fn check_shared_move_component() {
        let component = shared_move_component(Some(7u8));
        let absent = shared_move_component::<u8>(None);
        assert(component.is_ok() && component.unwrap() == 7u8 && absent.is_err()); // checks shared_move_component_rule with workspace_journal_rules_client::check_shared_move_component in workspace_journal_rules::journal_validation_contract
    }
}
