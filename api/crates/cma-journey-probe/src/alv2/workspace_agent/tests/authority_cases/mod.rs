use super::super::{assess, assess_manifest, catalog::rules, Rejection};
use crate::alv2::{
    evidence::{
        digest, sample_for_case, sample_latency,
        tests::{artifact, clock, id, manifest, ns, stamp},
    },
    types::*,
};

use Domain::*;
use Stage::*;
use SubjectRole::*;

struct Diagnostic {
    plan: PlanCase,
    data: OperationResult,
    clocks: Vec<Clock>,
}

fn source(domain: Domain) -> (Source, &'static str) {
    match domain {
        M => (Source::MongoMajority, "mongo"),
        R => (Source::Runtime, "runtime"),
        K => (Source::K8sOperator, "k8s"),
        N => (Source::NyxidAudit, "nyxid"),
        G => (Source::CmaegAudit, "gateway"),
    }
}

fn opaque(value: &str) -> FactValue {
    FactValue::Id(id(value))
}

fn set(values: &[&str]) -> FactValue {
    FactValue::Array(values.iter().map(|value| FactItem::Id(id(value))).collect())
}

fn int(value: i64) -> FactValue {
    FactValue::Int(Int::new(value).unwrap())
}

fn witness(source: Source, clock: &str, locator: &str, nanos: u128) -> Witness {
    let utc =
        time::OffsetDateTime::from_unix_timestamp_nanos(1_767_225_600_000_000_000 + nanos as i128)
            .unwrap()
            .format(&time::format_description::well_known::Rfc3339)
            .unwrap();
    Witness {
        source,
        source_ref: id(clock),
        at: stamp(clock, &utc, Some(nanos), 1),
        artifact: artifact(locator),
    }
}

fn event(witness: Witness) -> Event {
    Event {
        at: witness.at.clone(),
        witness,
    }
}

impl Diagnostic {
    fn new(variant: &str, class: CaseClass, resource: &str, operation: &str) -> Self {
        let mut manifest = manifest();
        let spec = rules()
            .iter()
            .find(|rule| rule.spec.variant == variant && rule.spec.class == class)
            .unwrap()
            .spec;
        let plan = &mut manifest.cases[0];
        plan.row_id = spec.row;
        plan.class = class;
        plan.variant = id(variant);
        plan.population = id(spec.population);
        plan.expected_fault_kinds = spec.expected_fault_kinds.to_vec();
        let plan = plan.clone();
        let clocks = [M, R, K, N, G].map(|domain| {
            let (source, name) = source(domain);
            clock(name, source)
        });
        let clocks = clocks
            .into_iter()
            .chain([
                clock("runner", Source::Runner),
                clock("operator", Source::Operator),
            ])
            .collect();
        let at = witness(Source::Runner, "runner", "initial", 0).at;
        let sample = sample_for_case(
            &manifest,
            &digest(b"synthetic manifest"),
            &plan,
            id("sample"),
            &at,
            Execution::Completed,
            id("completed"),
        )
        .unwrap();
        let mut result = Self {
            plan,
            data: OperationResult {
                sample,
                faults: Vec::new(),
                reconciliation: Vec::new(),
            },
            clocks,
        };
        result.subject(Primary, "primary", resource, operation, None);
        for kind in spec.expected_fault_kinds {
            result.fault(*kind);
        }
        result
    }

    fn subject(
        &mut self,
        role: SubjectRole,
        name: &str,
        resource: &str,
        operation: &str,
        parent: Option<&str>,
    ) {
        self.data.sample.subjects.push(Subject {
            subject_ref: id(name),
            role,
            owner_ref: id("owner"),
            resource_ref: id(resource),
            operation_ref: Some(id(operation)),
            parent_ref: parent.map(id),
            original_request_sha256: None,
        });
        for domain in [M, R, K, N, G] {
            for stage in [Before, Settled, Terminal, Followup] {
                let (kind, clock) = source(domain);
                let locator = format!("{name}-{domain:?}-{stage:?}");
                let offset = match stage {
                    Before => 1_000_000,
                    Terminal => 30_000_000,
                    Settled => 40_000_000,
                    Followup => 60_000_000,
                };
                let anchor = witness(kind, clock, &locator, offset);
                let mut facts = std::collections::BTreeMap::new();
                facts.insert(
                    "inventory_complete".into(),
                    Fact {
                        value: FactValue::Bool(true),
                        witness: anchor.clone(),
                    },
                );
                for key in match domain {
                    K => &["pod_ids", "claim_ids", "pvc_ids"][..],
                    N => &["active_key_ids", "issuance_ids", "reservation_ids"][..],
                    G => &["connection_ids", "active_binding_ids", "consumer_ids"][..],
                    _ => &[],
                } {
                    facts.insert(
                        (*key).into(),
                        Fact {
                            value: set(&[]),
                            witness: anchor.clone(),
                        },
                    );
                }
                if domain == N {
                    for key in ["charge_count", "refund_count"] {
                        facts.insert(
                            key.into(),
                            Fact {
                                value: int(0),
                                witness: anchor.clone(),
                            },
                        );
                    }
                }
                let sample = &mut self.data.sample;
                sample.reconcile_ids.push(id(&locator));
                self.data.reconciliation.push(Reconcile {
                    schema_version: sample.schema_version,
                    run_id: sample.run_id.clone(),
                    manifest_sha256: sample.manifest_sha256.clone(),
                    case_id: sample.case_id.clone(),
                    sample_id: sample.sample_id.clone(),
                    reconcile_id: id(&locator),
                    subject_ref: id(name),
                    stage,
                    coverage: Coverage::Complete,
                    scope_ref: id(name),
                    witness: anchor.clone(),
                    included_refs: vec![id(resource)],
                    excluded_refs: vec![],
                    facts,
                    row: sample.row,
                    utc: anchor.at.utc.clone(),
                    mono_ns: anchor.at.mono_ns.unwrap(),
                    authority: domain,
                    status: ReconcileStatus::Observed,
                    expected: Default::default(),
                    observed: Default::default(),
                });
            }
        }
    }

    fn fault(&mut self, kind: FaultKind) {
        let sample = &mut self.data.sample;
        let at = event(witness(Source::Operator, "operator", "fault", 5_000_000));
        sample.fault_ids.push(id("fault"));
        self.data.faults.push(Fault {
            schema_version: sample.schema_version,
            run_id: sample.run_id.clone(),
            manifest_sha256: sample.manifest_sha256.clone(),
            case_id: sample.case_id.clone(),
            sample_id: sample.sample_id.clone(),
            fault_id: id("fault"),
            kind,
            subject_refs: vec![id("primary")],
            operator_ref: id("operator"),
            scope_ref: id("primary"),
            fixture_ref: sample.fixture_id.clone(),
            status: FaultStatus::Observed,
            begin: at.clone(),
            observed: Some(at.clone()),
            end: Some(at.clone()),
            outcome_code: id("observed"),
            evidence_refs: vec![at.witness.artifact.clone()],
            restoration_ref: None,
            row: sample.row,
            utc: at.at.utc,
            mono_ns: at.at.mono_ns.unwrap(),
            action: id("fixture"),
            phase: FaultPhase::Final,
        });
    }

    fn record(&mut self, subject: &str, domain: Domain, stage: Stage) -> &mut Reconcile {
        self.data
            .reconciliation
            .iter_mut()
            .find(|record| {
                record.subject_ref.as_str() == subject
                    && record.authority == domain
                    && record.stage == stage
            })
            .unwrap()
    }

    fn inventory(
        &mut self,
        subject: &str,
        domain: Domain,
        stage: Stage,
        fields: &[(&str, FactValue)],
    ) {
        let record = self.record(subject, domain, stage);
        for (key, value) in fields {
            record.facts.insert(
                (*key).into(),
                Fact {
                    value: value.clone(),
                    witness: record.witness.clone(),
                },
            );
        }
    }

    fn retime(&mut self, subject: &str, domain: Domain, stage: Stage, nanos: u128) {
        let record = self.record(subject, domain, stage);
        let (source, clock) = source(domain);
        let replacement = witness(source, clock, record.reconcile_id.as_str(), nanos);
        for fact in record.facts.values_mut() {
            if fact.witness == record.witness {
                fact.witness = replacement.clone();
            }
        }
        record.utc = replacement.at.utc.clone();
        record.mono_ns = replacement.at.mono_ns.unwrap();
        record.witness = replacement;
    }

    fn fact(&mut self, key: &str, value: FactValue) {
        self.data.sample.facts.insert(
            key.into(),
            Fact {
                value,
                witness: witness(Source::Runner, "runner", key, 0),
            },
        );
    }

    fn events(&mut self, key: &str, witness: Witness) {
        self.data.sample.events.insert(key.into(), event(witness));
    }

    fn event_fact(&mut self, key: &str, event: &str, value: FactValue) {
        let witness = self.data.sample.events[event].witness.clone();
        self.data
            .sample
            .facts
            .insert(key.into(), Fact { value, witness });
    }

    fn inventory_event(&mut self, key: &str, subject: &str, domain: Domain, stage: Stage) {
        let witness = self.record(subject, domain, stage).witness.clone();
        self.subject_event(key, subject, witness);
    }

    fn subject_event(&mut self, key: &str, subject: &str, witness: Witness) {
        let observations = &mut self.data.sample.subject_observations;
        let position = observations
            .iter()
            .position(|observation| observation.subject_ref.as_str() == subject);
        let position = position.unwrap_or_else(|| {
            observations.push(SubjectObservation {
                subject_ref: id(subject),
                events: Default::default(),
                measurements: Default::default(),
                facts: Default::default(),
            });
            observations.len() - 1
        });
        observations[position]
            .events
            .insert(key.into(), event(witness.clone()));
        let mut sample_witness = witness;
        let locator = sample_witness.artifact.locator.take();
        sample_witness.artifact = artifact(&format!("sample-{key}"));
        sample_witness.artifact.locator = locator;
        self.events(key, sample_witness);
    }

    fn runner(&mut self, key: &str, locator: &str, at: u128) {
        let mut witness = witness(Source::Runner, "runner", key, at);
        witness.artifact.locator = Some(id(locator));
        self.events(key, witness);
    }

    fn measure(&mut self, name: &str, start: &str, end: &str) {
        let start = self.data.sample.events[start].clone();
        let end = self.data.sample.events[end].clone();
        let bounds = sample_latency(&start.at, &end.at, &self.clocks).unwrap();
        self.data.sample.measurements.insert(
            name.into(),
            Measure {
                value: ns(u128::try_from(bounds.upper_ns).unwrap()),
                unit: MeasureUnit::Ns,
                start,
                witness: end.witness.clone(),
                end,
            },
        );
    }

    fn pass(&self) {
        assert_eq!(assess(&self.plan, &self.data, &self.clocks), vec![]);
    }

    fn reject(&self, expected: Rejection) {
        let verdict = assess(&self.plan, &self.data, &self.clocks);
        assert!(
            verdict.contains(&expected),
            "expected {expected:?} in {verdict:?}"
        );
    }
}

pub(crate) mod agent_gateway;
mod bundle;
mod realism;
mod startup_turn;
mod workspace;
