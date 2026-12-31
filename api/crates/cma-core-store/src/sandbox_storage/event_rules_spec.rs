verus! {
    pub open spec fn renewal_notice_rule(event: CredentialEvent, notice: Option<u64>) -> bool {
        &&& notice is Some <==> event is RenewalApprovalRequired
        &&& event matches CredentialEvent::RenewalApprovalRequired(generation)
            ==> notice == Some(generation)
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
