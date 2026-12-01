use super::*;

#[test]
fn stop_background_activity_uses_terminal_and_followup_inventory() {
    let mut d = stop_fixture("stop_background_activity", AuthorityMutation::None);
    d.pass();
    stop_fixture("stop_background_activity", AuthorityMutation::LivePid)
        .reject(Rejection::Contradicted("runtime_process_zero_after_stop"));
    stop_fixture("stop_background_activity", AuthorityMutation::MarkerGrowth)
        .reject(Rejection::Contradicted("writer_stays_quiescent"));
    let other = d.record("primary", M, Settled).witness.clone();
    d.record("primary", M, Terminal)
        .facts
        .get_mut("interrupted_command_ids")
        .unwrap()
        .witness = other;
    d.reject(Rejection::Contradicted("terminal"));
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AuthorityMutation {
    None,
    LivePid,
    MarkerGrowth,
    RetainedOldRoute,
    RemovedUnrelatedRoute,
}

fn stop_fixture(variant: &str, mutation: AuthorityMutation) -> Diagnostic {
    let mut d = Diagnostic::new(variant, CaseClass::Fault, "agent", "stop");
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
    d.retime("primary", R, Terminal, 20_000_000);
    d.inventory_event("physical_quiescence", "primary", R, Terminal);
    d.inventory_event("terminal", "primary", M, Terminal);
    match mutation {
        AuthorityMutation::None => {}
        AuthorityMutation::LivePid => {
            d.inventory("primary", R, Followup, &[("live_pid_count", int(1))])
        }
        AuthorityMutation::MarkerGrowth => {
            d.inventory("primary", R, Followup, &[("marker_size_bytes", int(33))])
        }
        _ => panic!("invalid Stop fixture mutation"),
    }
    d
}

#[test]
fn gateway_cleanup_uses_the_signed_target_and_followup() {
    gateway_fixture(AuthorityMutation::None).pass();
    gateway_fixture(AuthorityMutation::RetainedOldRoute)
        .reject(Rejection::Contradicted("gateway_followup_scope"));
    gateway_fixture(AuthorityMutation::RemovedUnrelatedRoute)
        .reject(Rejection::Contradicted("gateway_followup_scope"));
}

#[test]
fn exported_stop_and_gateway_fixtures_keep_their_distinct_outcomes() {
    use crate::alv2::workspace_agent::{agent_authority_fixture, AuthorityMutation};

    let directory = tempfile::tempdir().unwrap();
    for (index, (variant, mutation, expected)) in [
        ("stop_background_activity", AuthorityMutation::None, None),
        (
            "stop_background_activity",
            AuthorityMutation::LivePid,
            Some("runtime_process_zero_after_stop"),
        ),
        (
            "stop_background_activity",
            AuthorityMutation::MarkerGrowth,
            Some("writer_stays_quiescent"),
        ),
        ("delete_bound_agent", AuthorityMutation::None, None),
        (
            "delete_bound_agent",
            AuthorityMutation::RetainedOldRoute,
            Some("gateway_followup_scope"),
        ),
        (
            "delete_bound_agent",
            AuthorityMutation::RemovedUnrelatedRoute,
            Some("gateway_followup_scope"),
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let diagnostic = Diagnostic::new(variant, CaseClass::Fault, "agent", "fixture");
        let mut manifest = manifest();
        manifest.clocks = diagnostic.clocks;
        manifest.cases = vec![diagnostic.plan];
        let plan = &manifest.cases[0];
        let sample_id = id(&format!("case-{index}"));
        let result = agent_authority_fixture(
            directory.path(),
            &manifest,
            &digest(b"manifest"),
            plan,
            sample_id,
            mutation,
        );
        assert_eq!(
            assess_manifest(&manifest, plan, &result),
            expected
                .into_iter()
                .map(Rejection::Contradicted)
                .collect::<Vec<_>>(),
        );
    }
}

fn gateway_fixture(mutation: AuthorityMutation) -> Diagnostic {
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
    d.subject_event("signed_ingress_observed", "primary", ingress);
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
    match mutation {
        AuthorityMutation::None => {}
        AuthorityMutation::RetainedOldRoute => d.inventory(
            "primary",
            G,
            Followup,
            &[(
                "active_binding_ids",
                set(&["old-binding", "control-binding"]),
            )],
        ),
        AuthorityMutation::RemovedUnrelatedRoute => {
            d.inventory("primary", G, Settled, &[("active_binding_ids", set(&[]))])
        }
        _ => panic!("invalid Gateway fixture mutation"),
    }
    d
}

pub(crate) fn agent_authority_fixture(
    root: &std::path::Path,
    manifest: &Manifest,
    manifest_sha256: &Sha,
    plan: &PlanCase,
    sample_id: Id,
    mutation: AuthorityMutation,
) -> OperationResult {
    assert_eq!(plan.class, CaseClass::Fault);
    let d = match plan.variant.as_str() {
        "stop_background_activity" => stop_fixture(plan.variant.as_str(), mutation),
        "delete_bound_agent" => gateway_fixture(mutation),
        _ => panic!("invalid U4 authority fixture case"),
    };
    super::bundle::materialize(root, manifest, manifest_sha256, plan, sample_id, d.data)
}

fn first_prompt_fixture(offset_ms: u128, restart_delay_ns: u128) -> Diagnostic {
    let mut d = stop_fixture(
        &format!("stop_first_{offset_ms}ms"),
        AuthorityMutation::None,
    );
    d.plan.max_observation_gap_ns = ns(1_000_000);
    d.fact("restart_http_409_count", int(0));
    let context = opaque(digest(b"context").as_str());
    d.fact("context_sha256_before", context.clone());
    d.fact("context_sha256_after", context);
    d.inventory(
        "primary",
        M,
        Before,
        &[("first_command_ref", opaque("first"))],
    );
    d.inventory("primary", M, Settled, &[("agent_state", opaque("ready"))]);
    d.subject(
        AffectedOperation,
        "restart-subject",
        "agent",
        "restart",
        Some("primary"),
    );
    let request = digest(b"restart request");
    let receipt = digest(b"restart receipt");
    d.data.sample.subjects[1].original_request_sha256 = Some(request.clone());
    let stop_dispatch = (offset_ms + 1) * 1_000_000;
    let stop_return = stop_dispatch + 30_000_000;
    let restart_dispatch = stop_return + restart_delay_ns;
    let ready = restart_dispatch + 120_000_000;
    d.retime("primary", R, Terminal, stop_dispatch + 10_000_000);
    d.inventory_event("physical_quiescence", "primary", R, Terminal);
    d.retime("primary", M, Terminal, stop_dispatch + 20_000_000);
    d.inventory_event("terminal", "primary", M, Terminal);
    d.retime("primary", R, Followup, stop_dispatch + 50_000_000);
    d.retime("restart-subject", M, Terminal, ready);
    d.inventory(
        "restart-subject",
        M,
        Terminal,
        &[
            (
                "restart_admission",
                set(&["agent", "restart", request.as_str(), receipt.as_str()]),
            ),
            (
                "restart_terminal",
                set(&["agent", "restart", receipt.as_str(), "ready"]),
            ),
        ],
    );
    let admitted = witness(
        Source::MongoMajority,
        "mongo",
        "restart-admission",
        restart_dispatch + 5_000_000,
    );
    d.record("restart-subject", M, Terminal)
        .facts
        .get_mut("restart_admission")
        .unwrap()
        .witness = admitted.clone();
    d.subject_event("restart_admitted", "restart-subject", admitted);
    d.inventory_event("restart_ready", "restart-subject", M, Terminal);
    d.runner("first_prompt_admitted", "first", 1_000_000);
    d.runner("stop_dispatch", "stop", stop_dispatch);
    d.runner("stop_returned", "stop", stop_return);
    d.runner("restart_dispatch", "restart", restart_dispatch);
    d.runner("restart_returned", "restart", restart_dispatch + 10_000_000);
    d.measure("stop_gap", "first_prompt_admitted", "stop_dispatch");
    d.measure("stop_to_restart", "stop_returned", "restart_dispatch");
    d.measure("restart_e2e", "restart_dispatch", "restart_ready");
    for (subject, operation, dispatch, returned, request, receipt) in [
        (
            "primary",
            "stop",
            "stop_dispatch",
            "stop_returned",
            digest(b"stop request"),
            digest(b"stop receipt"),
        ),
        (
            "restart-subject",
            "restart",
            "restart_dispatch",
            "restart_returned",
            request,
            receipt,
        ),
    ] {
        let dispatch = d.data.sample.events[dispatch].at.clone();
        let finished = d.data.sample.events[returned].at.clone();
        let mut witness = d.data.sample.events[returned].witness.clone();
        witness.artifact.path = format!("artifacts/{operation}-attempt.json");
        d.data.sample.attempts.push(Attempt {
            attempt_id: id(&format!("{operation}-attempt")),
            ordinal: UInt::new(1).unwrap(),
            subject_ref: id(subject),
            replica_ref: None,
            request_sha256: Some(request),
            logical_key_sha256: None,
            dispatch,
            finished: Some(finished),
            http_status: Some(200),
            outcome: AttemptOutcome::Response,
            receipt_sha256: Some(receipt),
            resource_refs: vec![id("agent")],
            witness,
        });
    }
    d
}

#[test]
fn first_prompt_stop_requires_prompt_restart_and_the_matching_receipt() {
    for offset in [100, 200] {
        first_prompt_fixture(offset, 500_000).pass();
        first_prompt_fixture(offset, 2_000_000).reject(Rejection::Contradicted("stop_to_restart"));
        let mut changed = first_prompt_fixture(offset, 500_000);
        changed.data.sample.attempts[1].receipt_sha256 = Some(digest(b"other receipt"));
        changed.reject(Rejection::Contradicted("restart_receipt"));
        let mut changed = first_prompt_fixture(offset, 500_000);
        changed.data.sample.attempts[1].request_sha256 = Some(digest(b"other request"));
        changed.reject(Rejection::Contradicted("restart_receipt"));
        let mut changed = first_prompt_fixture(offset, 500_000);
        changed.data.sample.attempts[1].dispatch = changed.data.sample.attempts[0].dispatch.clone();
        changed.reject(Rejection::Contradicted("first_prompt_http_attempt"));
    }
}
