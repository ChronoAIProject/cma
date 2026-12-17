use super::*;
use crate::alv2::evidence::source::{
    attempt_claim, fault_claim, measurement_claim, reconcile_claim, ClockCalibration,
    ObservationScope, SourceRecord,
};
use serde_json::{json, Value};
use std::{collections::BTreeMap, fs, path::Path};

/// Materialize the diagnostic through the same source-record contract used by intake.
pub(super) fn materialize(
    root: &Path,
    manifest: &Manifest,
    manifest_sha256: &Sha,
    plan: &PlanCase,
    sample_id: Id,
    mut result: OperationResult,
) -> OperationResult {
    let sample = &mut result.sample;
    let subject_id = |reference: &Id| id(&format!("{sample_id}-{reference}"));
    let fixture = manifest
        .fixtures
        .iter()
        .find(|fixture| fixture.fixture_id == plan.fixture_id)
        .unwrap();
    sample.manifest_sha256 = manifest_sha256.clone();
    sample.run_id = manifest.run_id.clone();
    sample.sample_id = sample_id.clone();
    sample.case_id = plan.case_id.clone();
    sample.population = plan.population.clone();
    sample.fixture_id = plan.fixture_id.clone();
    for subject in &mut sample.subjects {
        subject.subject_ref = subject_id(&subject.subject_ref);
        subject.parent_ref = subject.parent_ref.as_ref().map(subject_id);
        subject.owner_ref = fixture.owner_ref.clone();
    }
    let sample_scope = ObservationScope::for_sample(manifest, sample, sample.subjects.clone());
    let subject_scope = |reference: &Id| {
        let mut scope = sample_scope.clone();
        scope
            .subjects
            .retain(|subject| subject.subject_ref == *reference);
        assert_eq!(scope.subjects.len(), 1);
        scope
    };
    let mut sources = Sources {
        records: BTreeMap::new(),
        clocks: &manifest.clocks,
        sample_id: &sample_id,
    };
    let mut observations = |scope: &ObservationScope,
                            events: &mut BTreeMap<String, Event>,
                            facts: &mut BTreeMap<String, Fact>,
                            measures: &mut BTreeMap<String, Measure>| {
        for (name, event) in events {
            sources.event(scope, name, event);
        }
        sources.facts(scope, facts);
        for (name, measure) in measures {
            sources.rebase_event(&mut measure.start);
            sources.rebase_event(&mut measure.end);
            let elapsed =
                sample_latency(&measure.start.at, &measure.end.at, sources.clocks).unwrap();
            measure.value = ns(u128::try_from(elapsed.upper_ns).unwrap());
            let claim = measurement_claim(measure);
            sources.claim(
                scope,
                &mut measure.witness,
                format!("measure:{name}"),
                claim,
            );
        }
    };
    observations(
        &sample_scope,
        &mut sample.events,
        &mut sample.facts,
        &mut sample.measurements,
    );
    for observation in &mut sample.subject_observations {
        observation.subject_ref = subject_id(&observation.subject_ref);
        observations(
            &subject_scope(&observation.subject_ref),
            &mut observation.events,
            &mut observation.facts,
            &mut observation.measurements,
        );
    }
    for attempt in &mut sample.attempts {
        attempt.attempt_id = subject_id(&attempt.attempt_id);
        attempt.subject_ref = subject_id(&attempt.subject_ref);
        let clock = sources.clock(&attempt.witness);
        rebase_stamp(&mut attempt.dispatch, clock);
        if let Some(finished) = &mut attempt.finished {
            rebase_stamp(finished, clock);
        }
        let claim = attempt_claim(attempt);
        sources.claim(
            &subject_scope(&attempt.subject_ref),
            &mut attempt.witness,
            format!("attempt:{}", attempt.attempt_id),
            claim,
        );
    }
    sample.reconcile_ids.clear();
    for record in &mut result.reconciliation {
        record.manifest_sha256 = manifest_sha256.clone();
        record.run_id = manifest.run_id.clone();
        record.sample_id = sample_id.clone();
        record.case_id = plan.case_id.clone();
        record.reconcile_id = subject_id(&record.reconcile_id);
        record.subject_ref = subject_id(&record.subject_ref);
        record.scope_ref = subject_id(&record.scope_ref);
        sample.reconcile_ids.push(record.reconcile_id.clone());
        let scope = subject_scope(&record.subject_ref);
        let claim = reconcile_claim(record);
        sources.claim(
            &scope,
            &mut record.witness,
            format!("reconcile:{}", record.reconcile_id),
            claim,
        );
        sources.facts(&scope, &mut record.facts);
    }
    sample.fault_ids.clear();
    for fault in &mut result.faults {
        fault.manifest_sha256 = manifest_sha256.clone();
        fault.run_id = manifest.run_id.clone();
        fault.sample_id = sample_id.clone();
        fault.case_id = plan.case_id.clone();
        fault.fixture_ref = plan.fixture_id.clone();
        fault.fault_id = subject_id(&fault.fault_id);
        fault.scope_ref = subject_id(&fault.scope_ref);
        fault.operator_ref = manifest.operator_ref.clone();
        fault.subject_refs = fault.subject_refs.iter().map(subject_id).collect();
        sample.fault_ids.push(fault.fault_id.clone());
        let mut scope = sample_scope.clone();
        scope
            .subjects
            .retain(|subject| fault.subject_refs.contains(&subject.subject_ref));
        sources.event(&scope, "fault_begin", &mut fault.begin);
        sources.event(&scope, "fault_observed", fault.observed.as_mut().unwrap());
        sources.event(&scope, "fault_end", fault.end.as_mut().unwrap());
        let claim = fault_claim(fault);
        let observed = fault.observed.as_mut().unwrap();
        sources.claim(
            &scope,
            &mut observed.witness,
            format!("fault:{}", fault.fault_id),
            claim,
        );
        fault.evidence_refs = vec![observed.witness.artifact.clone()];
    }
    let digests = sources.write(root);
    // Every cloned endpoint, fact and record receives the exact digest of its source.
    let mut document = json!([result.sample, result.faults, result.reconciliation]);
    bind_artifact_digests(&mut document, &digests);
    let (sample, faults, reconciliation) = serde_json::from_value(document).unwrap();
    OperationResult {
        sample,
        faults,
        reconciliation,
    }
}

struct Sources<'a> {
    records: BTreeMap<String, SourceRecord>,
    clocks: &'a [Clock],
    sample_id: &'a Id,
}

impl Sources<'_> {
    fn clock(&self, witness: &Witness) -> &Clock {
        self.clocks
            .iter()
            .find(|clock| clock.id == witness.at.clock_id && clock.source == witness.source)
            .or_else(|| {
                self.clocks
                    .iter()
                    .find(|clock| clock.source == witness.source)
            })
            .unwrap_or_else(|| panic!("missing fixture clock for {:?}", witness.source))
    }

    fn rebase_event(&self, event: &mut Event) {
        let clock = self.clock(&event.witness);
        rebase_stamp(&mut event.at, clock);
        rebase_stamp(&mut event.witness.at, clock);
        event.witness.source_ref = clock.incarnation_ref.clone();
        self.namespace(&mut event.witness);
    }

    fn namespace(&self, witness: &mut Witness) {
        let prefix = format!("artifacts/{}/", self.sample_id);
        if !witness.artifact.path.starts_with(&prefix) {
            let basename = witness.artifact.path.strip_prefix("artifacts/").unwrap();
            witness.artifact.path = format!("{prefix}{basename}");
        }
    }

    fn claim(
        &mut self,
        scope: &ObservationScope,
        witness: &mut Witness,
        key: String,
        value: Value,
    ) {
        let clock = self.clock(witness);
        rebase_stamp(&mut witness.at, clock);
        witness.source_ref = clock.incarnation_ref.clone();
        self.namespace(witness);
        let locator = witness.artifact.locator.clone().unwrap();
        let record = self
            .records
            .entry(witness.artifact.path.clone())
            .or_insert_with(|| SourceRecord {
                locator: locator.clone(),
                scope: scope.clone(),
                source: witness.source,
                source_ref: witness.source_ref.clone(),
                observed_at: witness.at.clone(),
                claims: BTreeMap::new(),
            });
        assert_eq!(&record.scope, scope);
        assert_eq!(record.locator, locator);
        assert_eq!(record.source, witness.source);
        assert_eq!(record.source_ref, witness.source_ref);
        assert_eq!(record.observed_at, witness.at);
        if let Some(previous) = record.claims.insert(key, value.clone()) {
            assert_eq!(previous, value);
        }
    }

    fn event(&mut self, scope: &ObservationScope, name: &str, event: &mut Event) {
        self.rebase_event(event);
        self.claim(
            scope,
            &mut event.witness,
            format!("event:{name}"),
            json!({"event_at": event.at}),
        );
    }

    fn facts(&mut self, scope: &ObservationScope, facts: &mut BTreeMap<String, Fact>) {
        for (name, fact) in facts {
            self.claim(
                scope,
                &mut fact.witness,
                format!("fact:{name}"),
                json!(fact.value),
            );
        }
    }

    fn write(self, root: &Path) -> BTreeMap<String, Sha> {
        self.records
            .into_iter()
            .map(|(path, record)| {
                let bytes = serde_json::to_vec(&record).unwrap();
                let target = root.join(&path);
                fs::create_dir_all(target.parent().unwrap()).unwrap();
                fs::write(target, &bytes).unwrap();
                (path, digest(&bytes))
            })
            .collect()
    }
}

fn rebase_stamp(stamp: &mut Stamp, clock: &Clock) {
    stamp.clock_id = clock.id.clone();
    stamp.uncertainty_ns = stamp
        .uncertainty_ns
        .max(clock.resolution_ns)
        .max(clock.alignment_error_ns);
}

fn bind_artifact_digests(value: &mut Value, digests: &BTreeMap<String, Sha>) {
    match value {
        Value::Object(fields) => {
            if let Some(sha) = fields
                .get("path")
                .and_then(Value::as_str)
                .and_then(|path| digests.get(path))
            {
                assert!(fields.insert("sha256".into(), json!(sha)).is_some());
            } else {
                for value in fields.values_mut() {
                    bind_artifact_digests(value, digests);
                }
            }
        }
        Value::Array(items) => {
            for item in items {
                bind_artifact_digests(item, digests);
            }
        }
        _ => {}
    }
}

pub(super) fn populate_manifest(root: &Path, manifest: &mut Manifest) {
    use crate::alv2::{
        config::ReplicaIdentity,
        evidence::tests::{migration, operator_status},
    };
    let migration = migration(manifest);
    write_manifest_artifact(root, &mut manifest.preflight.migration_ref, &migration);
    let status = operator_status(manifest);
    write_manifest_artifact(root, &mut manifest.preflight.operator_status_ref, &status);
    for replica in &mut manifest.replicas {
        let identity = ReplicaIdentity {
            locator: replica.build_ref.locator.clone().unwrap(),
            operator_ref: manifest.operator_ref.clone(),
            origin_sha256: digest(replica.r#ref.as_str().as_bytes()),
            observation_public_key: digest(b"synthetic public key"),
            run_id: manifest.run_id.clone(),
            candidate_commit: manifest.candidate_commit.clone(),
            lane: manifest.lane,
            replica_ref: replica.r#ref.clone(),
            process_ref: replica.process_ref.clone(),
            image_digest: replica.image_digest.clone(),
            ready: true,
        };
        write_manifest_artifact(root, &mut replica.build_ref, &identity);
    }
    for index in 0..manifest.clocks.len() {
        let clock = &manifest.clocks[index];
        let calibration = ClockCalibration::for_clock(
            manifest,
            clock,
            clock.calibration_ref.locator.clone().unwrap(),
        );
        write_manifest_artifact(
            root,
            &mut manifest.clocks[index].calibration_ref,
            &calibration,
        );
    }
    write_remaining_manifest_artifacts(root, &json!(manifest));
}

fn write_manifest_artifact(root: &Path, artifact: &mut Artifact, value: &impl serde::Serialize) {
    let bytes = serde_json::to_vec(value).unwrap();
    artifact.sha256 = digest(&bytes);
    let target = root.join(&artifact.path);
    fs::create_dir_all(target.parent().unwrap()).unwrap();
    fs::write(target, bytes).unwrap();
}

fn write_remaining_manifest_artifacts(root: &Path, value: &Value) {
    match value {
        Value::Object(fields) => {
            if let Some(path) = fields.get("path").and_then(Value::as_str) {
                let target = root.join(path);
                if !target.exists() {
                    let bytes = target.file_stem().unwrap().to_str().unwrap().as_bytes();
                    assert_eq!(fields["sha256"], json!(digest(bytes)));
                    fs::create_dir_all(target.parent().unwrap()).unwrap();
                    fs::write(&target, bytes).unwrap();
                }
            } else {
                for value in fields.values() {
                    write_remaining_manifest_artifacts(root, value);
                }
            }
        }
        Value::Array(items) => {
            for item in items {
                write_remaining_manifest_artifacts(root, item);
            }
        }
        _ => {}
    }
}
