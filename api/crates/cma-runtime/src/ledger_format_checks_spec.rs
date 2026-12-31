use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn ledger_owner_rule(sandbox: &str, home: &str, expected: &str, binding: Option<&str>, result: bool) -> bool {
    result <==> sandbox@ == expected@ && (binding is Some ==> binding->Some_0@ == home@) && (binding is None ==> home@ == ""@)
}

pub open spec fn ledger_epoch_rule(previous: u64, bound: u64, result: bool) -> bool {
    result <==> !(bound < previous)
}

pub open spec fn ledger_root_rule(stored: &[PathPart<'_>], configured: &[PathPart<'_>], result: bool) -> bool {
    result <==> stored@.len() == configured@.len() && crate::filesystem_rules::path_window(stored@, 0, configured@, 0, stored@.len() as int)
}

pub open spec fn ledger_admission_rule(value: &str, result: bool) -> bool {
    result <==> value@ == "fresh"@
}

pub open spec fn upgrade_identity_rule(observed: &[u8], requested: &[u8], admission: &str, result: bool) -> bool {
    result <==> admission@ == "fresh"@ && crate::enforcement::same_bytes(observed@, requested@)
}

pub open spec fn current_version_rule(version: i64, result: bool) -> bool {
    result <==> 4 <= version <= 4
}

pub open spec fn ledger_integrity_rule(reply: &str, result: bool) -> bool {
    result <==> reply@ == "ok"@
}

pub open spec fn definition_count_rule(rows: usize, expected: Option<usize>, result: bool) -> bool {
    result <==> rows < 25 && (expected is Some ==> expected->Some_0 == rows)
}

pub open spec fn definition_width_rule(name: usize, sql: usize, result: bool) -> bool {
    result <==> !(name > 256 || sql > 65536)
}

pub open spec fn format_header_rule(application: i64, version: i64, vacuum: i64, result: bool) -> bool {
    result <==> application == 1129136434 && version == 4 && vacuum == 2
}

pub open spec fn historical_header_rule(application: i64, version: i64, result: bool) -> bool {
    result <==> application == 1129136434 && version == 2
}

pub open spec fn definition_column_rule(sql: &[u8], result: usize) -> bool {
    (result == 3 <==> crate::enforcement::matches_at(sql@, b"CREATE UNIQUE INDEX"@, 0)) && (result == 2 || result == 3)
}

pub open spec fn definition_matches_rule(actual: (&str, &str), expected: (&str, &str), result: bool) -> bool {
    result <==> actual.0@ == expected.0@ && actual.1@ == expected.1@
}

pub open spec fn sample_binding_rule(admission: &str, recorded: u64, current: u64, stored: &[u8], requested: &[u8], result: bool) -> bool {
    result <==> recorded == current && admission@ == "fresh"@ && crate::enforcement::same_bytes(stored@, requested@)
}

pub open spec fn application_tag_rule(application: i64, result: bool) -> bool {
    result <==> application == 1129136434
}
}
