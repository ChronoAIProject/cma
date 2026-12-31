use cma_runtime::admission::{InstallPhase, SetupCommand};
use cma_runtime::install_state_rules::*;
use vstd::prelude::*;

verus! {

pub fn check_install_filename(name: &[u8]) {
    let canonical = install_filename(b"install-v2.json");
    assert(canonical == Some(InstallFile::Canonical)); // checks install_filename_rule with install_state_rules_client::check_install_filename in install_state_rules::install_filename_contract
    let unknown = install_filename(b"");
    assert(unknown.is_none());
    let result = install_filename(name);
    assert(name@.len() > 128 ==> result.is_none());
}

pub fn check_install_entry_bound(index: usize) {
    let stopped = install_entry_bound(32);
    assert(!stopped); // checks install_entry_bound_rule with install_state_rules_client::check_install_entry_bound in install_state_rules::install_bounds_contract
    let accepted = install_entry_bound(31);
    assert(accepted);
    let result = install_entry_bound(index);
    assert(index < 32 ==> result);
}

pub fn check_install_file_bound(regular: bool, len: u64) {
    let boundary = install_file_bound(true, 2097152);
    let directory = install_file_bound(false, 0);
    assert(boundary && !directory); // checks install_file_bound_rule with install_state_rules_client::check_install_file_bound in install_state_rules::install_bounds_contract
    let result = install_file_bound(regular, len);
    assert(result ==> regular && len <= 2097152);
}

pub fn check_install_byte_bound(len: u64) {
    let boundary = install_byte_bound(2097152);
    let excess = install_byte_bound(2097153);
    assert(boundary && !excess); // checks install_byte_bound_rule with install_state_rules_client::check_install_byte_bound in install_state_rules::install_bounds_contract
    let result = install_byte_bound(len);
    assert(result ==> len <= 2097152);
}

pub fn check_install_staged_suffix(encoded: &[u8], written: &[u8]) {
    assert(b"ab"@.len() == 2 && b"a"@.len() == 1 && b""@.len() == 0);
    let prefix = install_staged_suffix(b"ab", b"");
    let excess = install_staged_suffix(b"a", b"ab");
    assert(prefix == Some(0) && excess.is_none()); // checks install_staged_suffix_rule with install_state_rules_client::check_install_staged_suffix in install_state_rules::install_staged_suffix_contract
    let result = install_staged_suffix(encoded, written);
    assert(result.is_some() ==> result.unwrap() == written@.len());
}

pub fn check_install_initial(phase: InstallPhase) {
    let started = install_initial_allowed(InstallPhase::Started);
    let completed = install_initial_allowed(InstallPhase::Completed);
    assert(started && !completed); // checks install_initial_rule with install_state_rules_client::check_install_initial in install_state_rules::install_phases_contract
    let result = install_initial_allowed(phase);
    assert(result ==> phase == InstallPhase::Started);
}

pub fn check_install_terminal(phase: InstallPhase) {
    let started = install_terminal(InstallPhase::Started);
    let completed = install_terminal(InstallPhase::Completed);
    assert(!started && completed); // checks install_terminal_rule with install_state_rules_client::check_install_terminal in install_state_rules::install_phases_contract
    let result = install_terminal(phase);
    assert(result ==> phase != InstallPhase::Started);
}

pub fn check_install_recovery(request: u64) {
    let started = install_recovery::<u64, u64>(Some(InstallRecoveryInput::Started(7)));
    let absent = install_recovery::<u64, u64>(None);
    let failed = install_recovery::<u64, u64>(Some(InstallRecoveryInput::Failed));
    let indeterminate = install_recovery::<u64, u64>(Some(InstallRecoveryInput::Indeterminate));
    assert(started == InstallRecovery::MarkIndeterminate(7u64) && absent is Absent && failed is Terminal && indeterminate is Terminal); // checks install_recovery_rule with install_state_rules_client::check_install_recovery in install_state_rules::install_phases_contract
    let result = install_recovery::<u64, u64>(Some(InstallRecoveryInput::Started(request)));
    assert(result == InstallRecovery::MarkIndeterminate(request));
}

pub fn check_legacy_partial_decode(recover: bool, file: InstallFile, eof: bool) {
    let temp = legacy_partial_decode(true, InstallFile::Temporary, true);
    let canonical = legacy_partial_decode(true, InstallFile::Canonical, true);
    assert(temp && !canonical); // checks legacy_partial_decode_rule with install_state_rules_client::check_legacy_partial_decode in install_state_rules::legacy_install_partial_contract
    let result = legacy_partial_decode(recover, file, eof);
    assert(result ==> recover && file == InstallFile::Temporary && eof);
}

pub fn check_legacy_partial_discard(phase: InstallPhase, found: &[u8], expected: &[u8]) {
    let name: &[u8] = b"a";
    let other_name: &[u8] = b"";
    assert(name@.len() == 1 && other_name@.len() == 0);
    let started = legacy_partial_discard(InstallPhase::Started, name, name);
    let other = legacy_partial_discard(InstallPhase::Started, other_name, name);
    assert(started && !other); // checks legacy_partial_discard_rule with install_state_rules_client::check_legacy_partial_discard in install_state_rules::legacy_install_partial_contract
    let result = legacy_partial_discard(phase, found, expected);
    assert(result ==> phase == InstallPhase::Started && found@.len() == expected@.len());
}

pub fn check_install_request_match() {
    let empty: [String; 0] = [];
    let left = InstallRequestView {
        operation: b"op", digest: b"d", commands: &empty, timeout: 2, total_timeout: 5, output_limit: 8,
    };
    let changed = InstallRequestView {
        operation: b"op", digest: b"d", commands: &empty, timeout: 2, total_timeout: 6, output_limit: 8,
    };
    let same = install_request_matches(left, left);
    let different = install_request_matches(left, changed);
    assert(same && !different); // checks install_request_match_rule with install_state_rules_client::check_install_request_match in install_state_rules::install_request_match_contract
}

pub fn check_install_replacement_request() {
    let empty: [String; 0] = [];
    let request = InstallRequestView {
        operation: b"op", digest: b"d", commands: &empty, timeout: 2, total_timeout: 5, output_limit: 8,
    };
    let complete = install_replacement_request(Some(request), Some(request), InstallPhase::Completed);
    let missing = install_replacement_request(None, Some(request), InstallPhase::Completed);
    let started = install_replacement_request(Some(request), Some(request), InstallPhase::Started);
    assert(complete && !missing && !started); // checks install_replacement_request_rule with install_state_rules_client::check_install_replacement_request in install_state_rules::install_request_match_contract
}

pub fn check_install_command_match() {
    let empty: [SetupCommand; 0] = [];
    let left = [SetupCommand { index: 0, exit_code: 0, stdout: b"a", stderr: b"b" }];
    let right = [SetupCommand { index: 0, exit_code: 1, stdout: b"a", stderr: b"b" }];
    let same = install_command_matches(&empty, &empty);
    let mismatch = install_command_matches(&left, &right);
    assert(same && !mismatch); // checks install_command_match_rule with install_state_rules_client::check_install_command_match in install_state_rules::install_record_match_contract
}

pub fn check_install_outcome_match() {
    let one = InstallOutcomeView::Failed { code: b"failure", detail: b"a", retryable: false };
    let same = InstallOutcomeView::Failed { code: b"failure", detail: b"a", retryable: false };
    assert(b"a"@.len() == 1 && b""@.len() == 0);
    let other = InstallOutcomeView::Failed { code: b"failure", detail: b"", retryable: false };
    let identical = install_outcome_matches(one, same);
    let mismatch = install_outcome_matches(
        InstallOutcomeView::Failed { code: b"failure", detail: b"a", retryable: false }, other,
    );
    assert(identical && !mismatch); // checks install_outcome_match_rule with install_state_rules_client::check_install_outcome_match in install_state_rules::install_record_match_contract
}

pub fn check_install_record_match() {
    let same = install_record_matches(
        InstallRecordView { version: 2, sandbox: b"s", request: None, outcome: InstallOutcomeView::Indeterminate },
        InstallRecordView { version: 2, sandbox: b"s", request: None, outcome: InstallOutcomeView::Indeterminate },
    );
    let mismatch = install_record_matches(
        InstallRecordView { version: 1, sandbox: b"s", request: None, outcome: InstallOutcomeView::Indeterminate },
        InstallRecordView { version: 2, sandbox: b"s", request: None, outcome: InstallOutcomeView::Indeterminate },
    );
    assert(same && !mismatch); // checks install_record_match_rule with install_state_rules_client::check_install_record_match in install_state_rules::install_record_match_contract
}

pub fn check_install_reconcile() {
    let promote = install_reconcile(
        InstallRecordView { version: 2, sandbox: b"s", request: None, outcome: InstallOutcomeView::Started },
        InstallRecordView { version: 2, sandbox: b"s", request: None, outcome: InstallOutcomeView::Indeterminate },
    );
    let conflict = install_reconcile(
        InstallRecordView { version: 2, sandbox: b"s", request: None, outcome: InstallOutcomeView::Indeterminate },
        InstallRecordView { version: 1, sandbox: b"s", request: None, outcome: InstallOutcomeView::Indeterminate },
    );
    assert(promote == InstallReconcile::Promote && conflict == InstallReconcile::Conflict); // checks install_reconcile_rule with install_state_rules_client::check_install_reconcile in install_state_rules::install_record_match_contract
}

}
