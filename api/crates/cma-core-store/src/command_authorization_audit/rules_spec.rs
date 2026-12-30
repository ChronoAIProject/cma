verus! {
    pub open spec fn audit_query_limit_rule(limit: u16, maximum: u16, result: Option<i64>) -> bool {
        match result {
            Some(rows) => 1 <= limit <= maximum && rows as int == limit as int + 1,
            None => limit == 0 || limit > maximum,
        }
    }

    pub open spec fn audit_schema_rule(observed: Option<i64>, expected: i64) -> bool {
        observed.is_some() && observed.unwrap() == expected
    }

    pub open spec fn audit_envelope_rule(
        row_id: Option<&str>, audit_id: &str,
        row_command: Option<&str>, command_id: &str,
        row_version: Option<i64>, version: i64,
    ) -> bool {
        row_id.is_some() && row_id.unwrap()@ == audit_id@
            && row_command.is_some() && row_command.unwrap()@ == command_id@
            && row_version == Some(version)
    }

    pub open spec fn audit_command_rule(expected: &str, observed: &str) -> bool {
        expected@ == observed@
    }

    pub open spec fn audit_boundary_rule(count: usize, limit: usize, result: Option<usize>) -> bool {
        match result {
            Some(index) => 1 <= limit < count && index as int + 1 == limit as int,
            None => count <= limit || limit == 0,
        }
    }
}
