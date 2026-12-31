use cma_runtime::ledger_format_checks::*;
use cma_runtime::filesystem_rules::PathPart;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn check_ledger_owner(sandbox: &str, home: &str, expected: &str, binding: Option<&str>) {
    proof { reveal_strlit("fresh"); reveal_strlit("Fresh"); reveal_strlit("import_held"); reveal_strlit("ok"); reveal_strlit("OK"); }
    let result = ledger_owner(sandbox, home, expected, binding);
    let ok = ledger_owner("s", "", "s", None);
    let no = ledger_owner("s", "h", "s", None);
    assert(ok && !no && (result ==> sandbox@ == expected@)); // checks ledger_owner_rule with ledger_format_checks_client::check_ledger_owner in ledger_format_checks::ledger_format_checks_boundaries
}

pub fn check_ledger_epoch(previous: u64, bound: u64) {
    let result = ledger_epoch(previous, bound);
    let ok = ledger_epoch(7, 7);
    let no = ledger_epoch(8, 7);
    assert(ok && !no && (result ==> previous <= bound)); // checks ledger_epoch_rule with ledger_format_checks_client::check_ledger_epoch in ledger_format_checks::ledger_format_checks_boundaries
}

pub fn check_ledger_root(stored: &[PathPart<'_>], configured: &[PathPart<'_>]) {
    let result = ledger_root(stored, configured);
    let ok = ledger_root(&[], &[]);
    let no = ledger_root(&[], &[PathPart::Root]);
    assert(ok && !no && (result ==> stored@.len() == configured@.len())); // checks ledger_root_rule with ledger_format_checks_client::check_ledger_root in ledger_format_checks::ledger_format_checks_boundaries
}

pub fn check_ledger_admission(value: &str) {
    proof { reveal_strlit("fresh"); reveal_strlit("Fresh"); reveal_strlit("import_held"); reveal_strlit("ok"); reveal_strlit("OK"); }
    let result = ledger_admission(value);
    let ok = ledger_admission("fresh");
    let no = ledger_admission("Fresh");
    assert(ok && !no && (result ==> value@ == "fresh"@)); // checks ledger_admission_rule with ledger_format_checks_client::check_ledger_admission in ledger_format_checks::ledger_format_checks_boundaries
}

pub fn check_upgrade_identity(observed: &[u8], requested: &[u8], admission: &str) {
    proof { reveal_strlit("fresh"); reveal_strlit("Fresh"); reveal_strlit("import_held"); reveal_strlit("ok"); reveal_strlit("OK"); }
    let result = upgrade_identity(observed, requested, admission);
    let ok = upgrade_identity(b"s", b"s", "fresh");
    let no = upgrade_identity(b"s", b"s", "import_held");
    assert(ok && !no && (result ==> observed@.len() == requested@.len())); // checks upgrade_identity_rule with ledger_format_checks_client::check_upgrade_identity in ledger_format_checks::ledger_format_checks_boundaries
}

pub fn check_current_version(version: i64) {
    let result = current_version(version);
    let ok = current_version(4);
    let no = current_version(2);
    assert(ok && !no && (result ==> version == 4)); // checks current_version_rule with ledger_format_checks_client::check_current_version in ledger_format_checks::ledger_format_checks_boundaries
}

pub fn check_ledger_integrity(reply: &str) {
    proof { reveal_strlit("fresh"); reveal_strlit("Fresh"); reveal_strlit("import_held"); reveal_strlit("ok"); reveal_strlit("OK"); }
    let result = ledger_integrity(reply);
    let ok = ledger_integrity("ok");
    let no = ledger_integrity("OK");
    assert(ok && !no && (result ==> reply@ == "ok"@)); // checks ledger_integrity_rule with ledger_format_checks_client::check_ledger_integrity in ledger_format_checks::ledger_format_checks_boundaries
}

pub fn check_definition_count(rows: usize, expected: Option<usize>) {
    let result = definition_count(rows, expected);
    let ok = definition_count(24, Some(24));
    let no = definition_count(25, None);
    assert(ok && !no && (result ==> rows < 25 && (expected is Some ==> expected->Some_0 == rows))); // checks definition_count_rule with ledger_format_checks_client::check_definition_count in ledger_format_checks::ledger_format_checks_boundaries
}

pub fn check_definition_width(name: usize, sql: usize) {
    let result = definition_width(name, sql);
    let ok = definition_width(256, 65536);
    let no = definition_width(257, 1);
    assert(ok && !no && (result ==> name <= 256 && sql <= 65536)); // checks definition_width_rule with ledger_format_checks_client::check_definition_width in ledger_format_checks::ledger_format_checks_boundaries
}

pub fn check_format_header(application: i64, version: i64, vacuum: i64) {
    let result = format_header(application, version, vacuum);
    let ok = format_header(0x434d4132, 4, 2);
    let no = format_header(0x434d4132, 4, 1);
    assert(ok && !no && (result ==> vacuum == 2)); // checks format_header_rule with ledger_format_checks_client::check_format_header in ledger_format_checks::ledger_format_checks_boundaries
}

pub fn check_historical_header(application: i64, version: i64) {
    let result = historical_header(application, version);
    let ok = historical_header(0x434d4132, 2);
    let no = historical_header(0x434d4132, 4);
    assert(ok && !no && (result ==> version == 2)); // checks historical_header_rule with ledger_format_checks_client::check_historical_header in ledger_format_checks::ledger_format_checks_boundaries
}

pub fn check_definition_column(sql: &[u8]) {
    let result = definition_column(sql);
    let ok = definition_column(b"CREATE UNIQUE INDEX");
    assert(b"CREATE UNIQUE INDEX"@.len() == 19);
    assert(forall|i: int| 0 <= i < 19 ==> #[trigger] b"CREATE UNIQUE INDEX"@[0 + i] == b"CREATE UNIQUE INDEX"@[i]);
    let no = definition_column(b"CREATE TABLE t");
    assert(ok == 3usize && no == 2usize && (2 <= result <= 3)); // checks definition_column_rule with ledger_format_checks_client::check_definition_column in ledger_format_checks::ledger_format_checks_boundaries
}

pub fn check_definition_matches(actual: (&str, &str), expected: (&str, &str)) {
    let result = definition_matches(actual, expected);
    let ok = definition_matches(("a", "d"), ("a", "d"));
    let no = definition_matches(("a", "d"), ("a", "e"));
    assert(ok && !no && (result ==> actual.1@ == expected.1@)); // checks definition_matches_rule with ledger_format_checks_client::check_definition_matches in ledger_format_checks::ledger_format_checks_boundaries
}

pub fn check_sample_binding(admission: &str, recorded: u64, current: u64, stored: &[u8], requested: &[u8]) {
    proof { reveal_strlit("fresh"); reveal_strlit("Fresh"); reveal_strlit("import_held"); reveal_strlit("ok"); reveal_strlit("OK"); }
    let result = sample_binding(admission, recorded, current, stored, requested);
    let ok = sample_binding("fresh", 2, 2, b"x", b"x");
    let no = sample_binding("fresh", 1, 2, b"x", b"x");
    assert(ok && !no && (result ==> current == recorded && stored@.len() == requested@.len())); // checks sample_binding_rule with ledger_format_checks_client::check_sample_binding in ledger_format_checks::ledger_format_checks_boundaries
}

pub fn check_application_tag(application: i64) {
    let result = application_tag(application);
    let ok = application_tag(0x434d4132);
    let no = application_tag(0x434d4133);
    assert(ok && !no && (result ==> application == 1129136434)); // checks application_tag_rule with ledger_format_checks_client::check_application_tag in ledger_format_checks::ledger_format_checks_boundaries
}
}
