verus! {
    pub open spec fn command_lookup_filter_rule(lookup: Lookup, result: Filter) -> bool {
        match lookup {
            Lookup::Id(id) => result.primary.0@ == "_id"@ && result.primary.1@ == id@ && result.secondary.is_none(),
            Lookup::ExternalEvent(key) => result.primary.0@ == "external_event_key"@ && result.primary.1@ == key@ && result.secondary.is_none(),
            Lookup::Admission { scope, key_sha256 } =>
                result.primary.0@ == "scope"@ && result.primary.1@ == scope@
                && result.secondary.is_some()
                && result.secondary.unwrap().0@ == "key_sha256"@ && result.secondary.unwrap().1@ == key_sha256@,
        }
    }

    pub open spec fn cancellation_presence_rule(cancel: bool, outcome: bool, recheck: bool, result: Sidecar) -> bool {
        match result {
            Sidecar::Validate => cancel,
            Sidecar::Corrupt => !cancel && (outcome || recheck),
            Sidecar::Absent => !cancel && !outcome && !recheck,
        }
    }

    pub open spec fn cancellation_coordinate_rule(value: Option<i64>, result: Option<u64>) -> bool {
        match result {
            Some(coordinate) => coordinate > 0 && value.is_some() && coordinate as int == value.unwrap() as int,
            None => value.is_none() || value.unwrap() <= 0,
        }
    }

    pub open spec fn cancellation_outcome_plan_rule(completed: bool, field: OutcomeField, result: OutcomePlan) -> bool {
        match result {
            OutcomePlan::Validate => completed && field == OutcomeField::Document,
            OutcomePlan::Repair => completed && field != OutcomeField::Document,
            OutcomePlan::Absent => !completed && field == OutcomeField::Missing,
            OutcomePlan::Unexpected => !completed && field != OutcomeField::Missing,
        }
    }

    pub open spec fn cancellation_authority_rule(expected: ExpectedCancel, stored: CancelEvidence, result: bool) -> bool {
        let exact = stored.turn == Some(expected.turn)
            && stored.deadline.is_some() && stored.deadline.unwrap()@ == expected.deadline@
            && stored.operation.is_some() && stored.operation.unwrap()@ == expected.operation@;
        result <==> stored.interrupt && expected.turn > 0 && expected.generation > 0
            && exact && (stored.dispatch_generation.is_some() ==> stored.dispatch_generation.unwrap() == expected.generation)
    }

    pub open spec fn cancellation_cutoff_rule(expected: ExpectedCutoff, stored: OutcomeEvidence, result: bool) -> bool {
        let anchor = stored.cursor.is_some() && stored.cursor.unwrap() > expected.admitted
            && (expected.dispatched.is_some() ==> stored.cursor.unwrap() > expected.dispatched.unwrap())
            && (expected.observed.is_some() ==> stored.cursor.unwrap() > expected.observed.unwrap());
        let original = stored.operation.is_some() && stored.operation.unwrap()@ == expected.operation@
            && (stored.turn, stored.generation) == (Some(expected.turn), Some(expected.generation));
        result <==> anchor && original && stored.fence.is_some() && stored.fence.unwrap() > 0 && stored.valid_time
    }
}
