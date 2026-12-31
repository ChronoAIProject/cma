use super::agent_log_refusals::assert_refusals;
use cma_core_store::agent_log_segments::{
    writer_control::{
        closed_policy,
        command::{is_command, parse},
        domain,
        rules::*,
        Action, Status,
    },
    writer_gate::{GateName, GateRecord, Policy},
    TransactionLogError,
};
use layer2_core::sandbox::store::SandboxStoreError;
use serde_json::json;

fn arguments(words: &[&str]) -> Vec<String> {
    words.iter().map(|word| (*word).to_owned()).collect()
}

#[test]
fn a_gate_command_is_exact() {
    const SEGMENTS: &str = "agent_log_segments_v1";
    assert_eq!(gate_flag("--agent-log-gate-status"), Some(GateFlag::Status));
    assert_eq!(
        gate_flag("--agent-log-gate-replace"),
        Some(GateFlag::Replace)
    );
    assert_eq!(gate_flag("--agent-log-gate-close"), Some(GateFlag::Close));
    assert_eq!(gate_name(SEGMENTS), Some(GateName::Segments));
    let recovery = gate_name("agent_log_capacity_recovery_v1");
    assert_eq!(recovery, Some(GateName::CapacityRecovery));
    assert_eq!(
        (gate_flag("--agent-log-gate"), gate_name("agent_log")),
        (None, None)
    );
    assert_eq!(gate_revision(1, "1", "1"), Some(1));
    assert_eq!(gate_revision(1, "01", "1"), None);
    assert!(is_command(&arguments(&["--agent-log-gate-status"])));
    assert!(!is_command(&arguments(&["--agent-log-gate"])) && !is_command(&[]));

    let status = parse(&arguments(&["--agent-log-gate-status", SEGMENTS])).unwrap();
    assert!(matches!(status.action, Action::Status) && status.name == GateName::Segments);
    let close = parse(&arguments(&["--agent-log-gate-close", SEGMENTS, "3"])).unwrap();
    assert!(matches!(
        close.action,
        Action::Close {
            expected_revision: 3
        }
    ));
    for bad in ["-1", "01", "+1", " 1", "9223372036854775807"] {
        assert!(parse(&arguments(&["--agent-log-gate-close", SEGMENTS, bad])).is_err());
    }
    for bad in [
        &["--agent-log-gate-close", SEGMENTS][..],
        &["--agent-log-gate-status", SEGMENTS, "3"],
        &["--agent-log-gate-status", "unknown"],
        &[
            "--agent-log-gate-replace",
            SEGMENTS,
            "3",
            "/absent/policy.json",
        ],
        &["--agent-log-gate-replace", SEGMENTS, "3"],
    ] {
        assert!(parse(&arguments(bad)).is_err(), "{bad:?}");
    }
}

#[test]
fn a_gate_command_is_refused_by_its_form_first() {
    const GATE: &str = "agent_log_segments_v1";
    let refusal = |words: &[&str]| parse(&arguments(words)).err().unwrap();
    let path = "/absent/policy.json";
    let (status, close, replace) = (
        "--agent-log-gate-status",
        "--agent-log-gate-close",
        "--agent-log-gate-replace",
    );
    assert_eq!(
        gate_request(&[replace, GATE, "3", path]),
        GateRequest::Replace {
            gate: GATE,
            revision: "3",
            path
        }
    );
    for form in [
        &[][..],
        &[status],
        &[status, GATE, "3"],
        &[close, GATE],
        &[close, GATE, "3", path],
        &[replace, GATE, "3"],
        &[replace, GATE, "3", path, "more"],
        &["--other", GATE],
    ] {
        assert_eq!(gate_request(form), GateRequest::Usage, "{form:?}");
        assert!(refusal(form).starts_with("usage: "), "{form:?}");
    }
    // The revision comes before the file, and the name of the gate comes last.
    assert_eq!(
        refusal(&[replace, "unknown", "01", path]),
        "invalid gate revision"
    );
    assert_eq!(
        refusal(&[replace, "unknown", "1", path]),
        "gate policy file unavailable"
    );
    assert_eq!(refusal(&[close, "unknown", "01"]), "invalid gate revision");
    assert_eq!(refusal(&[close, "unknown", "1"]), "unknown Agent log gate");
    assert_eq!(refusal(&[status, "unknown"]), "unknown Agent log gate");
}

#[test]
fn a_closed_gate_keeps_its_cohort() {
    let policy = Policy {
        enabled: true,
        agents: vec!["agent".into()],
        owners: vec!["first".into(), "second".into()],
        cohort_seed: "seed".into(),
        basis_points: 25,
    };
    let gate = GateRecord {
        name: GateName::Segments,
        format_version: 1,
        revision: 7,
        admission_fence: 9,
        policy: policy.clone(),
        slots: vec![],
    };
    let closed = Policy {
        enabled: false,
        ..policy
    };
    assert_eq!(closed_policy(Some(&gate)), closed);
    assert_eq!(closed_policy(None), Policy::default());
    assert!(!Policy::default().enabled);
    let status = |gate| serde_json::to_value(Status::from_gate(gate)).unwrap();
    assert_eq!(
        status(Some(&gate)),
        json!({"present":true,"enabled":true,"revision":7,"basis_points":25,"explicit_agents":1,"explicit_owners":2,"preparation_slots":0})
    );
    assert_eq!(
        status(None),
        json!({"present":false,"enabled":false,"revision":0,"basis_points":0,"explicit_agents":0,"explicit_owners":0,"preparation_slots":0})
    );
}

#[test]
fn a_gate_command_keeps_every_domain_refusal() {
    assert_refusals(
        |refusal| (domain(refusal.clone().into()).to_string() == refusal.to_string()).to_string(),
        &[],
        "true",
    );
    let hidden = domain(TransactionLogError::Driver(mongodb::error::Error::custom(
        "private",
    )));
    assert!(matches!(&hidden, SandboxStoreError::Unavailable(text) if !text.contains("private")));
}
