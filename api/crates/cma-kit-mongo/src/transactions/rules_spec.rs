verus! {
    pub open spec fn duplicate_key_rule(source: DuplicateKeySource, result: bool) -> bool {
        result == match source {
            DuplicateKeySource::Write(code) | DuplicateKeySource::Command(code) => code == 11_000,
            DuplicateKeySource::Batch { codes, write_concern_failed, has_source_error } =>
                !write_concern_failed && !has_source_error && codes@.len() != 0
                    && (forall |i: int| 0 <= i < codes@.len() ==> codes@[i] == 11_000),
            DuplicateKeySource::WriteConcern | DuplicateKeySource::Other => false,
        }
    }

    pub open spec fn failure_label_rule(unknown: bool, transient: bool, result: FailureLabel) -> bool {
        match result {
            FailureLabel::Unknown => unknown,
            FailureLabel::Transient => !unknown && transient,
            FailureLabel::Failed => !unknown && !transient,
        }
    }

    pub open spec fn commit_failure_rule<E>(
        unknown: bool,
        transient: bool,
        error: E,
        result: CommitFailure<E>,
    ) -> bool {
        match (unknown, transient) {
            (true, _) => result == CommitFailure::Unknown(error),
            (false, true) => result == CommitFailure::Transient(error),
            (false, false) => result == CommitFailure::Failed(error),
        }
    }

    pub open spec fn body_retry_rule(unknown: bool, transient: bool, duplicate: bool, result: bool) -> bool {
        result == ((!unknown && transient) || (!unknown && duplicate))
    }

    pub open spec fn repeat_unknown_rule(attempt: usize, result: bool) -> bool {
        result == (attempt <= 3)
    }

    pub open spec fn commit_step_rule<E>(
        event: CommitEvent<E>,
        result: CommitStep<E>,
    ) -> bool {
        match event {
            CommitEvent::Start => result == CommitStep::Attempt(0),
            CommitEvent::Reply { attempt, outcome } => match outcome {
                Ok(()) => result == CommitStep::Done(CommitResolution::Committed),
                Err(CommitFailure::Unknown(error)) => if attempt <= 3 {
                    match result {
                        CommitStep::Repeat { next_attempt, error: retained } =>
                            next_attempt as int == attempt as int + 1 && retained == error,
                        _ => false,
                    }
                } else {
                    result == CommitStep::Done(CommitResolution::Unknown(error))
                },
                Err(CommitFailure::Transient(error)) => result == CommitStep::Done(if attempt == 0 {
                    CommitResolution::Retry(error)
                } else {
                    CommitResolution::Unknown(error)
                }),
                Err(CommitFailure::Failed(error)) => if attempt == 0 {
                    result == CommitStep::Done(CommitResolution::Failed(error))
                } else {
                    result == CommitStep::Done(CommitResolution::Unknown(error))
                },
            },
        }
    }

    pub open spec fn reported_driver_code_rule(
        source: DriverCodeSource,
        result: Option<i32>,
    ) -> bool {
        match source {
            DriverCodeSource::Command(code) => result == Some(code),
            DriverCodeSource::Write(code) => result == Some(code),
            DriverCodeSource::WriteConcern(code) => result == Some(code),
            DriverCodeSource::Other => result == None,
        }
    }

    pub open spec fn confirmed_write_conflict_rule(
        source: DriverCodeSource, confirmed_retry: bool, result: bool,
    ) -> bool {
        result <==> (confirmed_retry && (source == DriverCodeSource::Command(112)
            || source == DriverCodeSource::Write(112)))
    }

    pub open spec fn abort_acknowledged_rule(
        concern: bool, labels: bool, value: AbortReplyValue, result: bool,
    ) -> bool {
        let numeric_one = value == AbortReplyValue::Int32(1)
            || value == AbortReplyValue::Int64(1)
            || value == AbortReplyValue::DoubleBits(0x3ff0_0000_0000_0000u64);
        result <==> !concern && !labels && numeric_one
    }

    pub open spec fn transaction_already_aborted_rule(
        source: DriverCodeSource, unknown: bool, result: bool,
    ) -> bool {
        result <==> source == DriverCodeSource::Command(251) && !unknown
    }
}
