verus! {
    pub open spec fn unchecked_reconciliation_park_rule(
        reason: &str,
        parked: Option<bool>,
        checked: Option<bool>,
        recheck: Option<&str>,
        eligible: bool,
    ) -> bool {
        eligible <==> parked == Some(true) && (checked != Some(true)
            || match recheck { Some(stored) => stored@ != reason@, None => true })
    }

    pub open spec fn has_target_loss_code(current: Option<&str>, original: Option<&str>, label: &str) -> bool {
        (match current { Some(code) => code@ == label@, None => false })
            || (match original { Some(code) => code@ == label@, None => false })
    }

    pub open spec fn reconciliation_target_loss_priority_rule(
        current: Option<&str>,
        original: Option<&str>,
        reason: Option<Reason>,
    ) -> bool {
        let replaced = has_target_loss_code(current, original, "stop_response_runtime_replaced");
        let changed = has_target_loss_code(current, original, "stop_response_turn_changed");
        let settled = has_target_loss_code(current, original, "stop_response_source_settled");
        (reason == Some(Reason::StopResponseRuntimeReplaced) <==> replaced)
            && (reason == Some(Reason::StopResponseTurnChanged) <==> !replaced && changed)
            && (reason == Some(Reason::StopResponseSourceSettled) <==> !replaced && !changed && settled)
            && (reason == None <==> !replaced && !changed && !settled)
    }

    pub open spec fn stored_park_disposition_rule(
        parked: Option<bool>, retry_after: Option<i64>, reason: Option<&str>, result: StoredDisposition,
    ) -> bool {
        let review = reason matches Some(code) && code@ == "invalid_evidence"@;
        match result {
            StoredDisposition::Parked { review: required } => parked == Some(true) && required == review,
            StoredDisposition::Deferred(until) => parked != Some(true) && retry_after == Some(until),
            StoredDisposition::Inactive => parked != Some(true) && retry_after.is_none(),
        }
    }

    pub open spec fn stored_park_blocked_rule(
        disposition: StoredDisposition, now: Option<i64>, blocked: bool,
    ) -> bool {
        let due = (disposition is Parked) || (
            disposition matches StoredDisposition::Deferred(until)
            && now matches Some(sample) && sample < until
        );
        &&& (due ==> blocked)
        &&& (blocked ==> due)
    }
}
