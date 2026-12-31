use cma_runtime::install_replay_plan::*;
use cma_runtime::install_replay_plan::{install_duplicate_canonical, is_canonical_install_entry};
use cma_runtime::install_state_rules::{
    InstallFile, InstallOutcomeView, InstallRecordView, InstallRequestView,
};
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {
    pub fn check_install_journal_layout() {
        let entries = [InstallFile::Canonical, InstallFile::Temporary, InstallFile::Temporary];
        let duplicate = [InstallFile::Canonical, InstallFile::Canonical];
        let entries: &[InstallFile] = &entries;
        let duplicate: &[InstallFile] = &duplicate;
        assert(entries@.len() == 3 && entries@[0] == InstallFile::Canonical
            && entries@[1] == InstallFile::Temporary && entries@[2] == InstallFile::Temporary);
        assert(duplicate@.len() == 2 && duplicate@[0] == InstallFile::Canonical
            && duplicate@[1] == InstallFile::Canonical);
        assert(is_canonical_install_entry(duplicate@, 0));
        assert(is_canonical_install_entry(duplicate@, 1));
        assert(install_duplicate_canonical(duplicate@, 0, 1));
        let refused = install_journal_layout(duplicate);
        assert(refused == InstallJournalLayout::DuplicateCanonical); // checks install_journal_layout_rule with install_replay_plan_client::check_install_journal_layout in install_replay_plan::installation_layout_contract
        let plan = install_journal_layout(entries);
        assert(is_canonical_install_entry(entries@, 0));
        assert(!is_canonical_install_entry(entries@, 1));
        assert(!is_canonical_install_entry(entries@, 2));
        assert forall |i: int| 0 <= i < entries@.len() implies
            (#[trigger] is_canonical_install_entry(entries@, i) <==> i == 0) by {}
        assert(plan == (InstallJournalLayout::Replacement { canonical: 0, latest: 2 }));
    }

    pub fn check_install_candidate() {
        let commands: [String; 0] = [];
        let request = InstallRequestView {
            operation: b"op", digest: b"d", commands: &commands, timeout: 1,
            total_timeout: 5, output_limit: 8,
        };
        let original = InstallRecordView {
            version: 2, sandbox: b"runtime", request: Some(request), outcome: InstallOutcomeView::Started,
        };
        let staged = InstallRecordView {
            version: 2, sandbox: b"runtime", request: Some(request), outcome: InstallOutcomeView::Indeterminate,
        };
        let allowed = install_candidate_allowed(&original, &staged);
        let refused = install_candidate_allowed(&original, &original);
        assert(allowed && !refused); // checks install_candidate_rule with install_replay_plan_client::check_install_candidate in install_replay_plan::installation_reconcile_contract
    }

    pub fn check_install_candidates() {
        let empty: [String; 0] = [];
        let request = InstallRequestView {
            operation: b"op", digest: b"d", commands: &empty, timeout: 1,
            total_timeout: 5, output_limit: 8,
        };
        let first = InstallRecordView {
            version: 2, sandbox: b"runtime", request: Some(request), outcome: InstallOutcomeView::Started,
        };
        let second = InstallRecordView {
            version: 2, sandbox: b"runtime", request: Some(request), outcome: InstallOutcomeView::Indeterminate,
        };
        let inputs = [first, second];
        let unacceptable = [first, first];
        let allowed = install_candidates_allowed(&inputs, 0);
        let refused = install_candidates_allowed(&unacceptable, 0);
        assert(allowed && !refused); // checks install_candidates_rule with install_replay_plan_client::check_install_candidates in install_replay_plan::installation_reconcile_contract
    }

    pub fn check_install_candidates_agree() {
        let first = InstallRecordView {
            version: 2, sandbox: b"runtime", request: None, outcome: InstallOutcomeView::Indeterminate,
        };
        let changed = InstallRecordView {
            version: 1, sandbox: b"runtime", request: None, outcome: InstallOutcomeView::Indeterminate,
        };
        let same = [first, first, first];
        let different = [first, changed, first];
        let agree = install_candidates_agree(&same, 0, 2);
        let conflict = install_candidates_agree(&different, 0, 2);
        assert(agree && !conflict); // checks install_candidates_agree_rule with install_replay_plan_client::check_install_candidates_agree in install_replay_plan::installation_reconcile_contract
    }

    pub fn check_installation_replay() {
        let empty: [String; 0] = [];
        let request = InstallRequestView {
            operation: b"op", digest: b"d", commands: &empty, timeout: 1,
            total_timeout: 5, output_limit: 8,
        };
        let first = InstallRecordView {
            version: 2, sandbox: b"runtime", request: Some(request), outcome: InstallOutcomeView::Started,
        };
        let second = InstallRecordView {
            version: 2, sandbox: b"runtime", request: Some(request), outcome: InstallOutcomeView::Indeterminate,
        };
        let same = [first, second];
        let unacceptable = [first, first];
        let promote = installation_replay(&same, 0, 1);
        let refused = installation_replay(&unacceptable, 0, 1);
        assert(promote == (InstallationReplay::Promote { from: 1, keep: 1 }) && refused == InstallationReplay::MismatchedRequest); // checks installation_replay_rule with install_replay_plan_client::check_installation_replay in install_replay_plan::installation_reconcile_contract
    }

    pub fn check_stale_install_entry(index: usize) {
        let stale = stale_install_entry(1, 0, 2);
        let current = stale_install_entry(0, 0, 2);
        assert(stale && !current); // checks stale_install_entry_rule with install_replay_plan_client::check_stale_install_entry in install_replay_plan::installation_layout_contract
        let selected = stale_install_entry(index, 0, 2);
        assert(selected ==> index != 0 && index != 2);
    }

    pub fn check_initial_install_publication() {
        let created = initial_install_publication::<u8>(InstallLink::Created);
        let occupied = initial_install_publication::<u8>(InstallLink::Occupied);
        let failed = initial_install_publication(InstallLink::Failed(13u8));
        assert(created == (InitialInstallPublication::RemoveStage { published: true }) && occupied == (InitialInstallPublication::RemoveStage { published: false }) && failed == InitialInstallPublication::Report(13u8)); // checks initial_install_publication_rule with install_replay_plan_client::check_initial_install_publication in install_replay_plan::installation_publication_contract
    }

    pub fn check_replacement_install_publication() {
        let created = replacement_install_publication::<u8>(InstallLink::Created);
        let occupied = replacement_install_publication::<u8>(InstallLink::Occupied);
        let failed = replacement_install_publication(InstallLink::Failed(13u8));
        assert(created is Rename && occupied is VerifyRetainedStage && failed == ReplacementInstallPublication::Report(13u8)); // checks replacement_install_publication_rule with install_replay_plan_client::check_replacement_install_publication in install_replay_plan::installation_publication_contract
    }

    pub fn check_install_scan_file() {
        let ledger: &[u8] = b"a";
        let retirement: &[u8] = b"";
        assert(ledger@.len() == 1 && retirement@.len() == 0);
        let first = install_scan_file(ledger, ledger, ledger);
        let second = install_scan_file(retirement, ledger, retirement);
        let unknown = install_scan_file(retirement, ledger, ledger);
        assert(first is LedgerMarker && second is RetirementMarker && unknown is Unknown); // checks install_scan_file_rule with install_replay_plan_client::check_install_scan_file in install_replay_plan::installation_publication_contract
    }

    pub fn check_install_inspection() {
        let published = install_inspection(InstallFile::Canonical, 42u8);
        let held = install_inspection(InstallFile::Temporary, 42u8);
        assert(published == InstallInspection::Published(42u8) && held is RecoveryPending); // checks install_inspection_rule with install_replay_plan_client::check_install_inspection in install_replay_plan::installation_publication_contract
    }

    pub fn check_install_directory() {
        let directory = install_directory_allowed(Some((true, false)));
        let symlink = install_directory_allowed(Some((false, true)));
        let missing = install_directory_allowed(None);
        assert(directory && !symlink && !missing); // checks install_directory_rule with install_replay_plan_client::check_install_directory in install_replay_plan::installation_publication_contract
    }

    pub fn check_install_partial_request() {
        use cma_runtime::install_state_rules::InstallRecoveryInput;
        let started = install_partial_request::<u8, u8>(InstallRecoveryInput::Started(7));
        let failed = install_partial_request::<u8, u8>(InstallRecoveryInput::Failed);
        assert(started == Some(7u8) && failed.is_none()); // checks install_partial_request_rule with install_replay_plan_client::check_install_partial_request in install_replay_plan::installation_header_contract
    }
    pub fn check_install_operation_id(operation: &str) {
        proof! { reveal_strlit(""); }
        let empty = install_operation_id_allowed("");
        let result = install_operation_id_allowed(operation);
        assert(!empty && (result ==> operation.spec_bytes().len() <= 256)); // checks install_operation_id_rule with install_replay_plan_client::check_install_operation_id in install_replay_plan::installation_operation_id_contract
    }
    pub fn check_install_inherited_receipt(operation: &str, request: &[u8], restore: &[u8]) {
        let denied = install_inherited_receipt_allowed(operation, request, restore, false);
        let accepted = install_inherited_receipt_allowed(operation, request, restore, true);
        assert(!denied && (accepted ==> request@.len() == 64 && restore@.len() == 64)); // checks install_inherited_receipt_rule with install_replay_plan_client::check_install_inherited_receipt in install_replay_plan::installation_inherited_receipt_contract
    }
    pub fn check_install_request_digest(stored: &[u8]) {
        let exact = install_request_digest_matches(stored, stored);
        let a: &[u8] = b"a";
        let b: &[u8] = b"bc";
        assert(a@.len() == 1 && b@.len() == 2);
        let foreign = install_request_digest_matches(a, b);
        assert(exact && !foreign); // checks install_request_digest_rule with install_replay_plan_client::check_install_request_digest in install_replay_plan::installation_request_digest_contract
    }
}
