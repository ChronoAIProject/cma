//! Source-bound synthetic sandbox bundles for the importer tests.

use super::{
    definitions,
    fixtures::{bind_reconciliation, bind_source, manifest_with_source_clocks},
};
use crate::alv2::{
    evidence::{
        digest, sample_for_case,
        source::{fault_claim, measurement_claim, ObservationScope},
        tests::{artifact, id, ns, stamp},
    },
    reconcile::DOMAINS,
    types::{
        CaseClass, Coverage, Domain, Event, Execution, Fact, FactItem, FactValue, Fault, FaultKind,
        FaultPhase, FaultStatus, Int, Manifest, Measure, MeasureUnit, OperationResult, Reconcile,
        ReconcileStatus, Sample, Source, Stage, Subject, SubjectRole, Witness,
    },
};
use serde_json::json;
use std::{collections::BTreeMap, path::Path};

pub(super) const SECOND: u128 = 1_000_000_000;
pub(super) const MILLI: u128 = 1_000_000;
const STAGES: [Stage; 4] = [
    Stage::Before,
    Stage::Terminal,
    Stage::Settled,
    Stage::Followup,
];

pub(super) fn ids(values: &[&str]) -> FactValue {
    FactValue::Array(values.iter().map(|value| FactItem::Id(id(value))).collect())
}

pub(super) fn val(value: &str) -> FactValue {
    FactValue::Id(id(value))
}

pub(super) fn int(value: i64) -> FactValue {
    FactValue::Int(Int::new(value).unwrap())
}

pub(super) fn yes(value: bool) -> FactValue {
    FactValue::Bool(value)
}

fn source_of(domain: Domain) -> Source {
    match domain {
        Domain::M => Source::MongoMajority,
        Domain::R => Source::Runtime,
        Domain::K => Source::K8sOperator,
        Domain::N => Source::NyxidAudit,
        Domain::G => Source::CmaegAudit,
    }
}

pub(super) struct Bundle<'r> {
    pub(super) root: &'r Path,
    pub(super) manifest: Manifest,
    pub(super) sample: Sample,
    facts: BTreeMap<(String, Domain, Stage), Vec<(String, FactValue)>>,
    faults: Vec<Fault>,
}

impl<'r> Bundle<'r> {
    /// Plan the first manifest case as the named catalog case.
    pub(super) fn new(root: &'r Path, variant: &str, class: CaseClass) -> Self {
        let mut manifest = manifest_with_source_clocks(root);
        let case = definitions()
            .iter()
            .find(|case| case.variant == variant && case.class == class)
            .unwrap();
        let plan = &mut manifest.cases[0];
        plan.row_id = case.row;
        plan.variant = id(case.variant);
        plan.population = id(case.variant);
        plan.class = case.class;
        plan.expected_fault_kinds = case.expected_fault_kinds.to_vec();
        plan.scenario_offset_tolerance_ns = ns(5 * MILLI);
        let start = Self::stamp_for(&manifest, Source::Runner, 0);
        let sample = sample_for_case(
            &manifest,
            &digest(b"manifest"),
            &manifest.cases[0],
            id("sample"),
            &start.at,
            Execution::Completed,
            id("completed"),
        )
        .unwrap();
        Self {
            root,
            manifest,
            sample,
            facts: BTreeMap::new(),
            faults: Vec::new(),
        }
    }

    fn stamp_for(manifest: &Manifest, source: Source, nanos: u128) -> Witness {
        let clock = manifest
            .clocks
            .iter()
            .find(|clock| clock.source == source)
            .unwrap();
        let seconds = nanos / SECOND;
        let utc = format!(
            "2026-01-01T00:{:02}:{:02}.{:09}Z",
            seconds / 60,
            seconds % 60,
            nanos % SECOND
        );
        Witness {
            source,
            source_ref: clock.incarnation_ref.clone(),
            at: stamp(clock.id.as_str(), &utc, Some(nanos), 1),
            artifact: artifact("unbound"),
        }
    }

    fn witness(&self, reference: &str, source: Source, nanos: u128) -> Witness {
        let mut witness = Self::stamp_for(&self.manifest, source, nanos);
        witness.artifact = artifact(&format!("{}-{reference}", self.sample.sample_id));
        witness
    }

    fn scope(&self) -> ObservationScope {
        ObservationScope::for_sample(&self.manifest, &self.sample, self.sample.subjects.clone())
    }

    pub(super) fn subject(&mut self, name: &str, role: SubjectRole, operation: Option<&str>) {
        self.sample.subjects.push(Subject {
            subject_ref: id(name),
            role,
            owner_ref: id("owner"),
            resource_ref: id(name),
            operation_ref: operation.map(id),
            parent_ref: None,
            original_request_sha256: Some(digest(name.as_bytes())),
        });
    }

    /// Set facts for one authority record of a subject at the given stages.
    pub(super) fn set(
        &mut self,
        subject: &str,
        domain: Domain,
        stages: &[Stage],
        facts: &[(&str, FactValue)],
    ) {
        for &stage in stages {
            let entry = self
                .facts
                .entry((subject.into(), domain, stage))
                .or_default();
            for (key, value) in facts {
                entry.retain(|(existing, _)| existing != key);
                entry.push(((*key).into(), value.clone()));
            }
        }
    }

    pub(super) fn event(&mut self, name: &str, source: Source, nanos: u128) {
        let mut witness = self.witness(&format!("event-{name}"), source, nanos);
        let at = witness.at.clone();
        let scope = self.scope();
        bind_source(
            self.root,
            &scope,
            &mut witness,
            BTreeMap::from([(format!("event:{name}"), json!({"event_at": at}))]),
        );
        self.sample
            .events
            .insert(name.into(), Event { at, witness });
    }

    /// Record the measurement between two events from their own stamps.
    pub(super) fn measure(&mut self, key: &str, start: &str, end: &str) {
        let start = self.sample.events[start].clone();
        let end = self.sample.events[end].clone();
        let value = end.at.mono_ns.unwrap().get() - start.at.mono_ns.unwrap().get();
        let mut measure = Measure {
            value: ns(value),
            unit: MeasureUnit::Ns,
            start,
            end: end.clone(),
            witness: self.witness(&format!("measure-{key}"), Source::Runner, 0),
        };
        measure.witness.at = end.at;
        let claim = measurement_claim(&measure);
        let scope = self.scope();
        bind_source(
            self.root,
            &scope,
            &mut measure.witness,
            BTreeMap::from([(format!("measure:{key}"), claim)]),
        );
        self.sample.measurements.insert(key.into(), measure);
    }

    pub(super) fn fact(&mut self, key: &str, value: FactValue, source: Source) {
        let mut witness = self.witness(&format!("fact-{key}"), source, SECOND);
        let scope = self.scope();
        bind_source(
            self.root,
            &scope,
            &mut witness,
            BTreeMap::from([(format!("fact:{key}"), json!(value))]),
        );
        self.sample
            .facts
            .insert(key.into(), Fact { value, witness });
    }

    pub(super) fn fault(&mut self, kind: FaultKind, subjects: &[&str]) {
        let witness = self.witness(&format!("fault-{kind:?}"), Source::K8sOperator, MILLI);
        let event = Event {
            at: witness.at.clone(),
            witness,
        };
        let sample = &self.sample;
        let mut fault = Fault {
            schema_version: sample.schema_version,
            run_id: sample.run_id.clone(),
            manifest_sha256: sample.manifest_sha256.clone(),
            case_id: sample.case_id.clone(),
            sample_id: sample.sample_id.clone(),
            fault_id: id(&format!("{}-fault-{}", sample.sample_id, self.faults.len())),
            kind,
            subject_refs: subjects.iter().map(|subject| id(subject)).collect(),
            operator_ref: self.manifest.operator_ref.clone(),
            scope_ref: id("fault-scope"),
            fixture_ref: sample.fixture_id.clone(),
            status: FaultStatus::Observed,
            begin: event.clone(),
            observed: Some(event),
            end: None,
            outcome_code: id("observed"),
            evidence_refs: vec![],
            restoration_ref: None,
            row: sample.row,
            utc: sample.utc.clone(),
            mono_ns: sample.mono_ns,
            action: id("operator_fixture"),
            phase: FaultPhase::Final,
        };
        let scope = self.scope();
        let claims = BTreeMap::from([(format!("fault:{}", fault.fault_id), fault_claim(&fault))]);
        bind_source(self.root, &scope, &mut fault.begin.witness, claims);
        fault.observed = Some(fault.begin.clone());
        self.sample.fault_ids.push(fault.fault_id.clone());
        self.faults.push(fault);
    }

    /// Bind every subject's five authority records at all four stages.
    pub(super) fn finish(mut self) -> (Manifest, OperationResult) {
        let mut records = Vec::new();
        for subject in self.sample.subjects.clone() {
            let scope =
                ObservationScope::for_sample(&self.manifest, &self.sample, vec![subject.clone()]);
            for stage in STAGES {
                for domain in DOMAINS {
                    let label = format!("{}-{domain:?}-{stage:?}", subject.subject_ref);
                    let witness = self.witness(&label, source_of(domain), 59 * SECOND);
                    let mut facts = vec![("inventory_complete".to_string(), yes(true))];
                    facts.extend(
                        self.facts
                            .get(&(subject.subject_ref.to_string(), domain, stage))
                            .cloned()
                            .unwrap_or_default(),
                    );
                    let reconcile_id = id(&format!("r-{label}"));
                    self.sample.reconcile_ids.push(reconcile_id.clone());
                    let mut record = Reconcile {
                        schema_version: self.sample.schema_version,
                        run_id: self.sample.run_id.clone(),
                        manifest_sha256: self.sample.manifest_sha256.clone(),
                        case_id: self.sample.case_id.clone(),
                        sample_id: self.sample.sample_id.clone(),
                        reconcile_id,
                        subject_ref: subject.subject_ref.clone(),
                        stage,
                        coverage: Coverage::Complete,
                        scope_ref: id("scope"),
                        witness: witness.clone(),
                        included_refs: vec![subject.resource_ref.clone()],
                        excluded_refs: vec![],
                        facts: facts
                            .into_iter()
                            .map(|(key, value)| {
                                let witness = witness.clone();
                                (key, Fact { value, witness })
                            })
                            .collect(),
                        row: self.sample.row,
                        utc: witness.at.utc.clone(),
                        mono_ns: witness.at.mono_ns.unwrap(),
                        authority: domain,
                        status: ReconcileStatus::Observed,
                        expected: BTreeMap::new(),
                        observed: BTreeMap::new(),
                    };
                    bind_reconciliation(self.root, &scope, &mut record);
                    records.push(record);
                }
            }
        }
        (
            self.manifest,
            OperationResult {
                sample: self.sample,
                faults: self.faults,
                reconciliation: records,
            },
        )
    }
}
