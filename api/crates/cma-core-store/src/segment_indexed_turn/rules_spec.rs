verus! {
    pub open spec fn indexed_turn_admission_rule(turn: u64, through: u64) -> bool {
        1 <= turn <= through
    }

    pub open spec fn indexed_turn_lineage_rule(
        agent: &str, retained_agent: &str, turn: u64, indexed_turn: u64, facts_turn: u64,
        indexed_through: u64, snapshot_through: u64, terminal: Option<u64>,
    ) -> bool {
        !(agent@ != retained_agent@ || turn != indexed_turn || turn != facts_turn
            || snapshot_through < indexed_through
            || (terminal.is_some() && indexed_through < terminal.unwrap()))
    }

    pub open spec fn indexed_turn_points_rule(
        turn: u64, indexed_through: u64, snapshot_through: u64, result: SourcePoints,
    ) -> bool {
        result.start == turn
            && match result.successor {
                Some(point) => point <= snapshot_through && point as int == indexed_through as int + 1,
                None => snapshot_through <= indexed_through,
            }
    }

    pub open spec fn indexed_turn_source_rule(
        expected: TurnStart, first: Option<TurnStart>, following: FollowingPoint,
    ) -> bool {
        match first {
            None => false,
            Some(first) => (first.turn, first.appended_at@) == (expected.turn, expected.appended_at@)
                && optional_text_eq(first.origin_key, expected.origin_key)
                && optional_text_eq(first.model, expected.model)
                && (matches!(following, FollowingPoint::Turn { row, turn } if row == turn)
                    || matches!(following, FollowingPoint::Absent)),
        }
    }

    pub open spec fn optional_text_eq(first: Option<&str>, expected: Option<&str>) -> bool {
        match (first, expected) {
            (Some(first), Some(expected)) => first@ == expected@,
            (None, None) => true,
            _ => false,
        }
    }

    pub open spec fn indexed_turn_output_rule(
        has_usage: bool, legacy_model_known: bool, usage: Option<u64>, terminal: Option<u64>,
        prewrite: Option<u64>, result: Option<OutputFields>,
    ) -> bool {
        match result {
            None => has_usage != usage.is_some(),
            Some(fields) => has_usage == usage.is_some()
                && fields.legacy_model_known == legacy_model_known
                && fields.usage_sequence == usage
                && fields.terminal_sequence == terminal
                && fields.prewrite_sequence == prewrite,
        }
    }

    // The index has one verdict. The facts are validated only after a valid index, and then have one verdict too.
    #[verifier::prophetic]
    pub open spec fn turn_validation_answers_once<
        'a, I, F, E, IndexCheck: FnOnce(&'a I) -> Result<(), E>,
        FactsCheck: FnOnce(&'a I, &'a F) -> Result<(), E>,
    >(
        index: &'a I, facts: &'a F, validate_index: IndexCheck, validate_facts: FactsCheck,
    ) -> bool {
        &&& forall |one: Result<(), E>, other: Result<(), E>|
            #[trigger] validate_index.ensures((index,), one) && #[trigger] validate_index.ensures((index,), other) ==> one == other
        &&& forall |valid: Result<(), E>| #[trigger] validate_index.ensures((index,), valid) && valid is Ok ==>
            forall |one: Result<(), E>, other: Result<(), E>|
                #[trigger] validate_facts.ensures((index, facts), one) && #[trigger] validate_facts.ensures((index, facts), other)
                    ==> one == other
    }

    #[verifier::prophetic]
    pub open spec fn indexed_turn_validation_rule<
        'a, I, F, E, IndexCheck: FnOnce(&'a I) -> Result<(), E>,
        FactsCheck: FnOnce(&'a I, &'a F) -> Result<(), E>,
    >(
        index: &'a I, facts: &'a F, validate_index: IndexCheck, validate_facts: FactsCheck,
        result: Result<(), E>,
    ) -> bool {
        exists |checked: Result<(), E>| #[trigger] validate_index.ensures((index,), checked)
            && match checked {
                Err(error) => result == Err(error),
                Ok(()) => validate_facts.ensures((index, facts), result),
            }
    }

    // The caller's refusal is asked only for a missing record. It then is one error.
    #[verifier::prophetic]
    pub open spec fn turn_refusal_answers_once<T, E, Refusal: FnOnce() -> E>(record: Option<T>, refusal: Refusal) -> bool {
        record is None ==> forall |one: E, other: E|
            #[trigger] refusal.ensures((), one) && #[trigger] refusal.ensures((), other) ==> one == other
    }

    #[verifier::prophetic]
    pub open spec fn indexed_turn_record_rule<T, E, Refusal: FnOnce() -> E>(
        record: Option<T>, refusal: Refusal, result: Result<T, E>,
    ) -> bool {
        match record {
            Some(stored) => result == Ok::<T, E>(stored),
            None => result matches Err(error) && refusal.ensures((), error),
        }
    }
}
