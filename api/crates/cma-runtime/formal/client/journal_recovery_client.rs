use cma_runtime::journal_recovery::*;
use cma_runtime::admission::{JournalOperation, JournalStatus};
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn check_home_scan(home: Option<&str>) {

    let result = home_scan(home);
    let ok = home_scan(Some(""));
    let no = home_scan(None);
    assert(ok && !no && (result ==> home is Some)); // checks home_scan_rule with journal_recovery_client::check_home_scan in journal_recovery::journal_recovery_boundaries
}

pub fn check_journal_generation(home: Option<&str>, process: JournalOperation, generation: u64) {

    let result = journal_generation(home, process, generation);
    let ok = journal_generation(Some("h"), JournalOperation::AgentClose, 9);
    let no = journal_generation(None, JournalOperation::AgentOpen, 9);
    assert(ok == Some(9u64) && no == None && (result is Some ==> home is Some && result->Some_0 == generation)); // checks journal_generation_rule with journal_recovery_client::check_journal_generation in journal_recovery::journal_recovery_boundaries
}

pub fn check_journal_directory(directory: bool, symlink: bool) {

    let result = journal_directory(directory, symlink);
    let ok = journal_directory(true, false);
    let no = journal_directory(true, true);
    assert(ok && !no && (result ==> directory && !symlink)); // checks journal_directory_rule with journal_recovery_client::check_journal_directory in journal_recovery::journal_recovery_boundaries
}

pub fn check_journal_extent(length: u64) {

    let result = journal_extent(length);
    let ok = journal_extent(1048576);
    let no = journal_extent(1048577);
    assert(ok && !no && (result ==> length <= 1048576)); // checks journal_extent_rule with journal_recovery_client::check_journal_extent in journal_recovery::journal_recovery_boundaries
}

pub fn check_journal_handle(regular: bool, size: u64) {

    let result = journal_handle(regular, size);
    let ok = journal_handle(true, 1048576);
    let no = journal_handle(false, 1);
    assert(ok && !no && (result ==> size <= 1048576 && regular)); // checks journal_handle_rule with journal_recovery_client::check_journal_handle in journal_recovery::journal_recovery_boundaries
}

pub fn check_digest_name(name: &[u8]) {

    let result = digest_name(name);
    let no = digest_name(b"short.json");
    assert((result ==> name@.len() > 0) && !no && (result ==> name@.len() == 69)); // checks digest_name_rule with journal_recovery_client::check_digest_name in journal_recovery::journal_recovery_boundaries
}

pub fn check_scratch_octet(byte: u8) {

    let result = scratch_octet(byte);
    let ok = scratch_octet(45);
    let no = scratch_octet(47);
    assert(ok && !no && (result ==> byte >= 45 && byte <= 122)); // checks scratch_octet_rule with journal_recovery_client::check_scratch_octet in journal_recovery::journal_recovery_boundaries
}

pub fn check_scratch_name(name: &[u8]) {

    let result = scratch_name(name);
    let no = scratch_name(b"z");
    assert((result ==> name@.len() > 0) && !no && (result ==> name@.len() <= 240 && name@.len() >= 4)); // checks scratch_name_rule with journal_recovery_client::check_scratch_name in journal_recovery::journal_recovery_boundaries
}

pub fn check_journal_close(operation: JournalOperation, status: JournalStatus) {

    let result = journal_close(operation, status);
    let ok = journal_close(JournalOperation::AgentClose, JournalStatus::Completed);
    let no = journal_close(JournalOperation::AgentClose, JournalStatus::Started);
    assert(ok && !no && (result ==> status is Completed)); // checks journal_close_rule with journal_recovery_client::check_journal_close in journal_recovery::journal_recovery_boundaries
}

pub fn check_living_open(status: JournalStatus, closed: bool) {

    let result = living_open(status, closed);
    let ok = living_open(JournalStatus::Indeterminate, false);
    let no = living_open(JournalStatus::Completed, true);
    assert(ok && !no && (result ==> !closed && !(status is Failed))); // checks living_open_rule with journal_recovery_client::check_living_open in journal_recovery::journal_recovery_boundaries
}

pub fn check_synchronize_process(operation: JournalOperation) {

    let result = synchronize_process(operation);
    let ok = synchronize_process(JournalOperation::AgentOpen);
    let no = synchronize_process(JournalOperation::RuntimeMutation);
    assert(ok && !no && (result ==> operation is AgentOpen || operation is AgentClose)); // checks synchronize_process_rule with journal_recovery_client::check_synchronize_process in journal_recovery::journal_recovery_boundaries
}

pub fn check_terminal_barrier(status: JournalStatus) {

    let result = terminal_barrier(status);
    let ok = terminal_barrier(JournalStatus::Failed);
    let no = terminal_barrier(JournalStatus::Started);
    assert(ok && !no && (result ==> !(status is Started))); // checks terminal_barrier_rule with journal_recovery_client::check_terminal_barrier in journal_recovery::journal_recovery_boundaries
}

pub fn check_replacement_header(old: (u32, &str, Option<u64>, &str, &str, &str), next: (u32, &str, Option<u64>, &str, &str, &str)) {

    let result = replacement_header(old, next);
    let ok = replacement_header((1,"s",None,"o","r","p"), (1,"s",None,"o","r","p"));
    let no = replacement_header((1,"s",None,"o","r","p"), (1,"s",Some(0),"o","r","p"));
    assert(ok && !no && (result ==> old.2 == next.2 && old.5@ == next.5@)); // checks replacement_header_rule with journal_recovery_client::check_replacement_header in journal_recovery::journal_recovery_boundaries
}

pub fn check_terminal_replacement(status: JournalStatus, old: (u32, &str, Option<u64>, &str, &str, &str), next: (u32, &str, Option<u64>, &str, &str, &str)) {

    let result = terminal_replacement(status, old, next);
    let ok = terminal_replacement(JournalStatus::Completed, (1,"s",None,"o","r","p"), (1,"s",None,"o","r","p"));
    let no = terminal_replacement(JournalStatus::Started, (1,"s",None,"o","r","p"), (1,"s",None,"o","r","p"));
    assert(ok && !no && (result ==> !(status is Started) && old.2 == next.2)); // checks terminal_replacement_rule with journal_recovery_client::check_terminal_replacement in journal_recovery::journal_recovery_boundaries
}
}
