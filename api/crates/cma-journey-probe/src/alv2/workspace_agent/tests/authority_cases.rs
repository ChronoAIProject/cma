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

    fn inventory_event(&mut self, key: &str, subject: &str, domain: Domain, stage: Stage) {
        let witness = self.record(subject, domain, stage).witness.clone();
        self.events(key, witness);
    }

    fn runner(&mut self, key: &str, locator: &str, at: u128) {
        self.events(key, witness(Source::Runner, "runner", locator, at));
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

#[test]
fn workspace_lineage_and_offline_call_evidence_reach_assess() {
    let mut d = Diagnostic::new(
        "workspace_namesake_paused",
        CaseClass::Fault,
        "old",
        "remove",
    );
    d.subject(Replacement, "replacement", "new", "create", None);
    d.inventory("primary", M, Before, &[("workspace_ids", set(&["old"]))]);
    let marker = opaque(digest(b"marker").as_str());
    for (key, value) in [
        ("final_state", opaque("removed")),
        ("stuck_removing_count", int(0)),
        ("offline_runtime_rpc_count", int(0)),
        ("offline_revive_count", int(0)),
        ("old_directory_present_after_revive", FactValue::Bool(false)),
        ("new_directory_present_after_sweep", FactValue::Bool(true)),
        ("old_workspace_ref", opaque("old")),
        ("new_workspace_ref", opaque("new")),
        ("new_marker_sha256_before", marker.clone()),
        ("new_marker_sha256_after", marker.clone()),
    ] {
        d.fact(key, value);
    }
    d.inventory(
        "primary",
        M,
        Terminal,
        &[
            (
                "offline_tombstone_effect",
                set(&["old", "remove", "tombstone"]),
            ),
            ("tombstone_ids", set(&["tombstone"])),
        ],
    );
    d.inventory(
        "primary",
        M,
        Settled,
        &[
            ("workspace_state", opaque("removed")),
            ("workspace_ids", set(&[])),
            ("offline_revive_count", int(0)),
        ],
    );
    d.inventory("primary", M, Followup, &[("tombstone_ids", set(&[]))]);
    d.inventory(
        "primary",
        R,
        Settled,
        &[("offline_runtime_rpc_count", int(0))],
    );
    d.inventory(
        "primary",
        R,
        Followup,
        &[
            ("workspace_cleanup_lineage", set(&["old", "remove"])),
            ("live_workspace_ids", set(&[])),
        ],
    );
    d.inventory(
        "replacement",
        M,
        Settled,
        &[
            ("workspace_state", opaque("ready")),
            ("workspace_ids", set(&["new"])),
        ],
    );
    for stage in [Settled, Followup] {
        d.inventory(
            "replacement",
            R,
            stage,
            &[
                ("live_workspace_ids", set(&["new"])),
                ("marker_sha256", marker.clone()),
            ],
        );
    }
    d.inventory_event("terminal", "primary", M, Terminal);
    d.runner("delete_returned", "remove", 10_000_000);
    d.runner("replacement_dispatch", "create", 20_000_000);
    d.measure("recreate_gap", "delete_returned", "replacement_dispatch");
    d.pass();
    d.inventory(
        "primary",
        R,
        Followup,
        &[("workspace_cleanup_lineage", set(&["new", "remove"]))],
    );
    d.reject(Rejection::Contradicted("cleanup_targets_old_lineage"));
    d.inventory(
        "primary",
        R,
        Followup,
        &[("workspace_cleanup_lineage", set(&["old", "remove"]))],
    );
    d.inventory(
        "primary",
        R,
        Settled,
        &[("offline_runtime_rpc_count", int(1))],
    );
    d.reject(Rejection::Contradicted("offline_runtime_rpc_count"));
}

#[test]
fn original_first_command_and_physical_rollback_reach_assess() {
    let mut d = Diagnostic::new("agent_start_failure", CaseClass::Fault, "agent", "start");
    d.subject(Child, "worktree", "tree", "start", Some("primary"));
    for (key, value) in [
        ("original_starting_observed", FactValue::Bool(true)),
        ("residual_worktree_count", int(0)),
        ("residual_slot_pid_count", int(0)),
        ("stuck_operation_count", int(0)),
        ("final_state", opaque("failed")),
        ("first_command_state", opaque("failed")),
    ] {
        d.fact(key, value);
    }
    d.inventory(
        "primary",
        M,
        Before,
        &[
            ("agent_state", opaque("starting")),
            ("command_ids", set(&["first"])),
            ("startup_identity", set(&["agent", "tree", "first"])),
        ],
    );
    d.inventory(
        "primary",
        M,
        Settled,
        &[
            ("agent_state", opaque("failed")),
            ("command_ids", set(&["first"])),
            ("unfinished_command_ids", set(&[])),
        ],
    );
    d.inventory(
        "primary",
        M,
        Terminal,
        &[
            ("agent_state", opaque("failed")),
            ("first_command_settlement", set(&["first", "failed"])),
        ],
    );
    for stage in [Terminal, Followup] {
        d.inventory(
            "primary",
            R,
            stage,
            &[
                ("live_pid_count", int(0)),
                ("live_worktree_ids", set(&[])),
                ("startup_quiescence", set(&["agent", "tree"])),
            ],
        );
    }
    let earlier = witness(Source::Runtime, "runtime", "quiescence", 20_000_000);
    d.record("primary", R, Terminal)
        .facts
        .get_mut("startup_quiescence")
        .unwrap()
        .witness = earlier.clone();
    d.events("physical_quiescence", earlier);
    d.inventory_event("rollback_commit", "primary", M, Terminal);
    d.inventory_event("rollback_entered", "primary", M, Before);
    d.runner("dispatch", "start", 0);
    d.measure("e2e", "dispatch", "rollback_commit");
    d.pass();
    d.inventory(
        "primary",
        M,
        Terminal,
        &[("first_command_settlement", set(&["other", "failed"]))],
    );
    d.reject(Rejection::Contradicted("original_first_command_settled"));
}

#[test]
fn interrupted_turn_uses_the_authoritative_old_turn_cutoff() {
    let mut d = Diagnostic::new(
        "turn_mid_tool_interrupt",
        CaseClass::Fault,
        "old-turn",
        "cancel",
    );
    for (key, value) in [
        ("command_effect_count", int(1)),
        ("interrupted_event_count", int(1)),
        ("tool_pid_count_after", int(0)),
        ("post_cutoff_tokens", int(0)),
        ("agent_state_after", opaque("ready")),
        ("target_turn_ref", opaque("old-turn")),
        ("same_session", FactValue::Bool(true)),
        ("next_response_ok", FactValue::Bool(true)),
        ("tool_active_before", FactValue::Bool(true)),
    ] {
        d.fact(key, value);
    }
    d.inventory(
        "primary",
        M,
        Before,
        &[
            (
                "turn_identity",
                set(&["original-command", "old-turn", "session"]),
            ),
            ("command_ids", set(&["original-command"])),
        ],
    );
    d.inventory(
        "primary",
        M,
        Terminal,
        &[
            (
                "cancelled_turn_identity",
                set(&["original-command", "old-turn", "session", "cancel"]),
            ),
            ("agent_state", opaque("ready")),
            ("interrupted_event_count", int(1)),
            ("log_seq_head", int(12)),
        ],
    );
    let interrupt = witness(Source::MongoMajority, "mongo", "old-turn", 30_000_000);
    d.record("primary", M, Terminal)
        .facts
        .get_mut("cancelled_turn_identity")
        .unwrap()
        .witness = interrupt.clone();
    d.events("turn_interrupted", interrupt);
    d.inventory_event("agent_ready", "primary", M, Terminal);
    d.inventory("primary", M, Settled, &[("agent_state", opaque("ready"))]);
    d.inventory(
        "primary",
        M,
        Followup,
        &[
            ("post_cutoff_tokens", int(0)),
            ("old_turn_cutoff_identity", set(&["old-turn", "cancel"])),
            ("cutoff_log_seq", int(12)),
            (
                "next_turn_identity",
                set(&["next-command", "next-turn", "session"]),
            ),
            ("command_ids", set(&["original-command", "next-command"])),
            ("next_turn_state", opaque("completed")),
        ],
    );
    d.inventory(
        "primary",
        R,
        Before,
        &[
            ("session_ids", set(&["session"])),
            ("tool_pid_count", int(1)),
            ("active_tool_turn_ref", opaque("old-turn")),
        ],
    );
    d.inventory("primary", R, Settled, &[("tool_pid_count", int(0))]);
    d.inventory(
        "primary",
        R,
        Followup,
        &[
            ("tool_pid_count", int(0)),
            ("session_ids", set(&["session"])),
        ],
    );
    d.inventory_event("next_turn_completed", "primary", M, Followup);
    d.runner("interrupt_dispatch", "cancel", 10_000_000);
    d.measure("interrupt", "interrupt_dispatch", "agent_ready");
    d.pass();
    d.inventory("primary", M, Followup, &[("post_cutoff_tokens", int(1))]);
    d.reject(Rejection::Contradicted("old_turn_output_cutoff"));
}

#[test]
fn stop_background_activity_uses_terminal_and_followup_inventory() {
    let mut d = Diagnostic::new(
        "stop_background_activity",
        CaseClass::Fault,
        "agent",
        "stop",
    );
    for (key, value) in [
        ("agent_state_after", opaque("stopped")),
        ("post_stop_pid_count", int(0)),
        ("unfinished_after_stop", int(0)),
        ("writer_size_before_followup", int(32)),
        ("writer_size_after_followup", int(32)),
    ] {
        d.fact(key, value);
    }
    d.inventory(
        "primary",
        M,
        Before,
        &[("unfinished_command_ids", set(&["first", "other"]))],
    );
    d.inventory(
        "primary",
        M,
        Terminal,
        &[
            ("agent_state", opaque("stopped")),
            ("stop_identity", set(&["agent", "stop"])),
            ("unfinished_command_ids", set(&[])),
            ("interrupted_command_ids", set(&["first", "other"])),
            ("command_ids", set(&["first", "other"])),
        ],
    );
    d.inventory(
        "primary",
        M,
        Settled,
        &[
            ("agent_state", opaque("stopped")),
            ("unfinished_command_ids", set(&[])),
        ],
    );
    let marker = opaque(digest(b"writer-marker").as_str());
    let context = opaque(digest(b"context").as_str());
    for stage in [Before, Terminal, Settled, Followup] {
        d.inventory(
            "primary",
            R,
            stage,
            &[
                ("home_ref", opaque("home")),
                ("conversation_sha256", context.clone()),
                ("marker_sha256", marker.clone()),
                ("marker_size_bytes", int(32)),
                ("live_pid_count", int(i64::from(stage == Before))),
            ],
        );
    }
    d.inventory(
        "primary",
        R,
        Terminal,
        &[("stop_process_scope", set(&["agent", "stop"]))],
    );
    let physical = witness(Source::Runtime, "runtime", "physical", 20_000_000);
    d.record("primary", R, Terminal)
        .facts
        .get_mut("stop_process_scope")
        .unwrap()
        .witness = physical.clone();
    d.events("physical_quiescence", physical);
    d.inventory_event("terminal", "primary", M, Terminal);
    d.pass();
    d.inventory("primary", R, Followup, &[("live_pid_count", int(1))]);
    d.reject(Rejection::Contradicted("runtime_process_zero_after_stop"));
    d.inventory(
        "primary",
        R,
        Followup,
        &[("live_pid_count", int(0)), ("marker_size_bytes", int(33))],
    );
    d.reject(Rejection::Contradicted("writer_stays_quiescent"));
    d.inventory("primary", R, Followup, &[("marker_size_bytes", int(32))]);
    let other = d.record("primary", M, Settled).witness.clone();
    d.record("primary", M, Terminal)
        .facts
        .get_mut("interrupted_command_ids")
        .unwrap()
        .witness = other;
    d.reject(Rejection::Contradicted("terminal"));
}

#[test]
fn gateway_cleanup_uses_the_signed_target_and_followup() {
    let mut d = Diagnostic::new("delete_bound_agent", CaseClass::Fault, "agent", "delete");
    for (key, value) in [
        ("agent_state_after", opaque("deleted")),
        ("gateway_503_count", int(0)),
        ("old_binding_active", FactValue::Bool(false)),
        ("unbind_completed", FactValue::Bool(true)),
        ("permitted_new_route", FactValue::Bool(false)),
    ] {
        d.fact(key, value);
    }
    d.inventory("primary", M, Settled, &[("agent_state", opaque("deleted"))]);
    d.inventory(
        "primary",
        G,
        Before,
        &[
            (
                "active_binding_ids",
                set(&["old-binding", "control-binding"]),
            ),
            ("connection_ids", set(&["shared-connection"])),
            ("consumer_ids", set(&["consumer"])),
            ("activity_ids", set(&["activity"])),
            (
                "signed_ingress_scope",
                set(&["old-binding", "consumer", "activity"]),
            ),
        ],
    );
    let ingress = witness(Source::CmaegAudit, "gateway", "old-binding", 5_000_000);
    d.record("primary", G, Before)
        .included_refs
        .push(id("old-binding"));
    d.record("primary", G, Before)
        .facts
        .get_mut("signed_ingress_scope")
        .unwrap()
        .witness = ingress.clone();
    d.events("signed_ingress_observed", ingress);
    for stage in [Settled, Followup] {
        d.inventory(
            "primary",
            G,
            stage,
            &[
                ("active_binding_ids", set(&["control-binding"])),
                ("connection_ids", set(&["shared-connection"])),
                ("consumer_ids", set(&["consumer"])),
                ("http_503_count", int(0)),
                ("binding_finality", set(&["old-binding", "delete"])),
            ],
        );
    }
    d.inventory_event("gateway_finality", "primary", G, Settled);
    d.inventory_event("terminal", "primary", M, Terminal);
    d.events(
        "physical_quiescence",
        witness(Source::Runtime, "runtime", "physical", 20_000_000),
    );
    d.runner("dispatch", "delete", 10_000_000);
    d.measure("unbind", "dispatch", "gateway_finality");
    d.pass();
    d.inventory(
        "primary",
        G,
        Followup,
        &[(
            "active_binding_ids",
            set(&["old-binding", "control-binding"]),
        )],
    );
    d.reject(Rejection::Contradicted("gateway_followup_scope"));
    d.inventory(
        "primary",
        G,
        Followup,
        &[("active_binding_ids", set(&["control-binding"]))],
    );
    d.inventory("primary", G, Settled, &[("active_binding_ids", set(&[]))]);
    d.reject(Rejection::Contradicted("gateway_followup_scope"));
}

#[test]
fn realism_requires_nonempty_live_output_from_the_same_operation() {
    let mut d = Diagnostic::new("turn_admit", CaseClass::Realism, "turn", "command");
    d.subject(
        AffectedOperation,
        "conversation",
        "session",
        "command",
        Some("primary"),
    );
    d.fact("command_effect_count", int(1));
    d.runner("dispatch", "command", 1_000_000);
    d.runner("durable_admitted", "command", 11_000_000);
    d.measure("e2e", "dispatch", "durable_admitted");
    let admission = d.data.sample.events["durable_admitted"]
        .witness
        .artifact
        .sha256
        .clone();
    d.inventory("primary", M, Before, &[("command_ids", set(&[]))]);
    d.inventory(
        "primary",
        M,
        Settled,
        &[
            ("turn_identity", set(&["command", "turn", "session"])),
            ("command_ids", set(&["command"])),
            ("admission_receipt", set(&["command", "turn"])),
            ("admission_receipt_sha256", opaque(admission.as_str())),
        ],
    );
    let lineage = set(&["command", "session", "command"]);
    let output = opaque(digest(b"synthetic output").as_str());
    d.inventory(
        "conversation",
        M,
        Followup,
        &[
            ("live_conversation_completed", lineage.clone()),
            ("live_model_output_sha256", output.clone()),
        ],
    );
    d.inventory(
        "conversation",
        R,
        Followup,
        &[
            ("live_conversation_completed", lineage),
            ("live_model_output_sha256", output),
            ("live_model_output_bytes", int(16)),
            ("live_model_mode", opaque("live")),
            ("live_model_provider_ref", opaque("authorized-provider")),
        ],
    );
    d.inventory_event("live_conversation_completed", "conversation", M, Followup);
    d.pass();
    let mut expected = manifest();
    expected.clocks = d.clocks.clone();
    expected.cases = vec![d.plan.clone()];
    expected.fixtures[0].model_mode = ModelMode::Live;
    expected.fixtures[0].provider_ref = Some(id("authorized-provider"));
    assert!(assess_manifest(&expected, &d.plan, &d.data).is_empty());
    expected.fixtures[0].provider_ref = Some(id("other-provider"));
    assert_eq!(
        assess_manifest(&expected, &d.plan, &d.data),
        [Rejection::Contradicted("authorized_live_model_fixture")]
    );
    d.inventory(
        "conversation",
        R,
        Followup,
        &[("live_model_output_bytes", int(0))],
    );
    d.reject(Rejection::Contradicted("live_model_output"));
}
