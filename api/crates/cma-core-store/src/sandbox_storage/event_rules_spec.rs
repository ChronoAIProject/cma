verus! {
    /// Only a stored event is compared. The comparison then has one answer.
    #[verifier::prophetic]
    pub open spec fn snapshot_event_answers<T, F: FnOnce(&T, &T) -> bool>(stored: Option<T>, expected: &T, same_event: F) -> bool {
        stored matches Some(actual) ==> crate::rules::answers_one_result_for(same_event, &actual, expected)
    }

    #[verifier::prophetic]
    pub open spec fn snapshot_event_confirmation_rule<T, F: FnOnce(&T, &T) -> bool>(
        stored: Option<T>, expected: &T, same_event: F, result: Result<Option<T>, SnapshotEventConflict>,
    ) -> bool {
        &&& ((result == Ok(None)) <==> (stored is None))
        &&& (stored matches Some(actual) ==> (exists |same: bool| #[trigger] same_event.ensures((&actual, expected), same)
            && result == if same { Ok(Some(actual)) } else { Err(SnapshotEventConflict) }))
    }

    pub open spec fn renewal_notice_rule(event: CredentialEvent, notice: Option<u64>) -> bool {
        &&& notice is Some <==> event is RenewalApprovalRequired
        &&& event matches CredentialEvent::RenewalApprovalRequired(generation)
            ==> notice == Some(generation)
    }

    pub open spec fn renewal_marker_rule(cell: MarkerCell, marker: RenewalMarker) -> bool {
        &&& (marker is Missing <==> cell is Missing)
        &&& (marker is Set <==> (cell matches MarkerCell::Boolean(set) && set))
    }

    pub open spec fn stored_renewal_rule(
        marker: RenewalMarker,
        event: CredentialEvent,
        renewal: StoredRenewal,
    ) -> bool {
        &&& renewal is Original <==> marker is Missing
        &&& renewal is WrongEvent <==> !(marker is Missing) && !(event is Changed)
        &&& renewal is WrongMarker <==> marker is Invalid && event is Changed
        &&& renewal matches StoredRenewal::ApprovalRequired(generation)
            ==> event == CredentialEvent::Changed(generation)
    }

    pub open spec fn sandbox_event_identity_rule(
        row: (Option<&str>, Option<&str>, Option<i64>),
        event: (&str, &str, i64),
        valid: bool,
    ) -> bool {
        valid == (
            (row.0 matches Some(id) && id@ == event.0@)
                && (row.1 matches Some(sandbox) && sandbox@ == event.1@)
                && row.2 == Some(event.2)
        )
    }

    pub open spec fn sandbox_retry_cursor_rule(latest_progress: Option<u64>, cursor: u64) -> bool {
        latest_progress == Some(cursor) || (latest_progress is None && cursor == 0)
    }
}
