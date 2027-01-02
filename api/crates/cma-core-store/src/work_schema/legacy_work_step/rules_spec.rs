verus! {
    pub open spec fn historical_lifecycle_rule<T>(lifecycle: Option<&T>, result: bool) -> bool {
        result <==> lifecycle is Some
    }

    pub open spec fn historical_unit_tags() -> Seq<&'static str> {
        seq![
            "provision_runtime",
            "run_install",
            "mint_initial_credential",
            "deliver_initial_credential",
            "activate",
            "wait_for_credential_rotation",
            "mint_rotated_credential",
            "deliver_rotated_credential",
            "revoke_rotated_credential",
            "finish_credential_rotation",
            "run_lifecycle_operation",
            "stop_agents",
            "revoke_retirement_credentials",
            "teardown_runtime",
            "mark_retired",
            "retry_retired_revocations",
            "wait_for_purge",
            "purge",
            "none",
        ]
    }

    pub open spec fn historical_step_shape(kind: &str, fields: usize, index: Option<i64>, valid: bool) -> bool {
        if kind@ == "create_profile_workspace"@ {
            valid <==> fields == 2 && index.is_some() && 0 <= index.unwrap() <= 65535
        } else {
            valid <==> fields == 1 && exists |found: int| 0 <= found < historical_unit_tags().len()
                && #[trigger] historical_unit_tags()[found]@ == kind@
        }
    }

    pub open spec fn historical_work_document_result<T>(observed: Option<StoredValue<T>>, result: Result<Option<T>, &'static str>) -> bool {
        match observed {
            Some(StoredValue::Present(work)) => result == Ok(Some(work)),
            Some(StoredValue::Malformed) => result matches Err(error) && error@ == "invalid historical sandbox work step"@,
            Some(StoredValue::Absent) | None => result == Ok(None),
        }
    }
}
