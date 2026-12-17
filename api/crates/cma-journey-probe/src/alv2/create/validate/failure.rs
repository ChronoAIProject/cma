//! Failed creation: atomic local release, ordered physical settlement and residue.
use super::*;

impl Checks<'_> {
    pub(super) fn failure(&mut self) {
        self.events(FAILURE_EVENTS);
        let events = &self.result.sample.events;
        self.predicate("slot_release_same_commit", same_commit(events));
        let report = scope_complete(
            &self.result.sample,
            &self.result.reconciliation,
            &[
                (Domain::M, Stage::Terminal),
                (Domain::R, Stage::Terminal),
                (Domain::K, Stage::Terminal),
                (Domain::N, Stage::Followup),
            ],
        );
        self.predicate("failure_authorities", verdict_result(report.verdict));
        let rollback = events
            .get("rollback_entered")
            .zip(events.get("pod_absence_confirmed"))
            .zip(events.get("failed_commit"))
            .and_then(|((fencing, physical), terminal)| {
                verdict_result(rollback_order(fencing, physical, terminal, self.clocks))
            });
        self.predicate("rollback_order", rollback);
        self.predicate(
            "physical_before_failed",
            events
                .get("pod_absence_confirmed")
                .zip(events.get("failed_commit"))
                .and_then(|(physical, failed)| ordered(physical, failed, self.clocks)),
        );
        self.duration_cap("failed_to_settlement", 10_000_000_000);
        self.predicate(
            "external_settlement_interval",
            events
                .get("failed_commit")
                .zip(events.get("external_settled"))
                .zip(self.result.sample.measurements.get("failed_to_settlement"))
                .map(|((failed, settled), duration)| {
                    duration.start == *failed && duration.end == *settled
                }),
        );
        let result = self.result;
        let primary = primary_id(result);
        self.predicate(
            "original_admission",
            primary.and_then(|subject| {
                let observed = observation(result, subject)?;
                let attempt = result
                    .sample
                    .attempts
                    .iter()
                    .find(|attempt| &attempt.subject_ref == subject)?;
                Some(
                    admission(result, attempt, observed)?
                        && [
                            "failed_commit",
                            "rollback_entered",
                            "slot_release_commit",
                            "pod_absence_confirmed",
                            "external_settled",
                        ]
                        .into_iter()
                        .all(|key| {
                            observed.events.contains_key(key)
                                && observed.events.get(key) == events.get(key)
                        }),
                )
            }),
        );
        self.predicate(
            "local_atomic_release",
            primary
                .and_then(|subject| atomic_release(result, subject, observation(result, subject)?)),
        );
        self.predicate(
            "exact_external_settlement",
            primary.and_then(|subject| {
                let observed = observation(result, subject)?;
                Some(
                    exact_settlement(result, subject, &obligations(result, subject, observed)?)?
                        && settled_at(
                            result,
                            subject,
                            events.get("external_settled")?,
                            self.clocks,
                        )?,
                )
            }),
        );
        self.predicate(
            "physical_authority",
            primary.and_then(|subject| {
                physical_terminal(result, subject, observation(result, subject)?)
            }),
        );
        self.predicate(
            "no_failed_residue",
            primary_id(self.result).and_then(|subject| no_failed_residue(self.result, subject)),
        );
    }

    pub(super) fn witness_coverage(&mut self) {
        let result = self.result;
        let report = scope_complete(&result.sample, &result.reconciliation, &[]);
        self.predicate("independent_authorities", verdict_result(report.verdict));
    }
}
