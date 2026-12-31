use cma_runtime::admission::JournalStatus;
use cma_runtime::indexed_process::*;
use cma_runtime::mutation_subject::MutationSubject;

#[test]
fn indexed_process_boundaries() {
    assert_eq!(held_generation(9,0), Some(9));
    assert_eq!(held_generation(9,10), None);
    assert_eq!(held_key(HeldKey::Resource("a"),HeldKey::Resource("a")), true);
    assert_eq!(held_key(HeldKey::Resource("a"),HeldKey::Resource("b")), false);
    assert_eq!(authority_anchor(None,Some(4),Some(8)), Some((1,8)));
    assert_eq!(authority_anchor(None,None,None), None);
    assert_eq!(stored_columns([None,None,None],[None,None,None]), true);
    assert_eq!(stored_columns([None,None,None],[None,None,Some(b"x")]), false);
    assert_eq!(held_key(HeldKey::Generation(2),HeldKey::Generation(2)), true);
    assert_eq!(held_key(HeldKey::Generation(2),HeldKey::Generation(3)), false);
    assert_eq!(retire_pending(JournalStatus::Indeterminate), true);
    assert_eq!(retire_pending(JournalStatus::Started), false);
    assert_eq!(affected_process(MutationSubject::CloseAgent { agent:"a" },JournalStatus::Completed), Some("a"));
    assert_eq!(affected_process(MutationSubject::CloseAgent { agent:"a" },JournalStatus::Failed), None);
    assert_eq!(opening_owner(MutationSubject::OpenAgent { agent:"a",cwd:"c",home:"h" },"a"), true);
    assert_eq!(opening_owner(MutationSubject::OpenAgent { agent:"a",cwd:"c",home:"h" },"b"), false);
    assert_eq!(refresh_process(0), true);
    assert_eq!(refresh_process(1), false);
    assert_eq!(process_counter(3), CounterAction::Credit(3));
    assert_eq!(process_counter(-1), CounterAction::Debit);
    assert_eq!(integrity_reply("ok"), true);
    assert_eq!(integrity_reply("OK"), false);
    assert_eq!(process_count(9223372036854775807), Some(i64::MAX));
    assert_eq!(process_count(9223372036854775808), None);
    assert_eq!(retained_open(JournalStatus::Completed,false,"a",Some("a")), Some(true));
    assert_eq!(retained_open(JournalStatus::Completed,false,"a",None), None);
    assert_eq!(process_coordinates(Some(("c","h")),Some(("c","h"))), true);
    assert_eq!(process_coordinates(Some(("c","h")),Some(("h","c"))), false);
    assert_eq!(sealed_generation("import_held",&[0,0,0,0,0,0,0,2],2), true);
    assert_eq!(sealed_generation("import_held",&[],2), false);
    assert_eq!(authority_anchor(Some(0), None, None), Some((0, 0)));
    assert_eq!(authority_anchor(Some(4), Some(9), Some(7)), Some((0, 9)));
    assert_eq!(retained_open(JournalStatus::Failed, false,"o",None),Some(false));
    assert!(!stored_columns([Some(b"x"), None, None], [None, Some(b"x"), None]));
    assert_eq!(retained_open(JournalStatus::Started, false, "x", Some("y")), None);
}
