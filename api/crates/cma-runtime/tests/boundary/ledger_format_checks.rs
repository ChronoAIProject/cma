use cma_runtime::ledger_format_checks::*;
use cma_runtime::filesystem_rules::PathPart;

#[test]
fn ledger_format_checks_boundaries() {
    assert_eq!(ledger_owner("s", "", "s", None), true);
    assert_eq!(ledger_owner("s", "h", "s", None), false);
    assert_eq!(ledger_epoch(7, 7), true);
    assert_eq!(ledger_epoch(8, 7), false);
    assert_eq!(ledger_root(&[], &[]), true);
    assert_eq!(ledger_root(&[], &[PathPart::Root]), false);
    assert_eq!(ledger_admission("fresh"), true);
    assert_eq!(ledger_admission("Fresh"), false);
    assert_eq!(upgrade_identity(b"s", b"s", "fresh"), true);
    assert_eq!(upgrade_identity(b"s", b"s", "import_held"), false);
    assert_eq!(current_version(4), true);
    assert_eq!(current_version(2), false);
    assert_eq!(ledger_integrity("ok"), true);
    assert_eq!(ledger_integrity("OK"), false);
    assert_eq!(definition_count(24, Some(24)), true);
    assert_eq!(definition_count(25, None), false);
    assert_eq!(definition_width(256, 65536), true);
    assert_eq!(definition_width(257, 1), false);
    assert_eq!(format_header(0x434d4132, 4, 2), true);
    assert_eq!(format_header(0x434d4132, 4, 1), false);
    assert_eq!(historical_header(0x434d4132, 2), true);
    assert_eq!(historical_header(0x434d4132, 4), false);
    assert_eq!(definition_column(b"CREATE UNIQUE INDEX ix"), 3usize);
    assert_eq!(definition_column(b"CREATE TABLE t"), 2usize);
    assert_eq!(definition_matches(("a", "d"), ("a", "d")), true);
    assert_eq!(definition_matches(("a", "d"), ("a", "e")), false);
    assert_eq!(sample_binding("fresh", 2, 2, b"x", b"x"), true);
    assert_eq!(sample_binding("fresh", 1, 2, b"x", b"x"), false);
    assert!(!definition_count(12, Some(11)));
    assert!(definition_count(0, None));
    assert!(!definition_width(1, 65537));
    assert!(!format_header(0x434d4132, 2, 2));
    assert!(!historical_header(0x434d4133, 2));
    assert!(!upgrade_identity(b"xx", b"x", "fresh"));
    assert!(!sample_binding("fresh", 1, 1, b"x", b"y"));
    assert!(ledger_owner("a", "", "a", Some("")));
    assert!(!ledger_owner("a", "H", "a", Some("h")));
    assert!(!ledger_root(&[PathPart::Root], &[PathPart::Current]));
    assert!(ledger_root(&[PathPart::Normal(b"z")], &[PathPart::Normal(b"z")]));
    assert_eq!(definition_column(b"CREATE UNIQUE INDEXED"), 3);
    assert_eq!(definition_column(b"create unique index"), 2);
    assert_eq!(application_tag(0x434d4132), true);
    assert_eq!(application_tag(0x434d4133), false);
}
