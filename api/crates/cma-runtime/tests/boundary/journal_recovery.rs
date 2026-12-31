use cma_runtime::journal_recovery::*;
use cma_runtime::admission::{JournalOperation, JournalStatus};

#[test]
fn journal_recovery_boundaries() {
    assert_eq!(home_scan(Some("")), true);
    assert_eq!(home_scan(None), false);
    assert_eq!(journal_generation(Some("h"), JournalOperation::AgentClose, 9), Some(9u64));
    assert_eq!(journal_generation(None, JournalOperation::AgentOpen, 9), None);
    assert_eq!(journal_directory(true, false), true);
    assert_eq!(journal_directory(true, true), false);
    assert_eq!(journal_extent(1048576), true);
    assert_eq!(journal_extent(1048577), false);
    assert_eq!(journal_handle(true, 1048576), true);
    assert_eq!(journal_handle(false, 1), false);
    assert_eq!(digest_name(b"ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff.json"), true);
    assert_eq!(digest_name(b"short.json"), false);
    assert_eq!(scratch_octet(45), true);
    assert_eq!(scratch_octet(47), false);
    assert_eq!(scratch_name(b".mutation-journal-.tmp"), true);
    assert_eq!(scratch_name(b"z"), false);
    assert_eq!(journal_close(JournalOperation::AgentClose, JournalStatus::Completed), true);
    assert_eq!(journal_close(JournalOperation::AgentClose, JournalStatus::Started), false);
    assert_eq!(living_open(JournalStatus::Indeterminate, false), true);
    assert_eq!(living_open(JournalStatus::Completed, true), false);
    assert_eq!(synchronize_process(JournalOperation::AgentOpen), true);
    assert_eq!(synchronize_process(JournalOperation::RuntimeMutation), false);
    assert_eq!(terminal_barrier(JournalStatus::Failed), true);
    assert_eq!(terminal_barrier(JournalStatus::Started), false);
    assert_eq!(replacement_header((1,"s",None,"o","r","p"), (1,"s",None,"o","r","p")), true);
    assert_eq!(replacement_header((1,"s",None,"o","r","p"), (1,"s",Some(0),"o","r","p")), false);
    assert_eq!(terminal_replacement(JournalStatus::Completed, (1,"s",None,"o","r","p"), (1,"s",None,"o","r","p")), true);
    assert_eq!(terminal_replacement(JournalStatus::Started, (1,"s",None,"o","r","p"), (1,"s",None,"o","r","p")), false);
}
