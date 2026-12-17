use super::{
    source::{ObservationScope, Resolver},
    validate_stamp, Error, Result,
};
use crate::alv2::types::*;
use serde::Serialize;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

fn require(condition: bool, message: &'static str) -> Result<()> {
    if condition {
        Ok(())
    } else {
        Err(Error::Invalid(message))
    }
}

fn unique<T: Ord>(values: impl IntoIterator<Item = T>) -> bool {
    let mut seen = BTreeSet::new();
    values.into_iter().all(|value| seen.insert(value))
}

pub fn validate_manifest(manifest: &Manifest) -> Result<()> {
    require(
        !manifest.images.is_empty()
            && manifest.replicas.len() >= 3
            && !manifest.clocks.is_empty()
            && !manifest.fixtures.is_empty()
            && !manifest.cases.is_empty(),
        "manifest cardinality",
    )?;
    require(
        manifest.policy.nearest_rank
            && manifest.policy.min_sla_attempts.get() == 100
            && manifest.policy.min_fault_trials.get() == 3
            && manifest.policy.min_live_realism_per_row.get() == 1,
        "manifest policy",
    )?;
    require(
        unique(manifest.replicas.iter().map(|r| &r.r#ref))
            && unique(manifest.replicas.iter().map(|r| &r.process_ref))
            && unique(manifest.clocks.iter().map(|c| &c.id))
            && unique(manifest.fixtures.iter().map(|f| &f.fixture_id))
            && unique(manifest.cases.iter().map(|c| &c.case_id)),
        "duplicate manifest identity",
    )?;
    require(
        unique(
            manifest
                .cases
                .iter()
                .map(|c| (c.row_id, &c.variant, &c.population, c.class, c.ordinal)),
        ),
        "duplicate planned ordinal",
    )?;
    for case in &manifest.cases {
        require(
            manifest
                .fixtures
                .iter()
                .any(|fixture| fixture.fixture_id == case.fixture_id),
            "unknown case fixture",
        )?;
        require(
            unique(case.expected_fault_kinds.iter()),
            "duplicate planned fault kind",
        )?;
    }
    for (row, metrics) in &manifest.strict_redlines_ms {
        require(
            row.starts_with("8.")
                && matches!(row.as_bytes().get(2), Some(b'1' | b'2' | b'3'))
                && row.as_bytes().get(3) == Some(&b'-')
                && row.len() > 4
                && row[4..]
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
                && metrics.values().all(|n| n.is_finite() && *n >= 0.0),
            "redline schema",
        )?;
    }
    Ok(())
}

pub(super) fn scan_artifacts<T: Serialize>(
    value: &T,
    artifacts: &mut BTreeMap<String, Artifact>,
) -> Result<()> {
    fn scan(value: &Value, artifacts: &mut BTreeMap<String, Artifact>) -> Result<()> {
        match value {
            Value::Object(map) => {
                if map.contains_key("path")
                    && map.contains_key("sha256")
                    && map.contains_key("locator")
                {
                    let artifact: Artifact = serde_json::from_value(value.clone())
                        .map_err(|_| Error::Invalid("artifact"))?;
                    if let Some(previous) = artifacts.get(&artifact.path) {
                        require(
                            previous.sha256 == artifact.sha256,
                            "conflicting artifact path",
                        )?;
                    } else {
                        artifacts.insert(artifact.path.clone(), artifact);
                    }
                }
                for value in map.values() {
                    scan(value, artifacts)?;
                }
            }
            Value::Array(values) => {
                for value in values {
                    scan(value, artifacts)?;
                }
            }
            _ => {}
        }
        Ok(())
    }
    scan(
        &serde_json::to_value(value).map_err(|_| Error::Invalid("serialization"))?,
        artifacts,
    )
}

fn validate_fact(value: &FactValue) -> Result<()> {
    if let FactValue::Array(items) = value {
        require(
            items.iter().all(|item| matches!(item, FactItem::Id(_)))
                || items.iter().all(|item| matches!(item, FactItem::Int(_))),
            "heterogeneous fact array",
        )?;
    }
    Ok(())
}

fn key(value: &str) -> bool {
    value.len() <= 96
        && value.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
        && value
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

fn witness(witness: &Witness, clocks: &[Clock]) -> Result<()> {
    validate_stamp(&witness.at, clocks)?;
    let clock = clocks
        .iter()
        .find(|c| c.id == witness.at.clock_id)
        .expect("validated stamp");
    require(
        clock.source == witness.source && clock.incarnation_ref == witness.source_ref,
        "witness clock/source binding",
    )
}

fn event(event: &Event, clocks: &[Clock]) -> Result<()> {
    validate_stamp(&event.at, clocks)?;
    witness(&event.witness, clocks)?;
    let elapsed = super::sample_latency(&event.at, &event.witness.at, clocks)?;
    require(
        elapsed.upper_ns >= 0,
        "event follows its source observation",
    )
}

fn facts(facts: &BTreeMap<String, Fact>, clocks: &[Clock]) -> Result<()> {
    for (name, fact) in facts {
        require(key(name), "fact key")?;
        validate_fact(&fact.value)?;
        witness(&fact.witness, clocks)?;
    }
    Ok(())
}

fn observations(
    events: &BTreeMap<String, Event>,
    measures: &BTreeMap<String, Measure>,
    fact_map: &BTreeMap<String, Fact>,
    clocks: &[Clock],
    resolver: &mut Resolver<'_>,
    scope: &ObservationScope,
) -> Result<()> {
    for (name, observation) in events {
        require(key(name), "event key")?;
        event(observation, clocks)?;
        resolver.event(scope, Some(name), observation)?;
    }
    for (name, measure) in measures {
        require(key(name), "measurement key")?;
        event(&measure.start, clocks)?;
        event(&measure.end, clocks)?;
        witness(&measure.witness, clocks)?;
        resolver.measure(scope, name, measure)?;
        let bounds = super::sample_latency(&measure.start.at, &measure.end.at, clocks)?;
        let value = measure.value.get() as i128;
        require(
            bounds.lower_ns <= value && value <= bounds.upper_ns,
            "measurement contradicts stamps",
        )?;
    }
    facts(fact_map, clocks)?;
    for (name, fact) in fact_map {
        resolver.fact(scope, name, fact)?;
    }
    Ok(())
}

pub(super) struct Index<'a> {
    manifest: &'a Manifest,
    sha: &'a Sha,
    seen: BTreeSet<Id>,
    cases: BTreeSet<Id>,
    clocks: BTreeMap<Id, Clock>,
}

impl<'a> Index<'a> {
    pub(super) fn new(manifest: &'a Manifest, sha: &'a Sha) -> Self {
        Self {
            manifest,
            sha,
            seen: BTreeSet::new(),
            cases: BTreeSet::new(),
            clocks: manifest
                .clocks
                .iter()
                .cloned()
                .map(|c| (c.id.clone(), c))
                .collect(),
        }
    }

    fn insert_id(&mut self, id: &Id) -> Result<()> {
        require(self.seen.insert(id.clone()), "duplicate record identity")
    }

    pub(super) fn insert(
        &mut self,
        sample: &Sample,
        faults: &[&Fault],
        records: &[&Reconcile],
        resolver: &mut Resolver<'_>,
    ) -> Result<()> {
        let case = self
            .manifest
            .cases
            .iter()
            .find(|c| c.case_id == sample.case_id)
            .ok_or(Error::Invalid("unplanned primary sample"))?;
        require(
            sample.schema_version == self.manifest.schema_version
                && sample.run_id == self.manifest.run_id
                && &sample.manifest_sha256 == self.sha
                && sample.row == case.row_id
                && sample.variant == case.variant
                && sample.population == case.population
                && sample.class == case.class
                && sample.fixture_id == case.fixture_id,
            "sample scope",
        )?;
        require(
            self.cases.insert(case.case_id.clone()),
            "duplicate primary sample",
        )?;
        self.insert_id(&sample.sample_id)?;
        for clock in &sample.observed_clocks {
            resolver.clock(self.manifest, clock)?;
            if let Some(prior) = self.clocks.get(&clock.id) {
                require(prior == clock, "contradictory clock descriptor")?;
            } else {
                self.clocks.insert(clock.id.clone(), clock.clone());
            }
        }
        let clocks: Vec<_> = self
            .manifest
            .clocks
            .iter()
            .chain(&sample.observed_clocks)
            .cloned()
            .collect();
        let subject_ids: BTreeSet<_> = sample.subjects.iter().map(|s| &s.subject_ref).collect();
        let fixture = self
            .manifest
            .fixtures
            .iter()
            .find(|f| f.fixture_id == case.fixture_id)
            .expect("validated fixture");
        for subject in &sample.subjects {
            self.insert_id(&subject.subject_ref)?;
            require(
                subject.owner_ref == fixture.owner_ref || subject.role == SubjectRole::Control,
                "subject fixture scope",
            )?;
            require(
                subject
                    .parent_ref
                    .as_ref()
                    .is_none_or(|id| id != &subject.subject_ref && subject_ids.contains(id)),
                "subject parent",
            )?;
        }
        for attempt in &sample.attempts {
            self.insert_id(&attempt.attempt_id)?;
            require(
                subject_ids.contains(&attempt.subject_ref),
                "attempt subject",
            )?;
            validate_stamp(&attempt.dispatch, &clocks)?;
            if let Some(finished) = &attempt.finished {
                validate_stamp(finished, &clocks)?;
            }
            if let Some(status) = attempt.http_status {
                require((100..=599).contains(&status), "HTTP status")?;
            }
            witness(&attempt.witness, &clocks)?;
            let subject = sample
                .subjects
                .iter()
                .find(|subject| subject.subject_ref == attempt.subject_ref)
                .expect("checked subject");
            let scope = ObservationScope::for_sample(self.manifest, sample, vec![subject.clone()]);
            resolver.attempt(&scope, attempt)?;
        }
        require(
            unique(sample.attempts.iter().map(|a| (&a.subject_ref, a.ordinal))),
            "duplicate attempt ordinal",
        )?;
        let sample_scope =
            ObservationScope::for_sample(self.manifest, sample, sample.subjects.clone());
        observations(
            &sample.events,
            &sample.measurements,
            &sample.facts,
            &clocks,
            resolver,
            &sample_scope,
        )?;
        require(
            unique(sample.subject_observations.iter().map(|s| &s.subject_ref)),
            "duplicate subject observations",
        )?;
        for observation in &sample.subject_observations {
            require(
                subject_ids.contains(&observation.subject_ref),
                "observation subject",
            )?;
            let subject = sample
                .subjects
                .iter()
                .find(|subject| subject.subject_ref == observation.subject_ref)
                .expect("checked subject");
            let scope = ObservationScope::for_sample(self.manifest, sample, vec![subject.clone()]);
            observations(
                &observation.events,
                &observation.measurements,
                &observation.facts,
                &clocks,
                resolver,
                &scope,
            )?;
        }
        require(
            unique(sample.fault_ids.iter())
                && sample.fault_ids.iter().collect::<BTreeSet<_>>()
                    == faults.iter().map(|f| &f.fault_id).collect(),
            "linked faults",
        )?;
        require(
            unique(sample.reconcile_ids.iter())
                && sample.reconcile_ids.iter().collect::<BTreeSet<_>>()
                    == records.iter().map(|r| &r.reconcile_id).collect(),
            "linked reconciliation",
        )?;
        require(
            unique(
                records
                    .iter()
                    .map(|r| (&r.subject_ref, r.authority, r.stage)),
            ),
            "duplicate authority-stage record",
        )?;
        for fault in faults {
            self.insert_id(&fault.fault_id)?;
            require(
                fault.schema_version == sample.schema_version
                    && fault.run_id == sample.run_id
                    && fault.manifest_sha256 == sample.manifest_sha256
                    && fault.case_id == sample.case_id
                    && fault.row == sample.row
                    && fault.sample_id == sample.sample_id
                    && fault.operator_ref == self.manifest.operator_ref
                    && fault.fixture_ref == sample.fixture_id
                    && case.expected_fault_kinds.contains(&fault.kind),
                "fault scope",
            )?;
            require(
                !fault.subject_refs.is_empty()
                    && unique(fault.subject_refs.iter())
                    && fault.subject_refs.iter().all(|id| subject_ids.contains(id))
                    && !fault.evidence_refs.is_empty(),
                "fault coverage",
            )?;
            let subjects = sample
                .subjects
                .iter()
                .filter(|subject| fault.subject_refs.contains(&subject.subject_ref))
                .cloned()
                .collect();
            let scope = ObservationScope::for_sample(self.manifest, sample, subjects);
            resolver.fault(&scope, fault)?;
            event(&fault.begin, &clocks)?;
            if let Some(observed) = &fault.observed {
                event(observed, &clocks)?;
            }
            if let Some(end) = &fault.end {
                event(end, &clocks)?;
            }
        }
        for record in records {
            self.insert_id(&record.reconcile_id)?;
            require(
                record.schema_version == sample.schema_version
                    && record.run_id == sample.run_id
                    && record.manifest_sha256 == sample.manifest_sha256
                    && record.case_id == sample.case_id
                    && record.row == sample.row
                    && record.sample_id == sample.sample_id
                    && subject_ids.contains(&record.subject_ref),
                "reconciliation scope",
            )?;
            require(
                unique(record.included_refs.iter())
                    && unique(record.excluded_refs.iter())
                    && !record
                        .included_refs
                        .iter()
                        .any(|id| record.excluded_refs.contains(id)),
                "reconciliation inventory",
            )?;
            witness(&record.witness, &clocks)?;
            facts(&record.facts, &clocks)?;
            let subject = sample
                .subjects
                .iter()
                .find(|subject| subject.subject_ref == record.subject_ref)
                .expect("checked subject");
            let scope = ObservationScope::for_sample(self.manifest, sample, vec![subject.clone()]);
            resolver.reconcile(&scope, record)?;
            for value in record.observed.values().chain(record.expected.values()) {
                validate_fact(value)?;
            }
        }
        Ok(())
    }
}
