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

    #[verifier::prophetic]
    pub open spec fn current_reconciliation_marker_rule<'a, T, F: Fn(&'a T, &'a T) -> bool>(
        version: Option<i32>, marker_revision: Option<&'a T>, row_revision: Option<&'a T>,
        missing_revision: &'a T, marker_sequence: Option<&'a T>, dispatch_sequence: Option<&'a T>,
        equal: F, current: bool,
    ) -> bool {
        if version != Some(1) || marker_revision.is_none() {
            !current
        } else {
            let revision = marker_revision->Some_0;
            let actual = match row_revision { Some(value) => value, None => missing_revision };
            let revision_comparison = |same: bool| equal.ensures((revision, actual), same);
            (revision_comparison(false) && !current)
                || (revision_comparison(true) && match (marker_sequence, dispatch_sequence) {
                    (None, _) => current,
                    (Some(expected), Some(actual)) => equal.ensures((expected, actual), current),
                    (Some(_), None) => !current,
                })
        }
    }

    // Two stored values can be compared, with one answer.
    #[verifier::prophetic]
    pub open spec fn single_marker_answer<'a, T, F: Fn(&'a T, &'a T) -> bool>(equal: F, left: &'a T, right: &'a T) -> bool {
        equal.requires((left, right)) && !(equal.ensures((left, right), true) && equal.ensures((left, right), false))
    }

    // The sequences are compared only after the same revision, and the revision only for a marker of version one.
    #[verifier::prophetic]
    pub open spec fn current_marker_answers<'a, T, F: Fn(&'a T, &'a T) -> bool>(
        version: Option<i32>, marker_revision: Option<&'a T>, row_revision: Option<&'a T>, missing_revision: &'a T,
        marker_sequence: Option<&'a T>, dispatch_sequence: Option<&'a T>, equal: F,
    ) -> bool {
        version == Some(1i32) && marker_revision is Some ==> {
            let revision = marker_revision->Some_0;
            let actual = match row_revision { Some(value) => value, None => missing_revision };
            &&& single_marker_answer(equal, revision, actual)
            &&& equal.ensures((revision, actual), true) && marker_sequence is Some && dispatch_sequence is Some
                ==> single_marker_answer(equal, marker_sequence->Some_0, dispatch_sequence->Some_0)
        }
    }
}
