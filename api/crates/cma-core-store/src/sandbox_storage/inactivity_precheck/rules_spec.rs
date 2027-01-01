verus! {
    pub open spec fn unpinned_pause_rule(revision: Option<u64>, check: bool) -> bool {
        check == (revision is None)
    }

    pub open spec fn pause_lookup_rule(
        revision: Option<u64>, requested: &str, query: Option<(&str, &str)>,
    ) -> bool {
        &&& ((query is None) <==> (revision is Some))
        &&& (query matches Some((field, value)) ==> field@ == "_id"@ && value@ == requested@)
    }

    pub open spec fn pause_read_row_rule<T, E>(
        observed: Result<Option<T>, E>, row: Option<T>,
    ) -> bool {
        &&& (row matches Some(value) ==> observed == Ok(Some(value)))
        &&& ((row is Some) <==> (observed matches Ok(Some(_))))
    }

    /// Only an unpinned request decodes the row. The decoder then has one result.
    #[verifier::prophetic]
    pub open spec fn unpinned_row_decodes<T, S, E, F: FnOnce(T) -> Result<S, E>>(revision: Option<u64>, document: T, decode: F) -> bool {
        revision is None ==> crate::rules::answers_one_result_to(decode, document)
    }

    #[verifier::prophetic]
    pub open spec fn decode_pause_row_rule<T, S, E, F: FnOnce(T) -> Result<S, E>>(
        revision: Option<u64>, document: T, decode: F, row: Option<S>,
    ) -> bool {
        if revision is Some {
            row is None
        } else {
            exists |output: Result<S, E>| #[trigger] decode.ensures((document,), output)
                && match output {
                    Ok(sandbox) => row == Some(sandbox),
                    Err(_) => row is None,
                }
        }
    }

    pub open spec fn pause_status_rule(status: SandboxStatus, class: PauseStatus) -> bool {
        &&& ((class is Active) <==> (status is Active))
        &&& ((class is Pausing) <==> (status is Pausing))
    }

    pub open spec fn fast_ineligible_rule(
        requested: &str, honours_keep_alive: bool,
        row: PauseSnapshot, refuse: bool,
    ) -> bool {
        let valid_maintenance = (row.last_seq matches Some(seq) && seq >= 0)
            && ((row.desktop_fence is Absent)
                || (row.desktop_fence matches DesktopFence::Integer(fence) && fence >= 0));
        let keep_alive = (row.status is Active) && honours_keep_alive
            && row.always_on == Some(true);
        refuse == (row.sandbox_id@ == requested@
            && (keep_alive || ((row.status is Other) && valid_maintenance)))
    }

    pub open spec fn pause_cause_rule(
        requested: &str, cause: InactivityPauseCause, row: PauseSnapshot, refuse: bool,
    ) -> bool {
        fast_ineligible_rule(requested, cause is Inactivity || cause is OperatorInactivity, row, refuse)
    }
}
