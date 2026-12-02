use super::catalog::{CreationVariant, COLD_FACTS, FAILURE_EVENTS, WARM_FACTS, WARM_READY_EVENTS};
use super::identity::{
    admission, fact_set, first_conversation, observation, set_value, warm_bundle, witnessed,
};
use super::settlement::{exact_settlement, no_failed_residue, obligations, primary_id, record};
use crate::alv2::evidence::sample_latency;
use crate::alv2::reconcile::{local_atomic_release, rollback_order, scope_complete};
use crate::alv2::types::{
    CaseClass, Check, CheckOperator, Clock, Domain, Event, Execution, Fact, FactValue, FaultStatus,
    Id, Int, OperationResult, Source, Stage, SubjectObservation, Verdict,
};
use std::collections::BTreeMap;

mod failure;
mod ordering;
use ordering::*;

fn id(value: &str) -> Id {
    Id::new(value).expect("catalog identifier")
}

fn count(value: i64) -> FactValue {
    FactValue::Int(Int::new(value).expect("catalog count"))
}

fn state(value: &str) -> FactValue {
    FactValue::Id(id(value))
}

/// Row-specific predicates. The independent verifier also checks provenance,
/// reconciliation, and population statistics across the complete bundle.
pub fn validate_creation(result: &OperationResult, manifest_clocks: &[Clock]) -> Vec<Check> {
    let mut clocks = manifest_clocks.to_vec();
    for clock in &result.sample.observed_clocks {
        if !clocks.iter().any(|existing| existing.id == clock.id) {
            clocks.push(clock.clone());
        }
    }
    let mut checks = Checks {
        result,
        clocks: &clocks,
        checks: Vec::new(),
    };
    let sample = &result.sample;
    let Some(variant) = CreationVariant::parse(sample.variant.as_str()) else {
        checks.predicate("variant", Some(false));
        return checks.checks;
    };
    checks.predicate("row", Some(sample.row == variant.row()));
    checks.predicate(
        "class",
        Some(
            sample.class == variant.class()
                || (sample.class == CaseClass::Realism && variant.bounds().is_some())
                || (sample.class == CaseClass::Warmup && variant.bounds().is_some()),
        ),
    );
    checks.predicate("attempts", Some(!sample.attempts.is_empty()));
    if !variant.fault_kinds().is_empty() {
        checks.predicate(
            "fault_reached",
            variant
                .fault_kinds()
                .iter()
                .map(|kind| {
                    let fault = result.faults.iter().find(|fault| {
                        fault.kind == *kind && sample.fault_ids.contains(&fault.fault_id)
                    })?;
                    Some(
                        fault.status == FaultStatus::Observed
                            && fault.observed.is_some()
                            && fault.end.is_some()
                            && fault.restoration_ref.is_some()
                            && fault.case_id == sample.case_id
                            && fault.sample_id == sample.sample_id
                            && fault.run_id == sample.run_id
                            && fault.manifest_sha256 == sample.manifest_sha256
                            && !fault.subject_refs.is_empty()
                            && fault.subject_refs.iter().all(|reference| {
                                sample
                                    .subjects
                                    .iter()
                                    .any(|subject| subject.subject_ref == *reference)
                            }),
                    )
                })
                .collect::<Option<Vec<bool>>>()
                .map(|statuses| statuses.into_iter().all(|status| status)),
        );
    }
    checks.predicate(
        "execution",
        match sample.execution {
            Execution::Completed => Some(true),
            Execution::Failed | Execution::Timeout => Some(false),
            _ => None,
        },
    );
    for key in if variant.warm() {
        WARM_FACTS
    } else {
        COLD_FACTS
    } {
        checks.present(key);
    }
    checks.witness_coverage();
    if variant.warm() {
        checks.warm(variant);
    } else {
        checks.cold(variant);
    }
    if variant.replay() {
        for key in [
            "same_logical_identity",
            "original_deadline_preserved",
            "terminal_receipt_identical",
        ] {
            checks.equal(key, FactValue::Bool(true));
        }
        for key in [
            "duplicate_effect_count",
            "receipt_state_regressions",
            "unauthorized_state_mutation_count",
        ] {
            checks.equal(key, count(0));
        }
    }
    checks.checks
}

struct Checks<'a> {
    result: &'a OperationResult,
    clocks: &'a [Clock],
    checks: Vec<Check>,
}

impl Checks<'_> {
    fn push(
        &mut self,
        key: &str,
        operator: CheckOperator,
        expected: FactValue,
        observed: Option<FactValue>,
        pass: Option<bool>,
    ) {
        let verdict = match pass {
            Some(true) => Verdict::Pass,
            Some(false) => Verdict::Fail,
            None => Verdict::Blocked,
        };
        let sample = &self.result.sample;
        let mut references = sample.raw_refs.clone();
        if let Some(fact) = sample.facts.get(key) {
            references.push(fact.witness.artifact.clone());
        }
        self.checks.push(Check {
            check_id: id(&format!("create.{key}")),
            verdict,
            rule_ref: id("table8.1.create"),
            operator,
            expected: Some(expected),
            observed,
            unit: None,
            reason_code: id(match verdict {
                Verdict::Pass => "passed",
                Verdict::Fail => "predicate_failed",
                Verdict::Blocked => "evidence_missing",
            }),
            sample_ids: vec![sample.sample_id.clone()],
            evidence_refs: references,
        });
    }

    fn predicate(&mut self, key: &str, observed: Option<bool>) {
        self.push(
            key,
            CheckOperator::Predicate,
            FactValue::Bool(true),
            observed.map(FactValue::Bool),
            observed,
        );
    }

    fn present(&mut self, key: &str) {
        if !self.result.sample.facts.contains_key(key) {
            self.predicate(&format!("required.{key}"), None);
        }
    }

    fn equal(&mut self, key: &str, expected: FactValue) {
        let observed = self
            .result
            .sample
            .facts
            .get(key)
            .map(|fact| fact.value.clone());
        let pass = observed.as_ref().map(|actual| *actual == expected);
        self.push(key, CheckOperator::Eq, expected, observed, pass);
    }

    fn numeric(&self, key: &str) -> Option<i64> {
        match &self.result.sample.facts.get(key)?.value {
            FactValue::Int(value) => Some(value.get()),
            _ => None,
        }
    }

    fn expected_state(&self) -> Option<&str> {
        match &self.result.sample.facts.get("final_state")?.value {
            FactValue::Id(value) => Some(value.as_str()),
            _ => None,
        }
    }

    fn events(&mut self, keys: &[&str]) {
        let complete = keys
            .iter()
            .all(|key| self.result.sample.events.contains_key(*key));
        self.predicate("event_coverage", complete.then_some(true));
    }

    fn duration_cap(&mut self, key: &str, cap: u64) {
        let sample = &self.result.sample;
        let measurement = sample.measurements.get(key);
        let elapsed = measurement.and_then(|measure| {
            sample_latency(&measure.start.at, &measure.end.at, self.clocks).ok()
        });
        let observed = elapsed.and_then(|value| u128::try_from(value.upper_ns).ok());
        let pass = measurement.zip(elapsed).map(|(measure, elapsed)| {
            elapsed.lower_ns >= 0
                && elapsed.upper_ns <= i128::from(cap)
                && observed == Some(measure.value.get())
        });
        self.push(
            key,
            CheckOperator::Le,
            state(&cap.to_string()),
            observed.map(|value| state(&value.to_string())),
            pass,
        );
    }

    fn warm(&mut self, variant: CreationVariant) {
        for key in [
            "desktop_probe_stalls_30s",
            "extra_key_count",
            "orphan_pod_count",
            "orphan_pvc_count",
        ] {
            self.equal(key, count(0));
        }
        self.equal("new_logical_create_count", count(1));
        self.equal("original_operation_preserved", FactValue::Bool(true));
        let failed = self.expected_state() == Some("Failed");
        if failed
            && matches!(
                variant,
                CreationVariant::IssuanceFailure | CreationVariant::WarmAmLoss
            )
        {
            self.equal("slot_delta", count(0));
            self.failure();
            return;
        }
        self.equal("final_state", state("Ready"));
        self.equal("warm_bundle_count", count(1));
        self.equal("first_prompt_count", count(1));
        self.equal("slot_delta", count(1));
        self.events(WARM_READY_EVENTS);
        let result = self.result;
        let primary = primary_id(result);
        self.predicate(
            "original_admission",
            primary.and_then(|subject| {
                let attempt = result
                    .sample
                    .attempts
                    .iter()
                    .find(|attempt| &attempt.subject_ref == subject)?;
                admission(result, attempt, observation(result, subject)?)
            }),
        );
        self.predicate(
            "original_warm_bundle",
            primary.and_then(|subject| warm_bundle(result, subject)),
        );
        self.predicate(
            "first_conversation",
            primary.and_then(|subject| {
                let observed = observation(result, subject)?;
                let started = observed.events.get("first_prompt_started")?;
                let finished = observed.events.get("first_prompt_completed")?;
                let admitted = observed.events.get("durable_admitted")?;
                Some(
                    first_conversation(result, subject)?
                        && result.sample.events.get("first_prompt_started")? == started
                        && result.sample.events.get("durable_admitted")? == admitted
                        && ordered(admitted, started, self.clocks)?
                        && ordered(started, finished, self.clocks)?,
                )
            }),
        );
        if variant.desktop() {
            let events = &self.result.sample.events;
            self.predicate(
                "desktop_independence",
                events
                    .get("listener_ready")
                    .zip(events.get("desktop_ready"))
                    .and_then(|(listener, desktop)| ordered(listener, desktop, self.clocks)),
            );
        }
        let sample = &self.result.sample;
        let ready = sample.events.get("agent_ready");
        let prompt = sample.events.get("first_prompt_started");
        let end = sample.measurements.get("ready_with_prompt");
        self.predicate(
            "public_dispatch",
            sample.attempts.first().zip(end).map(|(attempt, measure)| {
                attempt.dispatch == measure.start.at
                    && measure.start.witness.source == Source::Runner
            }),
        );
        let end = end.map(|measure| &measure.end);
        self.predicate(
            "ready_with_first_prompt",
            ready
                .zip(prompt)
                .zip(end)
                .and_then(|((ready, prompt), terminal)| {
                    Some(
                        (terminal == ready || terminal == prompt)
                            && ordered(ready, terminal, self.clocks)?
                            && ordered(prompt, terminal, self.clocks)?,
                    )
                }),
        );
        if !variant.replay() {
            self.duration_cap(
                "e2e",
                if variant.bounds().is_some() {
                    30_000_000_000
                } else {
                    4_000_000_000
                },
            );
            self.predicate(
                "e2e_ready_with_prompt",
                sample
                    .measurements
                    .get("e2e")
                    .zip(sample.measurements.get("ready_with_prompt"))
                    .map(|(e2e, ready)| {
                        e2e.start.at == ready.start.at && e2e.end.at == ready.end.at
                    }),
            );
        }
        self.duration_cap(
            "ready_with_prompt",
            if variant.bounds().is_some() || variant.replay() {
                30_000_000_000
            } else {
                4_000_000_000
            },
        );
    }

    fn cold(&mut self, variant: CreationVariant) {
        self.equal("used_warm_pool", FactValue::Bool(false));
        for key in [
            "extra_key_count",
            "quota_refused_http_409_count",
            "orphans_count",
        ] {
            self.equal(key, count(0));
        }
        match variant {
            CreationVariant::InstallFailure | CreationVariant::RuntimeStartFailure => {
                self.equal("final_state", state("Failed"));
                self.equal("slot_delta", count(0));
                self.equal("failed_create_count", count(1));
                self.equal("success_create_count", count(0));
                if variant == CreationVariant::InstallFailure {
                    self.predicate(
                        "install_failed",
                        self.numeric("install_exit_code").map(|code| code != 0),
                    );
                } else {
                    self.predicate(
                        "crash_fuse",
                        self.numeric("consecutive_crashes")
                            .map(|count| (1..=3).contains(&count)),
                    );
                }
                self.failure();
            }
            CreationVariant::TenFailuresThenSuccess => {
                self.equal("final_state", state("Active"));
                self.equal("slot_delta", count(1));
                self.equal("failed_create_count", count(10));
                self.equal("success_create_count", count(1));
                self.predicate("original_attempts", ordered_group(self.result, self.clocks));
            }
            _ => {
                self.equal("final_state", state("Active"));
                self.equal("slot_delta", count(1));
                self.equal("install_exit_code", count(0));
                self.equal("failed_create_count", count(0));
                self.equal("success_create_count", count(1));
                if !variant.replay() {
                    self.duration_cap("e2e", 120_000_000_000);
                    let sample = &self.result.sample;
                    self.predicate(
                        "public_active_terminal",
                        sample
                            .attempts
                            .first()
                            .zip(sample.measurements.get("e2e"))
                            .zip(sample.events.get("terminal"))
                            .map(|((attempt, measure), terminal)| {
                                attempt.dispatch == measure.start.at && measure.end == *terminal
                            }),
                    );
                }
            }
        }
    }
}
