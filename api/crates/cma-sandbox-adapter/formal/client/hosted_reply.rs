use cma_runtime_wire::wire::WireOperation;
use cma_sandbox_adapter::hosted_reply_policy::*;
use vstd::prelude::*;

verus! {

pub fn check_hosted_ledger_hold() {
    let exact = hosted_ledger_hold(
        "mutation_ledger_storage_hold",
        "runtime mutation ledger storage requires verification",
    );
    assert(exact); // checks hosted_ledger_hold_rule with check_hosted_ledger_hold in hosted_reply::ledger_hold_accepts_only_exact_retained_pairs
    let retained = hosted_ledger_hold(
        "mutation_authority_corrupt",
        "mutation authority contains too many records",
    );
    proof {
        assert(retained);
        assert("at_capacity"@ != "mutation_ledger_storage_hold"@) by(compute);
        assert("at_capacity"@ != "mutation_ledger_busy"@) by(compute);
        assert("at_capacity"@ != "mutation_ledger_writer_held"@) by(compute);
        assert("at_capacity"@ != "mutation_ledger_format_hold"@) by(compute);
        assert("at_capacity"@ != "mutation_ledger_import_held"@) by(compute);
        assert("at_capacity"@ != "mutation_authority_corrupt"@) by(compute);
        assert("at_capacity"@ != "mutation_journal_corrupt"@) by(compute);
    }
    let ordinary_capacity = hosted_ledger_hold(
        "at_capacity",
        "runtime mutation ledger worker capacity is exhausted",
    );
    assert(!ordinary_capacity);
}

pub fn check_hosted_failure_class(code: &str, detail: &str, retryable: bool, skill: bool) {
    let class = hosted_failure_class(code, detail, retryable, skill);
    assert(class is Unavailable ==> retryable);
    let held = hosted_failure_class(
        "mutation_ledger_busy",
        "runtime mutation ledger worker capacity is exhausted",
        true,
        true,
    );
    assert(held is LedgerHold); // checks hosted_failure_class_rule with check_hosted_failure_class in hosted_reply::hosted_failure_class_preserves_hold_retry_and_terminal_priority
    let transient_skill = hosted_failure_class("agent_skill_upgrade_modified", "", true, true);
    proof {
        assert("agent_skill_upgrade_modified"@ != "mutation_ledger_storage_hold"@) by(compute);
        assert("agent_skill_upgrade_modified"@ != "mutation_ledger_busy"@) by(compute);
        assert("agent_skill_upgrade_modified"@ != "mutation_ledger_writer_held"@) by(compute);
        assert("agent_skill_upgrade_modified"@ != "mutation_ledger_format_hold"@) by(compute);
        assert("agent_skill_upgrade_modified"@ != "mutation_ledger_import_held"@) by(compute);
        assert("agent_skill_upgrade_modified"@ != "mutation_authority_corrupt"@) by(compute);
        assert("agent_skill_upgrade_modified"@ != "mutation_journal_corrupt"@) by(compute);
    }
    assert(transient_skill is Unavailable);
}

pub fn check_hosted_command_receipt_status(position: usize, index: u32, exit: i32) {
    let valid = hosted_command_receipt_status_matches(position, index, exit);
    assert(valid ==> exit == 0);
    assert(valid && position as int <= 4294967295 ==> index as int == position as int);
    assert(valid && position as int > 4294967295 ==> index == 4294967295u32);
    let exact = hosted_command_receipt_status_matches(4, 4, 0);
    assert(exact);
    let capped = hosted_command_receipt_status_matches(usize::MAX, u32::MAX, 0);
    assert(capped); // checks hosted_command_receipt_status_rule with check_hosted_command_receipt_status in hosted_reply::command_receipt_requires_capped_index_and_success
    let foreign = hosted_command_receipt_status_matches(4, 5, 0);
    assert(!foreign);
    let failed = hosted_command_receipt_status_matches(4, 4, -1);
    assert(!failed);
}

pub fn check_hosted_command_receipts(receipts: &[cma_runtime_wire::runtime::CommandReceipt], expected: usize) {
    let accepted = hosted_command_receipts_match(receipts, expected);
    assert(accepted ==> receipts@.len() == expected);
    assert(accepted ==> forall|i: int| 0 <= i < receipts@.len() ==> {
        let receipt = #[trigger] receipts@[i];
        let largest = 4294967295int;
        receipt.exit_code == 0
            && receipt.index as int == (if i <= largest { i } else { largest })
            && vstd::utf8::encode_utf8(receipt.stdout_sha256@).len() == 64
            && vstd::utf8::encode_utf8(receipt.stderr_sha256@).len() == 64
    });
    let exact = hosted_command_receipts_match(&[], 0);
    assert(exact); // checks hosted_command_receipts_rule with check_hosted_command_receipts in hosted_reply::command_receipt_list_requires_every_successful_row
    let missing = hosted_command_receipts_match(&[], 1);
    assert(!missing);
}

fn check_hosted_git_revision_id(bytes: &[u8]) {
    let accepted = hosted_git_revision_id_valid(bytes);
    assert(accepted ==> bytes@.len() == 40 || bytes@.len() == 64);
    let exact = hosted_git_revision_id_valid(&[b'a'; 40]);
    assert(exact); // checks hosted_git_revision_id_rule with check_hosted_git_revision_id in hosted_reply::git_revision_matches_canonical_lengths
    let uppercase = [b'A'; 40];
    let wrong_case = hosted_git_revision_id_valid(&uppercase);
    assert(uppercase@[0] == 65u8);
    assert(!wrong_case);
    let adjacent = hosted_git_revision_id_valid(&[b'a'; 39]);
    assert(!adjacent);
}

fn check_hosted_operation_name() {
    let browser = operation_name(WireOperation::Browser);
    let browser_control = operation_name(WireOperation::BrowserControl);
    let resources = operation_name(WireOperation::Resources);
    assert(browser@ == "observe agent browser"@); // checks hosted_operation_name_rule with check_hosted_operation_name in hosted_reply::operation_names_preserve_all_original_labels
    assert(browser_control@ == "control agent browser"@);
    assert(resources@ == "resources"@);
}

}
