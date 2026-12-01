//! Resolve sanitized, independently captured source observations by stable locator.
use super::{artifact_path, decode, digest, Error, Result, MAX_INPUT};
use crate::alv2::types::*;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ObservationScope {
    pub candidate_commit: Commit,
    pub lane: Lane,
    pub run_id: Id,
    pub manifest_sha256: Sha,
    pub row: Row,
    pub case_id: Id,
    pub sample_id: Id,
    pub fixture_id: Id,
    pub subjects: Vec<Subject>,
}

impl ObservationScope {
    pub fn for_sample(manifest: &Manifest, sample: &Sample, subjects: Vec<Subject>) -> Self {
        Self {
            candidate_commit: manifest.candidate_commit.clone(),
            lane: manifest.lane,
            run_id: sample.run_id.clone(),
            manifest_sha256: sample.manifest_sha256.clone(),
            row: sample.row,
            case_id: sample.case_id.clone(),
            sample_id: sample.sample_id.clone(),
            fixture_id: sample.fixture_id.clone(),
            subjects,
        }
    }

    fn matches(&self, expected: &Self) -> bool {
        self.candidate_commit == expected.candidate_commit
            && self.lane == expected.lane
            && self.run_id == expected.run_id
            && self.manifest_sha256 == expected.manifest_sha256
            && self.row == expected.row
            && self.case_id == expected.case_id
            && self.sample_id == expected.sample_id
            && self.fixture_id == expected.fixture_id
            && self.subjects.len() == expected.subjects.len()
            && self
                .subjects
                .iter()
                .all(|subject| expected.subjects.contains(subject))
            && self
                .subjects
                .iter()
                .map(|subject| &subject.subject_ref)
                .collect::<BTreeSet<_>>()
                .len()
                == self.subjects.len()
    }
}

/// Normalized extract from an authorized source. The independently pinned
/// bundle references its exact file digest and a specific record locator.
/// Claims use `fact:<name>`, `event:<name>`, `measure:<name>`, `attempt:<id>`,
/// `reconcile:<id>` and `fault:<id>` keys. Values are the observed projections
/// produced at that source, without self-referential artifact hashes.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SourceRecord {
    pub locator: Id,
    pub scope: ObservationScope,
    pub source: Source,
    pub source_ref: Id,
    pub observed_at: Stamp,
    pub claims: BTreeMap<String, Value>,
}

/// Clock calibration is captured independently of the case that discovers it.
/// The actual process incarnation is included even for dynamically seen clocks.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ClockCalibration {
    pub locator: Id,
    pub candidate_commit: Commit,
    pub lane: Lane,
    pub run_id: Id,
    pub operator_ref: Id,
    pub clock_id: Id,
    pub source: Source,
    pub incarnation_ref: Id,
    pub resolution_ns: Ns,
    pub alignment_error_ns: Ns,
}

impl ClockCalibration {
    pub fn for_clock(manifest: &Manifest, clock: &Clock, locator: Id) -> Self {
        Self {
            locator,
            candidate_commit: manifest.candidate_commit.clone(),
            lane: manifest.lane,
            run_id: manifest.run_id.clone(),
            operator_ref: manifest.operator_ref.clone(),
            clock_id: clock.id.clone(),
            source: clock.source,
            incarnation_ref: clock.incarnation_ref.clone(),
            resolution_ns: clock.resolution_ns,
            alignment_error_ns: clock.alignment_error_ns,
        }
    }
}

pub(super) struct Resolver<'a> {
    root: &'a Path,
    records: BTreeMap<String, (Sha, Vec<SourceRecord>)>,
}

impl<'a> Resolver<'a> {
    pub(super) fn new(root: &'a Path) -> Self {
        Self {
            root,
            records: BTreeMap::new(),
        }
    }

    pub(super) fn clock(&self, manifest: &Manifest, clock: &Clock) -> Result<()> {
        let locator = clock
            .calibration_ref
            .locator
            .as_ref()
            .ok_or(Error::Invalid("clock calibration locator"))?;
        let bytes = artifact_bytes(self.root, &clock.calibration_ref)?;
        let observed: ClockCalibration = decode(&bytes)?;
        if observed != ClockCalibration::for_clock(manifest, clock, locator.clone()) {
            return Err(Error::Invalid("clock calibration provenance"));
        }
        Ok(())
    }

    fn record(&mut self, scope: &ObservationScope, witness: &Witness) -> Result<&SourceRecord> {
        let artifact = &witness.artifact;
        let locator = artifact
            .locator
            .as_ref()
            .ok_or(Error::Invalid("source witness locator"))?;
        if !self.records.contains_key(&artifact.path) {
            let bytes = artifact_bytes(self.root, artifact)?;
            let records: Vec<SourceRecord> =
                if bytes.iter().find(|byte| !byte.is_ascii_whitespace()) == Some(&b'[') {
                    decode(&bytes)?
                } else if let Ok(record) = decode::<SourceRecord>(&bytes) {
                    vec![record]
                } else {
                    super::encoding::jsonl("source artifact", &bytes)?
                };
            let ids: BTreeSet<_> = records.iter().map(|record| &record.locator).collect();
            if ids.len() != records.len() {
                return Err(Error::Invalid("duplicate source locator"));
            }
            self.records
                .insert(artifact.path.clone(), (artifact.sha256.clone(), records));
        }
        let (sha, records) = &self.records[&artifact.path];
        if sha != &artifact.sha256 {
            return Err(Error::Invalid("source artifact digest"));
        }
        let record = records
            .iter()
            .find(|record| &record.locator == locator)
            .ok_or(Error::Invalid("unresolved source locator"))?;
        if !record.scope.matches(scope)
            || record.source != witness.source
            || record.source_ref != witness.source_ref
            || record.observed_at != witness.at
        {
            return Err(Error::Invalid("source observation provenance"));
        }
        Ok(record)
    }

    fn claim(
        &mut self,
        scope: &ObservationScope,
        witness: &Witness,
        key: &str,
        expected: Value,
    ) -> Result<()> {
        let record = self.record(scope, witness)?;
        if record.claims.get(key) != Some(&expected) {
            return Err(Error::Invalid("source observation value"));
        }
        Ok(())
    }

    pub(super) fn event(
        &mut self,
        scope: &ObservationScope,
        name: Option<&str>,
        event: &Event,
    ) -> Result<()> {
        let record = self.record(scope, &event.witness)?;
        let expected = json!({"event_at": event.at});
        let known = if let Some(name) = name {
            record.claims.get(&format!("event:{name}")) == Some(&expected)
        } else {
            record
                .claims
                .iter()
                .any(|(key, value)| key.starts_with("event:") && value == &expected)
        };
        if !known {
            return Err(Error::Invalid("source event stamp"));
        }
        Ok(())
    }

    pub(super) fn fact(&mut self, scope: &ObservationScope, name: &str, fact: &Fact) -> Result<()> {
        self.claim(
            scope,
            &fact.witness,
            &format!("fact:{name}"),
            json!(fact.value),
        )
    }

    pub(super) fn measure(
        &mut self,
        scope: &ObservationScope,
        name: &str,
        measure: &Measure,
    ) -> Result<()> {
        self.event(scope, None, &measure.start)?;
        self.event(scope, None, &measure.end)?;
        self.claim(
            scope,
            &measure.witness,
            &format!("measure:{name}"),
            measurement_claim(measure),
        )
    }

    pub(super) fn attempt(&mut self, scope: &ObservationScope, attempt: &Attempt) -> Result<()> {
        self.claim(
            scope,
            &attempt.witness,
            &format!("attempt:{}", attempt.attempt_id),
            attempt_claim(attempt),
        )
    }

    pub(super) fn reconcile(&mut self, scope: &ObservationScope, record: &Reconcile) -> Result<()> {
        self.claim(
            scope,
            &record.witness,
            &format!("reconcile:{}", record.reconcile_id),
            reconcile_claim(record),
        )?;
        for (name, fact) in &record.facts {
            self.fact(scope, name, fact)?;
        }
        Ok(())
    }

    pub(super) fn fault(&mut self, scope: &ObservationScope, fault: &Fault) -> Result<()> {
        let witness = fault.observed.as_ref().unwrap_or(&fault.begin);
        self.claim(
            scope,
            &witness.witness,
            &format!("fault:{}", fault.fault_id),
            fault_claim(fault),
        )?;
        self.event(scope, None, &fault.begin)?;
        if let Some(event) = &fault.observed {
            self.event(scope, None, event)?;
        }
        if let Some(event) = &fault.end {
            self.event(scope, None, event)?;
        }
        Ok(())
    }
}

fn artifact_bytes(root: &Path, artifact: &Artifact) -> Result<Vec<u8>> {
    let bytes = crate::config::bounded_read(&artifact_path(root, artifact)?, MAX_INPUT)?;
    if digest(&bytes) != artifact.sha256 {
        return Err(Error::Invalid("source artifact digest"));
    }
    Ok(bytes)
}

pub fn measurement_claim(measure: &Measure) -> Value {
    let endpoint = |event: &Event| json!({"at":event.at,"source":event.witness.source,"source_ref":event.witness.source_ref,"locator":event.witness.artifact.locator});
    json!({"value":measure.value,"unit":measure.unit,"start":endpoint(&measure.start),"end":endpoint(&measure.end)})
}

pub fn attempt_claim(attempt: &Attempt) -> Value {
    json!({"attempt_id":attempt.attempt_id,"ordinal":attempt.ordinal,"subject_ref":attempt.subject_ref,"replica_ref":attempt.replica_ref,"request_sha256":attempt.request_sha256,"logical_key_sha256":attempt.logical_key_sha256,"dispatch":attempt.dispatch,"finished":attempt.finished,"http_status":attempt.http_status,"outcome":attempt.outcome,"receipt_sha256":attempt.receipt_sha256,"resource_refs":attempt.resource_refs})
}

pub fn reconcile_claim(record: &Reconcile) -> Value {
    json!({"authority":record.authority,"stage":record.stage,"scope_ref":record.scope_ref,"coverage":record.coverage,"status":record.status,"included_refs":record.included_refs,"excluded_refs":record.excluded_refs,"utc":record.utc,"mono_ns":record.mono_ns,"observed":record.observed})
}

pub fn fault_claim(fault: &Fault) -> Value {
    json!({"kind":fault.kind,"subject_refs":fault.subject_refs,"operator_ref":fault.operator_ref,"scope_ref":fault.scope_ref,"fixture_ref":fault.fixture_ref,"status":fault.status,"outcome_code":fault.outcome_code,"begin":fault.begin.at,"observed":fault.observed.as_ref().map(|event|&event.at),"end":fault.end.as_ref().map(|event|&event.at),"utc":fault.utc,"mono_ns":fault.mono_ns,"action":fault.action,"phase":fault.phase})
}
