use super::{FirstMessageDelivery, FirstMessageFailure, FirstMessageRecord, SandboxModelError};
use cma_sandbox_domain::{
    first_message_failure::{first_message_startup_publication, FirstMessageStartupPublication},
    first_message_shape::{first_message_unattempted, FirstMessageShape},
};

impl FirstMessageRecord {
    pub fn refuse_budget(
        &mut self,
        reason: crate::budget::BudgetError,
        at: String,
    ) -> Result<(), SandboxModelError> {
        self.refuse_before_dispatch(reason.code(), reason.guidance(), at)
    }

    pub fn refuse_session_capacity(&mut self, at: String) -> Result<(), SandboxModelError> {
        let kind = crate::admission::CapacityKind::ActiveSessions;
        self.refuse_before_dispatch(kind.code(), kind.guidance(), at)
    }

    fn refuse_before_dispatch(
        &mut self,
        code: &str,
        guidance: &str,
        at: String,
    ) -> Result<(), SandboxModelError> {
        self.validate()?;
        if self.state != FirstMessageDelivery::Queued || !self.unattempted() {
            return Err(SandboxModelError::invalid_value(
                "first_message.admission_refusal",
            ));
        }
        self.state = FirstMessageDelivery::Failed;
        self.failed_at = Some(at.clone());
        self.failure = Some(FirstMessageFailure::new(code, guidance, false, at)?);
        self.validate()
    }
    /// Close a never-dispatched creation input when conversation startup ends.
    /// This does not authorize retry on the failed Agent or invent a turn.
    // formal: core — Validate the record first, apply the exact startup publication, then validate the result. | first_message_failure::first_message_startup_publication
    pub fn fail_startup(&mut self, at: String) -> Result<(), SandboxModelError> {
        self.validate()?;
        // A bound creation command can finish before startup does. Keep its
        // terminal evidence while allowing the Agent's failure to publish.
        let (state, failure) = match first_message_startup_publication(&self.startup_shape(), &at) {
            FirstMessageStartupPublication::Retain => return Ok(()),
            FirstMessageStartupPublication::Refuse => {
                return Err(SandboxModelError::invalid_value(
                    "first_message.startup_failure",
                ));
            }
            FirstMessageStartupPublication::Publish(state, failure) => (state, failure),
        };
        self.state = state;
        self.failed_at = Some(failure.occurred_at.to_owned());
        self.failure = Some(FirstMessageFailure::new(
            failure.code,
            failure.detail,
            failure.retryable,
            failure.occurred_at,
        )?);
        self.validate()
    }

    // formal: core — Return the attempt answer for all eight stored attempt fields. | first_message_shape::first_message_unattempted
    fn unattempted(&self) -> bool {
        first_message_unattempted(&self.startup_shape())
    }

    // formal: no decision — Borrow the stored delivery state, attempt fields and terminal evidence for
    // cma_sandbox_domain::first_message_shape::{first_message_unattempted, first_message_startup_step}.
    // Witnesses: every_stored_state_reaches_the_startup_rules_under_its_own_name and startup_shape_preserves_each_stored_field.
    pub(super) fn startup_shape(&self) -> FirstMessageShape<'_> {
        FirstMessageShape {
            state: self.state,
            attempt: self.attempt,
            recovery_generation: self.recovery_generation,
            fence_sequence: self.fence_sequence,
            dispatch_generation: self.dispatch_generation,
            turn_sequence: self.turn_sequence,
            dispatch_fenced_at: self.dispatch_fenced_at.as_deref(),
            write_confirmed_at: self.write_confirmed_at.as_deref(),
            execution_observed_at: self.execution_observed_at.as_deref(),
            completed_at: self.completed_at.as_deref(),
            failed_at: self.failed_at.as_deref(),
            failure: self.failure.as_ref().map(FirstMessageFailure::shape),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cma_sandbox_domain::first_message_shape::{
        self as shape, first_message_startup_step, FirstMessageStartupStep,
    };

    const NOW: &str = "2026-09-05T00:30:00Z";

    #[test]
    fn every_stored_state_reaches_the_startup_rules_under_its_own_name() {
        use FirstMessageDelivery as Stored;
        use FirstMessageStartupStep::{Fail, Refuse, Retain};
        let queued = FirstMessageRecord::new("launch-1", "Prove the theorem", NOW).unwrap();
        let mut failed = queued.clone();
        failed.fail_startup(NOW.into()).unwrap();
        for (record, step) in [(&queued, Fail), (&failed, Retain)] {
            record.validate().unwrap();
            assert!(record.unattempted());
            assert_eq!(first_message_startup_step(&record.startup_shape()), step);
        }
        for (stored, named, step) in [
            (Stored::Queued, shape::FirstMessageDelivery::Queued, Fail),
            (
                Stored::DispatchFenced,
                shape::FirstMessageDelivery::DispatchFenced,
                Refuse,
            ),
            (
                Stored::WriteConfirmed,
                shape::FirstMessageDelivery::WriteConfirmed,
                Refuse,
            ),
            (
                Stored::ExecutionObserved,
                shape::FirstMessageDelivery::ExecutionObserved,
                Refuse,
            ),
            (
                Stored::Completed,
                shape::FirstMessageDelivery::Completed,
                Refuse,
            ),
            (Stored::Failed, shape::FirstMessageDelivery::Failed, Retain),
            (
                Stored::RecoveryRequired,
                shape::FirstMessageDelivery::RecoveryRequired,
                Refuse,
            ),
        ] {
            let mut record = queued.clone();
            record.state = stored;
            // Five states share one answer, so the name itself is checked too.
            assert_eq!(record.startup_shape().state, named);
            assert!(record.unattempted());
            assert_eq!(first_message_startup_step(&record.startup_shape()), step);
            record.attempt = 1;
            assert!(!record.unattempted());
            assert_eq!(first_message_startup_step(&record.startup_shape()), Refuse);
        }
    }

    #[test]
    fn fail_startup_keeps_validation_and_publication_in_the_original_order() {
        let original = FirstMessageRecord::new("launch-1", "Check startup", NOW).unwrap();

        let mut malformed = original.clone();
        malformed.origin_key.clear();
        let prior = malformed.clone();
        assert_eq!(
            malformed.fail_startup("invalid time".into()),
            Err(SandboxModelError::invalid_value(
                "agent.conversation.first_message"
            )),
        );
        assert_eq!(malformed, prior);

        let mut fenced = original.clone();
        fenced.fence_dispatch(1, 2, NOW.into()).unwrap();
        let prior = fenced.clone();
        assert_eq!(
            fenced.fail_startup("invalid time".into()),
            Err(SandboxModelError::invalid_value(
                "first_message.startup_failure"
            )),
        );
        assert_eq!(fenced, prior);

        let mut bad_time = original.clone();
        assert_eq!(
            bad_time.fail_startup("invalid time".into()),
            Err(SandboxModelError::invalid_value(
                "agent.conversation.first_message.failure"
            )),
        );
        let mut partial = original.clone();
        partial.state = FirstMessageDelivery::Failed;
        partial.failed_at = Some("invalid time".into());
        assert_eq!(bad_time, partial);

        let mut failed = original.clone();
        failed.fail_startup(NOW.into()).unwrap();
        let mut expected = original;
        expected.state = FirstMessageDelivery::Failed;
        expected.failed_at = Some(NOW.into());
        expected.failure = Some(FirstMessageFailure {
            code: "agent_startup_failed".into(),
            detail: "Conversation startup failed before dispatch. Inspect the Agent failure; after repair, create a replacement Agent.".into(),
            retryable: false,
            occurred_at: NOW.into(),
        });
        assert_eq!(failed, expected);
        failed.fail_startup("invalid time".into()).unwrap();
        assert_eq!(failed, expected);
    }

    #[test]
    fn startup_shape_preserves_each_stored_field() {
        let mut record = FirstMessageRecord::new("projection-fixture", "original message", NOW).unwrap();
        assert!(record.startup_shape().failure.is_none());
        record.state = FirstMessageDelivery::Failed;
        record.attempt = 2;
        record.recovery_generation = 3;
        record.fence_sequence = 5;
        record.dispatch_generation = 7;
        record.turn_sequence = Some(11);
        record.dispatch_fenced_at = Some("2026-09-05T00:30:01Z".into());
        record.write_confirmed_at = Some("2026-09-05T00:30:02Z".into());
        record.execution_observed_at = Some("2026-09-05T00:30:03Z".into());
        record.completed_at = Some("2026-09-05T00:30:04Z".into());
        record.failed_at = Some("2026-09-05T00:30:05Z".into());
        record.failure = Some(
            FirstMessageFailure::new(
                "fixture_failure",
                "original failure detail",
                true,
                "2026-09-05T00:30:06Z",
            )
            .unwrap(),
        );

        let shape = record.startup_shape();
        assert_eq!(shape.state, FirstMessageDelivery::Failed);
        assert_eq!((shape.attempt, shape.recovery_generation), (2, 3));
        assert_eq!((shape.fence_sequence, shape.dispatch_generation), (5, 7));
        assert_eq!(shape.turn_sequence, Some(11));
        assert_eq!(shape.dispatch_fenced_at, Some("2026-09-05T00:30:01Z"));
        assert_eq!(shape.write_confirmed_at, Some("2026-09-05T00:30:02Z"));
        assert_eq!(shape.execution_observed_at, Some("2026-09-05T00:30:03Z"));
        assert_eq!(shape.completed_at, Some("2026-09-05T00:30:04Z"));
        assert_eq!(shape.failed_at, Some("2026-09-05T00:30:05Z"));
        let failure = shape.failure.unwrap();
        assert_eq!(failure.code, "fixture_failure");
        assert_eq!(failure.detail, "original failure detail");
        assert!(failure.retryable);
        assert_eq!(failure.occurred_at, "2026-09-05T00:30:06Z");
    }
}
