//! Shared reader for sandbox cases imported from a closed evidence bundle.
//!
//! Every value is read from a source-scoped record or a witnessed sample event,
//! fact or measurement whose artifact digest is verified before use.

use super::{
    recorded::Records, require, validate_imported_rollback, Authority, AuthorityEvent,
    ConsumedPhysicalProof, Elapsed, Finding, Home, RetainedData, Rollback, SandboxState,
    TimeWindow,
};
use crate::alv2::{
    evidence::{sample_latency, CausalScope, VerifiedCausalProof},
    types::{
        Artifact, Clock, Event, FactValue, FaultKind, FaultStatus, Id, Int, Manifest,
        OperationResult, Reconcile, Sample, Source, Stage, Subject, SubjectRole, UInt,
    },
};
use std::{collections::BTreeSet, path::Path, time::Duration};

pub(super) struct Timeline<'a, 'root> {
    pub(super) records: Records<'a, 'root>,
    pub(super) sample: &'a Sample,
    clocks: Vec<Clock>,
}

impl<'a, 'root> Timeline<'a, 'root> {
    pub(super) fn new(manifest: &Manifest, result: &'a OperationResult, root: &'root Path) -> Self {
        Self {
            records: Records { root, result },
            sample: &result.sample,
            clocks: manifest
                .clocks
                .iter()
                .chain(&result.sample.observed_clocks)
                .cloned()
                .collect(),
        }
    }

    pub(super) fn primary(&self) -> Result<&'a Subject, Finding> {
        let mut primary = self.subjects(SubjectRole::Primary);
        let subject = primary
            .next()
            .ok_or(Finding::Blocked("sandbox_primary_subject"))?;
        require(primary.next().is_none(), "sandbox_primary_subject")?;
        Ok(subject)
    }

    pub(super) fn single_subject(
        &self,
        role: SubjectRole,
        rule: &'static str,
    ) -> Result<&'a Subject, Finding> {
        let mut subjects = self.subjects(role);
        let subject = subjects.next().ok_or(Finding::Blocked(rule))?;
        require(subjects.next().is_none(), rule)?;
        Ok(subject)
    }

    pub(super) fn subjects(&self, role: SubjectRole) -> impl Iterator<Item = &'a Subject> + 'a {
        let sample: &'a Sample = self.sample;
        sample
            .subjects
            .iter()
            .filter(move |subject| subject.role == role)
    }

    pub(super) fn record(
        &self,
        subject: &Subject,
        domain: crate::alv2::types::Domain,
        stage: Stage,
    ) -> Result<&'a Reconcile, Finding> {
        self.records.get(subject, domain, stage)
    }

    pub(super) fn event(
        &self,
        key: &'static str,
        sources: &[Source],
    ) -> Result<&'a Event, Finding> {
        let sample: &'a Sample = self.sample;
        let event = sample.events.get(key).ok_or(Finding::Blocked(key))?;
        self.records.witness(&event.witness.artifact)?;
        require(sources.contains(&event.witness.source), key)?;
        Ok(event)
    }

    fn bounds(
        &self,
        start: &Event,
        end: &Event,
        rule: &'static str,
    ) -> Result<(i128, i128), Finding> {
        let elapsed =
            sample_latency(&start.at, &end.at, &self.clocks).map_err(|_| Finding::Failed(rule))?;
        Ok((elapsed.lower_ns, elapsed.upper_ns))
    }

    /// Conservative bounds of an interval from two independently witnessed stamps.
    pub(super) fn elapsed(
        &self,
        start: &Event,
        end: &Event,
        rule: &'static str,
    ) -> Result<Elapsed, Finding> {
        let (lower, upper) = self.bounds(start, end, rule)?;
        if upper <= 0 {
            return Err(Finding::Failed(rule));
        }
        if lower <= 0 {
            return Err(Finding::Blocked(rule));
        }
        Ok(Elapsed {
            lower: nanos(lower, rule)?,
            upper: nanos(upper, rule)?,
        })
    }

    /// An interval that the source clocks establish exactly.
    pub(super) fn exact(
        &self,
        start: &Event,
        end: &Event,
        rule: &'static str,
    ) -> Result<Duration, Finding> {
        let elapsed = self.elapsed(start, end, rule)?;
        if elapsed.lower != elapsed.upper {
            return Err(Finding::Blocked(rule));
        }
        Ok(elapsed.upper)
    }

    /// Strict order of two witnessed events.
    pub(super) fn ordered(
        &self,
        before: &Event,
        after: &Event,
        rule: &'static str,
    ) -> Result<(), Finding> {
        self.elapsed(before, after, rule).map(|_| ())
    }

    /// Recompute a recorded measurement from its exact start and end witnesses.
    pub(super) fn measured(
        &self,
        key: &'static str,
        start: &Event,
        end: &Event,
    ) -> Result<Duration, Finding> {
        let sample: &'a Sample = self.sample;
        let measure = sample.measurements.get(key).ok_or(Finding::Blocked(key))?;
        self.records.witness(&measure.witness.artifact)?;
        require(&measure.start == start && &measure.end == end, key)?;
        let (lower, upper) = self.bounds(start, end, key)?;
        let recorded = i128::try_from(measure.value.get()).map_err(|_| Finding::Failed(key))?;
        require((lower..=upper).contains(&recorded), key)?;
        if lower < 0 {
            return Err(Finding::Blocked(key));
        }
        nanos(upper, key)
    }

    fn sample_fact(&self, key: &'static str, sources: &[Source]) -> Result<&'a FactValue, Finding> {
        let sample: &'a Sample = self.sample;
        let fact = sample.facts.get(key).ok_or(Finding::Blocked(key))?;
        self.records.witness(&fact.witness.artifact)?;
        require(sources.contains(&fact.witness.source), key)?;
        Ok(&fact.value)
    }

    pub(super) fn sample_id(
        &self,
        key: &'static str,
        sources: &[Source],
    ) -> Result<&'a str, Finding> {
        match self.sample_fact(key, sources)? {
            FactValue::Id(id) => Ok(id.as_str()),
            _ => Err(Finding::Failed(key)),
        }
    }

    pub(super) fn sample_flag(
        &self,
        key: &'static str,
        sources: &[Source],
    ) -> Result<bool, Finding> {
        match self.sample_fact(key, sources)? {
            FactValue::Bool(value) => Ok(*value),
            _ => Err(Finding::Failed(key)),
        }
    }

    pub(super) fn sample_count(
        &self,
        key: &'static str,
        sources: &[Source],
    ) -> Result<u64, Finding> {
        match self.sample_fact(key, sources)? {
            FactValue::Int(value) => u64::try_from(value.get()).map_err(|_| Finding::Failed(key)),
            _ => Err(Finding::Failed(key)),
        }
    }

    /// Compare a producer summary fact with the value recomputed from its authorities.
    pub(super) fn summary(&self, key: &'static str, expected: FactValue) -> Result<(), Finding> {
        let claimed = self.sample.facts.get(key).ok_or(Finding::Blocked(key))?;
        require(claimed.value == expected, key)
    }

    /// The single child subject named by the operator's observed fault receipt.
    pub(super) fn fault_child(
        &self,
        kind: FaultKind,
        rule: &'static str,
    ) -> Result<&'a Subject, Finding> {
        let result: &'a OperationResult = self.records.result;
        let mut faults = result.faults.iter().filter(|fault| {
            fault.kind == kind
                && fault.status == FaultStatus::Observed
                && self.sample.fault_ids.contains(&fault.fault_id)
        });
        let fault = faults.next().ok_or(Finding::Blocked(rule))?;
        require(faults.next().is_none(), rule)?;
        let mut children = self
            .subjects(SubjectRole::Child)
            .filter(|child| fault.subject_refs.contains(&child.subject_ref));
        let child = children.next().ok_or(Finding::Blocked(rule))?;
        require(children.next().is_none(), rule)?;
        Ok(child)
    }

    /// Whether the operator observed the fault on the exact subject.
    pub(super) fn fault_on(&self, kind: FaultKind, subject: &Subject) -> bool {
        self.records.result.faults.iter().any(|fault| {
            fault.kind == kind
                && fault.status == FaultStatus::Observed
                && self.sample.fault_ids.contains(&fault.fault_id)
                && fault.subject_refs.contains(&subject.subject_ref)
        })
    }

    /// Verify physical-before-rollback for the subject's operation and represent
    /// the independently proven order for the shared rollback predicate.
    pub(super) fn rollback(
        &self,
        manifest: &Manifest,
        subject: &'a Subject,
    ) -> Result<Rollback<'a>, Finding> {
        let entered = self.event("rollback_entered", &[Source::MongoMajority])?;
        let physical = self.event(
            "pod_absence_confirmed",
            &[Source::K8sOperator, Source::Runtime],
        )?;
        let committed = self.event("rollback_commit", &[Source::MongoMajority])?;
        let operation = subject
            .operation_ref
            .as_ref()
            .ok_or(Finding::Blocked("sandbox_rollback_operation"))?;
        let terminal = self.record(subject, crate::alv2::types::Domain::M, Stage::Terminal)?;
        let fence = self.records.count(terminal, "op_fence")?;
        let generation = self.records.count(terminal, "generation")?;
        let scope = CausalScope {
            candidate_commit: manifest.candidate_commit.clone(),
            run_id: self.sample.run_id.clone(),
            manifest_sha256: self.sample.manifest_sha256.clone(),
            case_id: self.sample.case_id.clone(),
            sample_id: self.sample.sample_id.clone(),
            subject_ref: subject.subject_ref.clone(),
            operation_ref: operation.clone(),
            generation: UInt::new(generation)
                .map_err(|_| Finding::Failed("sandbox_rollback_generation"))?,
            fence: UInt::new(fence).map_err(|_| Finding::Failed("sandbox_rollback_fence"))?,
        };
        let mut links: [Option<&Artifact>; 2] = [None, None];
        for artifact in &self.sample.raw_refs {
            let Ok(proof) =
                VerifiedCausalProof::read(self.records.root, artifact, &scope, &self.clocks)
            else {
                continue;
            };
            let slot = if proof.proves(&scope, entered, physical) {
                0
            } else if proof.proves(&scope, physical, committed) {
                1
            } else {
                continue;
            };
            require(links[slot].is_none(), "sandbox_rollback_causal_reference")?;
            links[slot] = Some(artifact);
        }
        validate_imported_rollback(
            manifest,
            self.records.result,
            self.records.root,
            &subject.subject_ref,
            links,
        )?;
        let authority = Authority {
            operation: operation.as_str(),
            fence,
            generation: subject.subject_ref.as_str(),
        };
        // The verified source order is carried as ordinal windows; the source
        // intervals and any causal receipts were checked above.
        let ordinal = |position: i128, event: &'a Event| -> Result<AuthorityEvent<'a>, Finding> {
            Ok(AuthorityEvent {
                authority,
                time: point(position)?,
                observation: event.witness.artifact.path.as_str(),
            })
        };
        Ok(Rollback {
            entered: ordinal(0, entered)?,
            physical_quiescence: ordinal(1, physical)?,
            committed: ordinal(2, committed)?,
            consumed_proof: Some(ConsumedPhysicalProof {
                authority,
                physical_observation: physical.witness.artifact.path.as_str(),
                terminal_observation: committed.witness.artifact.path.as_str(),
            }),
        })
    }
}

/// An ordinal window for an order already verified from the source stamps.
pub(super) fn point(ordinal: i128) -> Result<TimeWindow, Finding> {
    TimeWindow::new(ordinal, ordinal).ok_or(Finding::Failed("sandbox_ordinal_window"))
}

pub(super) fn nanos(value: i128, rule: &'static str) -> Result<Duration, Finding> {
    u64::try_from(value)
        .map(Duration::from_nanos)
        .map_err(|_| Finding::Failed(rule))
}

pub(super) fn flag<'a>(
    records: &Records<'a, '_>,
    record: &'a Reconcile,
    key: &'static str,
) -> Result<bool, Finding> {
    match &records.fact(record, key)?.value {
        FactValue::Bool(value) => Ok(*value),
        _ => Err(Finding::Failed(key)),
    }
}

pub(super) fn single<'a>(ids: BTreeSet<&'a str>, rule: &'static str) -> Result<&'a str, Finding> {
    let mut ids = ids.into_iter();
    match (ids.next(), ids.next()) {
        (Some(id), None) => Ok(id),
        _ => Err(Finding::Failed(rule)),
    }
}

pub(super) fn state(value: &str, rule: &'static str) -> Result<SandboxState, Finding> {
    match value {
        "active" => Ok(SandboxState::Active),
        "paused" => Ok(SandboxState::Paused),
        _ => Err(Finding::Failed(rule)),
    }
}

pub(super) fn home<'a>(
    records: &Records<'a, '_>,
    record: &'a Reconcile,
) -> Result<Home<'a>, Finding> {
    let pvc = records.id(record, "pvc_ref")?;
    Ok(Home {
        pvc,
        bound: records.ids(record, "bound_pvc_ids")?.contains(pvc),
        capacity_bytes: records.count(record, "pvc_capacity_bytes")?,
        access_mode: records.id(record, "pvc_access_mode")?,
    })
}

pub(super) fn retained<'a>(
    records: &Records<'a, '_>,
    record: &'a Reconcile,
) -> Result<RetainedData<'a>, Finding> {
    Ok(RetainedData {
        data: records.id(record, "data_sha256")?,
        history: records.id(record, "history_sha256")?,
    })
}

pub(super) fn id_value(value: &str) -> Result<FactValue, Finding> {
    Id::new(value)
        .map(FactValue::Id)
        .map_err(|_| Finding::Failed("sandbox_summary_identity"))
}

pub(super) fn count_value(value: u64) -> Result<FactValue, Finding> {
    i64::try_from(value)
        .ok()
        .and_then(|value| Int::new(value).ok())
        .map(FactValue::Int)
        .ok_or(Finding::Failed("sandbox_summary_count"))
}

pub(super) fn state_value(value: SandboxState) -> Result<FactValue, Finding> {
    id_value(match value {
        SandboxState::Active => "active",
        SandboxState::Paused => "paused",
    })
}
