verus! {
    pub open spec fn stored_status_rule(outer: &str, nested: Option<&str>, result: Option<&str>) -> bool {
        let compatible = if outer@ == "admitted"@ || outer@ == "pending_startup"@ {
            "queued"@
        } else if outer@ == "running"@ {
            "in_progress"@
        } else if outer@ == "interrupted"@ {
            "cancelled"@
        } else {
            outer@
        };
        match result {
            Some(status) => nested.is_some() && nested.unwrap()@ == outer@ && status@ == compatible,
            None => nested.is_none() || nested.unwrap()@ != outer@,
        }
    }

    pub open spec fn interruption_rule(
        fence: Option<i64>, cursor: Option<i64>, admitted_cursor: u64, time_valid: bool, has_failure: bool,
    ) -> bool {
        fence.is_some() && 0 < fence.unwrap()
            && cursor.is_some() && admitted_cursor as int <= cursor.unwrap() as int
            && time_valid && !has_failure
    }

    pub open spec fn guard_input_rule(has_input: bool, terminal: bool, dispatched: bool) -> bool {
        has_input && !(terminal || dispatched)
    }

    pub open spec fn failure_sidecar_rule(
        failed: bool, dispatched: bool, legacy_failure: bool, sidecar_tag_matches: bool,
    ) -> bool {
        !dispatched && failed && legacy_failure && sidecar_tag_matches
    }
}
