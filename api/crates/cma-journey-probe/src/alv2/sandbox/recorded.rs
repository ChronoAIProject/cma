use super::{require, Case, Evaluation, Finding, Operation, RetirementTimes};
use crate::alv2::{
    evidence::{sample_latency, verify_artifact, CausalScope, Error, VerifiedCausalProof},
    reconcile,
    types::{
        Artifact, CaseClass, Coverage, Domain, Event, Fact, FactItem, FactValue, Id, Manifest,
        OperationResult, Reconcile, ReconcileStatus, Source, Stage, Subject, SubjectRole, UInt,
        Verdict,
    },
};
use std::{collections::BTreeSet, io::ErrorKind, path::Path, time::Duration};

/// Recompute the independent client acceptance and terminal settlement clocks.
pub fn validate_imported_retirement_times(
    case: &Case,
    manifest: &Manifest,
    result: &OperationResult,
    bundle_root: &Path,
) -> Result<RetirementTimes, Finding> {
    let sample = &result.sample;
    require(
        case.operation == Operation::Retire
            && sample.row == case.row
            && sample.variant.as_str() == case.variant
            && sample.class == case.class,
        "retirement_measurement_scope",
    )?;
    let records = Records {
        root: bundle_root,
        result,
    };
    let event = |key, expected_source| -> Result<&Event, Finding> {
        let event = sample.events.get(key).ok_or(Finding::Blocked(key))?;
        records.witness(&event.witness.artifact)?;
        require(event.witness.source == expected_source, key)?;
        Ok(event)
    };
    let dispatch = event("dispatch", Source::Runner)?;
    let seal = event("seal_commit", Source::MongoMajority)?;
    let api = event("api_return", Source::Runner)?;
    let pods = event("pod_absence_confirmed", Source::K8sOperator)?;
    let pvc = event("pvc_release", Source::K8sOperator)?;
    let external = event("external_settled", Source::MongoMajority)?;
    let retired = event("retired_commit", Source::MongoMajority)?;
    let terminal = event("terminal", Source::Runner)?;
    let clocks: Vec<_> = manifest
        .clocks
        .iter()
        .chain(&sample.observed_clocks)
        .cloned()
        .collect();

    for (before, after, rule) in [
        (seal, api, "retiring_after_seal"),
        (seal, retired, "retired_after_seal"),
        (pods, pvc, "pod_absence_before_pvc_release"),
        (pvc, retired, "pvc_release_before_retired"),
        (external, retired, "external_settled_before_retired"),
        (retired, terminal, "retired_commit_before_observed"),
    ] {
        let duration =
            sample_latency(&before.at, &after.at, &clocks).map_err(|_| Finding::Failed(rule))?;
        match duration.strictly_ordered() {
            Verdict::Pass => {}
            Verdict::Fail => return Err(Finding::Failed(rule)),
            Verdict::Blocked => return Err(Finding::Blocked(rule)),
        }
    }
    let elapsed = |key, end: &Event| -> Result<Duration, Finding> {
        let measure = sample.measurements.get(key).ok_or(Finding::Blocked(key))?;
        records.witness(&measure.witness.artifact)?;
        require(&measure.start == dispatch && &measure.end == end, key)?;
        let duration =
            sample_latency(&dispatch.at, &end.at, &clocks).map_err(|_| Finding::Failed(key))?;
        let recorded = i128::try_from(measure.value.get()).map_err(|_| Finding::Failed(key))?;
        require(
            (duration.lower_ns..=duration.upper_ns).contains(&recorded),
            key,
        )?;
        if duration.lower_ns < 0 {
            return Err(Finding::Blocked(key));
        }
        let upper = u64::try_from(duration.upper_ns).map_err(|_| Finding::Failed(key))?;
        Ok(Duration::from_nanos(upper))
    };
    let times = RetirementTimes {
        api: elapsed("api", api)?,
        full: elapsed("full", terminal)?,
    };
    if case.class == CaseClass::Fault {
        times.check_predecessor_case()?;
    }
    Ok(times)
}

/// Verify physical-before-terminal rollback on the exact affected operation.
pub fn validate_imported_rollback(
    manifest: &Manifest,
    result: &OperationResult,
    bundle_root: &Path,
    subject_ref: &Id,
    links: [Option<&Artifact>; 2],
) -> Evaluation {
    let sample = &result.sample;
    let subject = sample
        .subjects
        .iter()
        .find(|subject| &subject.subject_ref == subject_ref)
        .ok_or(Finding::Blocked("sandbox_rollback_subject"))?;
    require(
        matches!(
            subject.role,
            SubjectRole::Primary | SubjectRole::AffectedOperation
        ),
        "sandbox_rollback_subject",
    )?;
    let operation_ref = subject
        .operation_ref
        .clone()
        .ok_or(Finding::Blocked("sandbox_rollback_operation"))?;
    let records = Records {
        root: bundle_root,
        result,
    };
    let terminal_scope = records.get(subject, Domain::M, Stage::Terminal)?;
    let scope = CausalScope {
        candidate_commit: manifest.candidate_commit.clone(),
        run_id: sample.run_id.clone(),
        manifest_sha256: sample.manifest_sha256.clone(),
        case_id: sample.case_id.clone(),
        sample_id: sample.sample_id.clone(),
        subject_ref: subject_ref.clone(),
        operation_ref,
        generation: UInt::new(records.count(terminal_scope, "generation")?)
            .map_err(|_| Finding::Failed("sandbox_rollback_generation"))?,
        fence: UInt::new(records.count(terminal_scope, "op_fence")?)
            .map_err(|_| Finding::Failed("sandbox_rollback_fence"))?,
    };
    require(
        scope.run_id == manifest.run_id && scope.generation.get() > 0 && scope.fence.get() > 0,
        "sandbox_rollback_authority",
    )?;
    let events = sample
        .subject_observations
        .iter()
        .find(|observation| &observation.subject_ref == subject_ref)
        .map(|observation| &observation.events)
        .or_else(|| (subject.role == SubjectRole::Primary).then_some(&sample.events))
        .ok_or(Finding::Blocked("sandbox_rollback_events"))?;
    let event = |key| -> Result<&Event, Finding> {
        let event = events.get(key).ok_or(Finding::Blocked(key))?;
        records.witness(&event.witness.artifact)?;
        Ok(event)
    };
    let fencing = event("rollback_entered")?;
    let physical = event("pod_absence_confirmed")?;
    let terminal = event("rollback_commit")?;
    let clocks: Vec<_> = manifest
        .clocks
        .iter()
        .chain(&sample.observed_clocks)
        .cloned()
        .collect();
    let read_link = |artifact| {
        let Some(artifact) = artifact else {
            return Ok(None);
        };
        require(
            sample.raw_refs.contains(artifact),
            "sandbox_rollback_causal_reference",
        )?;
        VerifiedCausalProof::read(bundle_root, artifact, &scope, &clocks)
            .map(Some)
            .map_err(|error| match error {
                Error::Io(ErrorKind::NotFound) => {
                    Finding::Blocked("sandbox_rollback_causal_receipt")
                }
                _ => Finding::Failed("sandbox_rollback_causal_receipt"),
            })
    };
    let [first, second] = links.map(read_link);
    match reconcile::rollback_order_with_proofs(
        fencing,
        physical,
        terminal,
        &clocks,
        &scope,
        [first?.as_ref(), second?.as_ref()],
    ) {
        Verdict::Pass => Ok(()),
        Verdict::Blocked => Err(Finding::Blocked("sandbox_rollback_order")),
        Verdict::Fail => Err(Finding::Failed("sandbox_rollback_order")),
    }
}

pub(super) struct Records<'a, 'root> {
    pub(super) root: &'root Path,
    pub(super) result: &'a OperationResult,
}

impl<'a> Records<'a, '_> {
    pub(super) fn witness(&self, artifact: &Artifact) -> Evaluation {
        verify_artifact(self.root, artifact).map_err(|error| match error {
            Error::Io(ErrorKind::NotFound) => Finding::Blocked("sandbox_source_artifact"),
            _ => Finding::Failed("sandbox_source_artifact"),
        })
    }

    pub(super) fn get(
        &self,
        subject: &Subject,
        domain: Domain,
        stage: Stage,
    ) -> Result<&'a Reconcile, Finding> {
        let mut matching = self.result.reconciliation.iter().filter(|record| {
            record.subject_ref == subject.subject_ref
                && record.authority == domain
                && record.stage == stage
        });
        let record = matching
            .next()
            .ok_or(Finding::Blocked("sandbox_source_record"))?;
        require(matching.next().is_none(), "sandbox_duplicate_source_record")?;
        let sample = &self.result.sample;
        require(
            record.run_id == sample.run_id
                && record.manifest_sha256 == sample.manifest_sha256
                && record.case_id == sample.case_id
                && record.sample_id == sample.sample_id
                && record.row == sample.row
                && sample.reconcile_ids.contains(&record.reconcile_id)
                && source_matches(domain, record.witness.source),
            "sandbox_source_scope",
        )?;
        if record.coverage != Coverage::Complete || record.status != ReconcileStatus::Observed {
            return Err(Finding::Blocked("sandbox_source_record"));
        }
        self.witness(&record.witness.artifact)?;
        Ok(record)
    }

    pub(super) fn fact(
        &self,
        record: &'a Reconcile,
        key: &'static str,
    ) -> Result<&'a Fact, Finding> {
        let fact = record.facts.get(key).ok_or(Finding::Blocked(key))?;
        require(source_matches(record.authority, fact.witness.source), key)?;
        self.witness(&fact.witness.artifact)?;
        Ok(fact)
    }

    pub(super) fn id(&self, record: &'a Reconcile, key: &'static str) -> Result<&'a str, Finding> {
        match &self.fact(record, key)?.value {
            FactValue::Id(id) => Ok(id.as_str()),
            _ => Err(Finding::Failed(key)),
        }
    }

    pub(super) fn ids(
        &self,
        record: &'a Reconcile,
        key: &'static str,
    ) -> Result<BTreeSet<&'a str>, Finding> {
        let FactValue::Array(items) = &self.fact(record, key)?.value else {
            return Err(Finding::Failed(key));
        };
        let mut ids = BTreeSet::new();
        for item in items {
            match item {
                FactItem::Id(id) if ids.insert(Id::as_str(id)) => {}
                _ => return Err(Finding::Failed(key)),
            }
        }
        Ok(ids)
    }

    pub(super) fn count(&self, record: &'a Reconcile, key: &'static str) -> Result<u64, Finding> {
        match self.fact(record, key)?.value {
            FactValue::Int(value) => u64::try_from(value.get()).map_err(|_| Finding::Failed(key)),
            _ => Err(Finding::Failed(key)),
        }
    }

    pub(super) fn unchanged(
        &self,
        subject: &Subject,
        domain: Domain,
        keys: &[&'static str],
    ) -> Evaluation {
        let before = self.get(subject, domain, Stage::Before)?;
        let settled = self.get(subject, domain, Stage::Settled)?;
        for key in keys {
            self.fact(before, key)?;
            self.fact(settled, key)?;
        }
        match reconcile::retained(before, settled, keys) {
            Verdict::Pass => Ok(()),
            Verdict::Blocked => Err(Finding::Blocked("sandbox_external_inventory")),
            Verdict::Fail => Err(Finding::Failed("sandbox_external_inventory")),
        }
    }
}

fn source_matches(domain: Domain, source: Source) -> bool {
    matches!(
        (domain, source),
        (Domain::M, Source::MongoMajority)
            | (Domain::R, Source::Runtime | Source::K8sOperator)
            | (Domain::K, Source::K8sOperator)
            | (Domain::N, Source::NyxidAudit)
            | (Domain::G, Source::CmaegAudit)
    )
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod rollback_tests;
