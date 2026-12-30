use cma_core_store::command_authorization_audit::{
    audit_command_matches, audit_envelope_matches, audit_page_boundary, audit_query_limit, audit_schema_is_current,
};
use vstd::prelude::*;

verus! {
    fn check_audit_query_limit(limit: u16, maximum: u16) {
        let over = audit_query_limit(201, 200);
        assert(over.is_none()); // checks audit_query_limit_rule with command_authorization_audit_client::check_audit_query_limit in command_authorization_audit::invalid_audit_page_is_refused_before_the_database
        let largest = audit_query_limit(200, 200);
        assert(largest == Some(201));
        let observed = audit_query_limit(limit, maximum);
        assert(observed.is_some() == (1 <= limit <= maximum));
        if let Some(rows) = observed {
            assert(rows as int == limit as int + 1);
        }
    }

    fn check_audit_schema(observed: Option<i64>, expected: i64) {
        let future = audit_schema_is_current(Some(2), 1);
        assert(!future); // checks audit_schema_rule with command_authorization_audit_client::check_audit_schema in command_authorization_audit::audit_row_round_trips_and_refuses_mismatched_envelope
        let current = audit_schema_is_current(Some(1), 1);
        assert(current);
        let accepted = audit_schema_is_current(observed, expected);
        assert(accepted == (observed == Some(expected)));
    }

    fn check_audit_envelope(
        stored_id: Option<&str>, audit_id: &str, stored_command: Option<&str>,
        command_id: &str, observed_version: Option<i64>, version: i64,
    ) {
        proof! { reveal_strlit("audit"); reveal_strlit("cmd_a"); reveal_strlit("cmd_b"); }
        let foreign = audit_envelope_matches(Some("audit"), "audit", Some("cmd_b"), "cmd_a", Some(1), 1);
        assert(!foreign); // checks audit_envelope_rule with command_authorization_audit_client::check_audit_envelope in command_authorization_audit::audit_row_round_trips_and_refuses_mismatched_envelope
        let exact = audit_envelope_matches(Some("audit"), "audit", Some("cmd_a"), "cmd_a", Some(1), 1);
        assert(exact);
        let observed = audit_envelope_matches(stored_id, audit_id, stored_command, command_id, observed_version, version);
        if observed {
            assert(stored_id.is_some() && stored_id.unwrap()@ == audit_id@);
            assert(stored_command.is_some() && stored_command.unwrap()@ == command_id@);
            assert(observed_version == Some(version));
        }
    }

    fn check_audit_command(expected: &str, observed: &str) {
        proof! { reveal_strlit("cmd_a"); reveal_strlit("cmd_b"); }
        let foreign = audit_command_matches("cmd_a", "cmd_b");
        assert(!foreign); // checks audit_command_rule with command_authorization_audit_client::check_audit_command in command_authorization_audit::audit_page_checks_command_identity_before_truncation_and_keeps_the_retained_cursor
        let equal = audit_command_matches("cmd_a", "cmd_a");
        assert(equal);
        let actual = audit_command_matches(expected, observed);
        assert(actual ==> observed@ == expected@);
    }

    fn check_audit_boundary(count: usize, limit: usize) {
        let beyond = audit_page_boundary(3, 2);
        assert(beyond == Some(1)); // checks audit_boundary_rule with command_authorization_audit_client::check_audit_boundary in command_authorization_audit::audit_page_checks_command_identity_before_truncation_and_keeps_the_retained_cursor
        let exact = audit_page_boundary(2, 2);
        assert(exact.is_none());
        let cursor = audit_page_boundary(count, limit);
        assert(cursor.is_some() == (0 < limit < count));
        if let Some(index) = cursor {
            assert(index < count && index as int + 1 == limit as int);
        }
    }
}
