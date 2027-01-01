#[path = "boundary/acp_correlation_plan.rs"]
mod acp_correlation_plan;

#[path = "boundary/acp_credit_diagnostic.rs"]
mod acp_credit_diagnostic;

#[path = "boundary/acp_credit_evidence.rs"]
mod acp_credit_evidence;

#[path = "boundary/archive_attributes.rs"]
mod archive_attributes;

#[path = "boundary/codex_config.rs"]
mod codex_config;

#[path = "boundary/legacy_home.rs"]
mod legacy_home;

#[path = "boundary/native_capacity_admission.rs"]
mod native_capacity_admission;

#[path = "boundary/native_capacity_model.rs"]
mod native_capacity_model;

#[path = "boundary/native_claim_inventory.rs"]
mod native_claim_inventory;

#[path = "boundary/native_file_read.rs"]
mod native_file_read;

#[path = "boundary/native_allocation_rollback.rs"]
mod native_allocation_rollback;

#[path = "boundary/native_context.rs"]
mod native_context;

#[path = "boundary/native_connection.rs"]
mod native_connection;

#[path = "boundary/native_connection_retry.rs"]
mod native_connection_retry;

#[path = "boundary/native_create_outcome.rs"]
mod native_create_outcome;

#[path = "boundary/native_home_recovery.rs"]
mod native_home_recovery;

#[path = "boundary/native_vct_recovery.rs"]
mod native_vct_recovery;

#[path = "boundary/hosted_identity.rs"]
mod hosted_identity;

#[path = "boundary/kube_request_fields.rs"]
mod kube_request_fields;

#[path = "boundary/metric_controller.rs"]
mod metric_controller;

#[path = "boundary/native_pod_binding.rs"]
mod native_pod_binding;

#[path = "boundary/native_pod_tracking.rs"]
mod native_pod_tracking;

#[path = "boundary/native_pool_association.rs"]
mod native_pool_association;

#[path = "boundary/native_pool_quantity.rs"]
mod native_pool_quantity;

#[path = "boundary/native_pool_spec.rs"]
mod native_pool_spec;

#[path = "boundary/pool_trace.rs"]
mod pool_trace;

#[path = "boundary/provider_metadata.rs"]
mod provider_metadata;

#[path = "boundary/readiness_observation.rs"]
mod readiness_observation;

#[path = "boundary/retiring_pod.rs"]
mod retiring_pod;
#[path = "boundary/runtime_termination.rs"]
mod runtime_termination;

#[path = "boundary/receiver_renewal.rs"]
mod receiver_renewal;

use cma_sandbox_adapter::{
    allocation_create_action, create_disposition, native_pool_write, scheduling_classes,
    AllocationCreateAction, CreateDisposition, CreateEvidence, CreatePolicy,
    NATIVE_POOL_API_VERSION,
};
use http::{Method, Request};

#[test]
fn native_create_preserves_definitive_evidence() {
    use CreateDisposition::{Applied, NotSent, Refused, Unanswered};

    for policy in [CreatePolicy::Pool, CreatePolicy::Allocation] {
        assert_eq!(create_disposition(policy, CreateEvidence::Applied), Applied);
        assert_eq!(
            create_disposition(policy, CreateEvidence::FailedConnect),
            NotSent
        );
        assert_eq!(
            create_disposition(policy, CreateEvidence::FailedBeforeDispatch),
            NotSent
        );
        assert_eq!(
            create_disposition(policy, CreateEvidence::OtherFailure),
            Unanswered
        );
    }
    for (code, expected) in [
        (399, Unanswered),
        (400, Refused),
        (408, Unanswered),
        (499, Refused),
        (500, Unanswered),
        (503, Unanswered),
    ] {
        assert_eq!(
            create_disposition(
                CreatePolicy::Pool,
                CreateEvidence::Status { code, reason: "" }
            ),
            expected
        );
    }
    for (code, reason) in [
        (400, "BadRequest"),
        (401, "Unauthorized"),
        (403, "Forbidden"),
        (404, "NotFound"),
        (405, "MethodNotAllowed"),
        (409, "AlreadyExists"),
        (422, "Invalid"),
        (429, "TooManyRequests"),
    ] {
        assert_eq!(
            create_disposition(
                CreatePolicy::Allocation,
                CreateEvidence::Status { code, reason }
            ),
            Refused
        );
        assert_eq!(
            create_disposition(
                CreatePolicy::Allocation,
                CreateEvidence::Status {
                    code,
                    reason: "Conflict"
                }
            ),
            Unanswered
        );
    }
    assert_eq!(
        create_disposition(
            CreatePolicy::Allocation,
            CreateEvidence::Status {
                code: 408,
                reason: "Timeout"
            }
        ),
        Unanswered
    );
    assert_eq!(
        create_disposition(
            CreatePolicy::Allocation,
            CreateEvidence::Status {
                code: 503,
                reason: "ServiceUnavailable"
            }
        ),
        Unanswered
    );
}

#[test]
fn allocation_repeats_only_unsent_creates_with_attempts_left() {
    use AllocationCreateAction::{Keep, Repeat, Settle};
    use CreateDisposition::{Applied, NotSent, Refused, Unanswered};

    for (disposition, attempt, limit, expected) in [
        (NotSent, 0, 3, Settle),
        (NotSent, 1, 3, Repeat { next_attempt: 2 }),
        (NotSent, 2, 3, Repeat { next_attempt: 3 }),
        (NotSent, 3, 3, Settle),
        (NotSent, 4, 3, Settle),
        (NotSent, 1, 0, Settle),
        (Applied, 1, 3, Settle),
        (Refused, 1, 3, Settle),
        (Unanswered, 1, 3, Keep),
        (Unanswered, 3, 3, Keep),
    ] {
        assert_eq!(
            allocation_create_action(disposition, attempt, limit),
            expected
        );
    }
}

#[test]
fn names_every_recognized_scheduler_reason() {
    for (message, expected) in [
        ("Insufficient cpu", "cpu"),
        ("Insufficient memory", "memory"),
        ("node(s) had volume node affinity conflict", "volume"),
        ("pod has unbound immediate PersistentVolumeClaims", "volume"),
        (
            "node(s) didn't find available persistent volumes to bind",
            "volume",
        ),
        ("node(s) did not have enough free storage", "volume"),
        ("node(s) exceed max volume count", "volume"),
        (
            r#"persistentvolumeclaim "fixture-home" not found"#,
            "volume",
        ),
        (
            r#"persistentvolumeclaim "fixture-home" is being deleted"#,
            "volume",
        ),
        (
            "node(s) didn't match Pod's node affinity/selector",
            "placement",
        ),
        (
            "node(s) didn't match pod topology spread constraints",
            "placement",
        ),
        ("node(s) didn't match pod affinity rules", "placement"),
        ("node(s) didn't match pod anti-affinity rules", "placement"),
        (
            "node(s) didn't satisfy existing pods anti-affinity rules",
            "placement",
        ),
        ("node(s) were unschedulable", "placement"),
        (
            "node(s) didn't have free ports for the requested pod ports",
            "placement",
        ),
        ("no nodes available to schedule pods", "placement"),
        (
            "node(s) had untolerated taint {fixture-key: fixture-value}",
            "placement",
        ),
        ("exceeded quota: fixture-quota", "quota"),
    ] {
        let (other_reason, other_class) = if expected == "cpu" {
            ("Insufficient memory", "memory")
        } else {
            ("Insufficient cpu", "cpu")
        };
        assert_eq!(
            scheduling_classes(message).as_slice(),
            &[expected],
            "{message}"
        );
        let duplicate = format!("1 {message}, 2 {message}");
        let got: Vec<&'static str> = scheduling_classes(&duplicate);
        assert_eq!(got, [expected], "{duplicate}");
        let early = format!("1 {message}, 2 {other_reason}");
        let got = scheduling_classes(&early);
        assert_eq!(got, [expected, other_class], "{early}");
        let late = format!("2 {other_reason}, 1 {message}");
        let got = scheduling_classes(&late);
        assert_eq!(got, [other_class, expected], "{late}");
    }
    for exact in [
        "Insufficient cpu",
        "Insufficient memory",
        "node(s) had volume node affinity conflict",
        "pod has unbound immediate PersistentVolumeClaims",
        "node(s) didn't find available persistent volumes to bind",
        "node(s) did not have enough free storage",
        "node(s) exceed max volume count",
        "node(s) didn't match Pod's node affinity/selector",
        "node(s) didn't match pod topology spread constraints",
        "node(s) didn't match pod affinity rules",
        "node(s) didn't match pod anti-affinity rules",
        "node(s) didn't satisfy existing pods anti-affinity rules",
        "node(s) were unschedulable",
        "node(s) didn't have free ports for the requested pod ports",
        "no nodes available to schedule pods",
    ] {
        let extra = format!("prefix {exact}");
        assert!(scheduling_classes(&extra).is_empty(), "{extra}");
        let extra = format!("{exact} extra");
        assert!(scheduling_classes(&extra).is_empty(), "{extra}");
    }
    for message in [
        "insufficient cpu",
        "insufficient memory",
        "Node(s) had volume node affinity conflict",
        "pod has unbound immediate persistentvolumeclaims",
        "Node(s) didn't find available persistent volumes to bind",
        "Node(s) did not have enough free storage",
        "Node(s) exceed max volume count",
        "node(s) didn't match pod's node affinity/selector",
        "Node(s) didn't match pod topology spread constraints",
        "Node(s) didn't match pod affinity rules",
        "Node(s) didn't match pod anti-affinity rules",
        "Node(s) didn't satisfy existing pods anti-affinity rules",
        "Node(s) were unschedulable",
        "Node(s) didn't have free ports for the requested pod ports",
        "No nodes available to schedule pods",
    ] {
        assert!(scheduling_classes(message).is_empty(), "{message}");
    }
}

#[test]
fn scheduler_summary_keeps_first_seen_classes_and_ignores_preemption() {
    let message = "0/8 nodes are available: 3 Insufficient memory, 1 node(s) had volume node affinity conflict, 2 Insufficient cpu., 1 Insufficient memory, 1 node(s) exceed max volume count. preemption: 1 exceeded quota: fixture";
    assert_eq!(
        scheduling_classes(message).as_slice(),
        &["memory", "volume", "cpu"]
    );
    assert_eq!(
        scheduling_classes("\t2   Insufficient cpu..., 00 Insufficient memory.  ").as_slice(),
        &["cpu", "memory"]
    );
    let message = concat!(
        "0/4 nodes are available: 18446744073709551616 \u{2003}Insufficient memory..., ",
        "1 Insufficient cpu ., 1 node(s) were unschedulable. preemption: ",
        "2 Insufficient cpu, 1 exceeded quota: fixture"
    );
    assert_eq!(scheduling_classes(message), ["memory", "placement"]);

    let message = "Insufficient memory. preemption:2 Insufficient cpu, exceeded quota: fixture";
    assert_eq!(scheduling_classes(message), ["memory"]);

    let message = "Insufficient memory, Insufficient cpu preemption: fixture";
    assert_eq!(scheduling_classes(message), ["memory"]);

    let message = "0/8 nodes are available late: 3 Insufficient memory, Insufficient cpu";
    assert_eq!(scheduling_classes(message), ["cpu"]);

    let message = "0/2 nodes are available: 2 exceeded quota: fixture-quota, Insufficient memory";
    assert_eq!(scheduling_classes(message), ["quota", "memory"]);
    assert_eq!(
        scheduling_classes("Insufficient cpu,1 Insufficient memory"),
        ["cpu", "memory"]
    );
    assert_eq!(
        scheduling_classes("Insufficient cpu, 2 Insufficient memory, 1 Insufficient memory"),
        ["cpu", "memory"]
    );

    let message = concat!(
        "1 exceeded quota: fixture, Insufficient memory, 3 Insufficient cpu, unknown, ",
        "node(s) were unschedulable, node(s) exceed max volume count, ",
        "no nodes available to schedule pods, 7 exceeded quota: another fixture"
    );
    assert_eq!(
        scheduling_classes(message),
        ["quota", "memory", "cpu", "placement", "volume"]
    );

    let message = "1 Insufficient cpu, 1 Insufficient cpu";
    assert_eq!(scheduling_classes(message), ["cpu"]);

    let message = concat!(
        "1 node(s) had volume node affinity conflict, ",
        "1 node(s) exceed max volume count"
    );
    assert_eq!(scheduling_classes(message), ["volume"]);

    let message = "1 node(s) were unschedulable, 1 no nodes available to schedule pods";
    assert_eq!(scheduling_classes(message), ["placement"]);

    let message = concat!(
        "0/5 nodes are available: 1 Insufficient cpu, 1 Insufficient cpu, ",
        "1 node(s) had volume node affinity conflict"
    );
    assert_eq!(scheduling_classes(message), ["cpu", "volume"]);

    let message = "0/1 nodes are available: 1 Insufficient cpu";
    assert_eq!(scheduling_classes(message), ["cpu"]);

    let message = " nodes are available: 1 Insufficient cpu";
    assert_eq!(scheduling_classes(message), ["cpu"]);

    let message = "3 Insufficient memory";
    assert_eq!(scheduling_classes(message), ["memory"]);

    let message = "Insufficient cpu, Insufficient memory, Insufficient cpu";
    assert_eq!(scheduling_classes(message), ["cpu", "memory"]);

    let message = concat!(
        "Insufficient cpu, Insufficient memory, ",
        "exceeded quota: fixture-a, exceeded quota: fixture-b"
    );
    assert_eq!(scheduling_classes(message), ["cpu", "memory", "quota"]);

    let message = concat!(
        "1 exceeded quota: fixture, Insufficient memory, 3 Insufficient cpu, ",
        "node(s) were unschedulable, node(s) exceed max volume count, ",
        "node(s) did not have enough free storage"
    );
    assert_eq!(
        scheduling_classes(message),
        ["quota", "memory", "cpu", "placement", "volume"]
    );

    let message = ", Insufficient cpu, , Insufficient memory,";
    assert_eq!(scheduling_classes(message), ["cpu", "memory"]);

    let message = concat!(
        "Insufficient cpu. preemption: 1 unknown, Insufficient memory. ",
        "preemption: exceeded quota: fixture"
    );
    assert_eq!(scheduling_classes(message), ["cpu"]);
}

#[test]
fn scheduler_text_outside_the_recognized_grammar_has_no_class() {
    for message in [
        "",
        "insufficient cpu",
        "Insufficient memory on fixture-node",
        "0/8 nodes are ready: 3 Insufficient memory",
        "0/8 nodes are available:\t3 Insufficient memory",
        "-1 Insufficient cpu",
        "２ Insufficient cpu",
        "2\tInsufficient cpu",
        r#"persistentvolumeclaim "fixture-home" was not found"#,
        r#"persistentvolumeclaim "fixture-home" not found on fixture-node"#,
        "node(s) had untolerated taint fixture-key",
        "exceeded quota:fixture-quota",
        "nodes are available: 1 Insufficient cpu",
        "0/8 Nodes are available: 1 Insufficient cpu",
        "2x Insufficient cpu",
        ".Insufficient cpu",
        "1 .Insufficient cpu",
        "Insufficient memory. Preemption: fixture",
        "1 unknown reason. preemption: 1 Insufficient cpu",
        ". preemption: 1 Insufficient cpu",
    ] {
        assert!(scheduling_classes(message).is_empty(), "{message}");
    }
}

#[test]
fn classifies_native_pool_mutations_for_each_method_and_resource() {
    for resource in ["sandboxclaims", "sandboxwarmpools", "sandboxtemplates"] {
        for suffix in ["", "?dryRun=All", "/fixture", "/fixture/status?dryRun=All"] {
            let uri = format!(
                "https://fixture.invalid/apis/extensions.agents.x-k8s.io/v1beta1/namespaces/test/{resource}{suffix}"
            );
            for (method, expected) in [
                (Method::POST, true),
                (Method::PUT, true),
                (Method::PATCH, true),
                (Method::DELETE, true),
                (Method::GET, false),
                (Method::HEAD, false),
                (Method::OPTIONS, false),
                (Method::TRACE, false),
                (Method::CONNECT, false),
                (Method::from_bytes(b"UPDATE").unwrap(), false),
                (Method::from_bytes(b"patch").unwrap(), false),
                (Method::from_bytes(b"post").unwrap(), false),
                (Method::from_bytes(b"put").unwrap(), false),
                (Method::from_bytes(b"delete").unwrap(), false),
            ] {
                let request = Request::builder()
                    .method(method)
                    .uri(uri.as_str())
                    .body(b"{}")
                    .unwrap();
                assert_eq!(
                    native_pool_write(&request),
                    expected,
                    "{} {uri}",
                    request.method()
                );
            }
        }
    }
}

#[test]
fn excludes_other_provider_routes_and_resource_lookalikes() {
    for uri in [
        "/apis/agents.x-k8s.io/v1beta1/namespaces/test/sandboxes/fixture",
        "/apis/agents.x-k8s.io/v1beta1/namespaces/test/sandboxclaims",
        "/apis/extensions.agents.x-k8s.io/v1beta2/namespaces/test/sandboxclaims",
        "/apis/extensions.agents.x-k8s.io/v1beta1extra/namespaces/test/sandboxclaims",
        "/apis/extensions.agents.x-k8s.io/v1beta1/sandboxclaims",
        "/apis/extensions.agents.x-k8s.io/v1beta1/namespaces/test",
        "/apis/extensions.agents.x-k8s.io/v1beta1/namespaces/sandboxclaims/pods",
        "/apis/extensions.agents.x-k8s.io/v1beta1/namespaces/test/sandboxclaims-extra",
        "/apis/extensions.agents.x-k8s.io/v1beta1/namespaces/test/SandboxClaims",
        "/apis/extensions.agents.x-k8s.io/v1beta1/namespaces/test/%73andboxclaims",
        "/apis/extensions.agents.x-k8s.io/v1beta1/namespaces/test/pods?resource=sandboxclaims",
        "/api/v1/namespaces/test/sandboxclaims",
        "/prefix/apis/extensions.agents.x-k8s.io/v1beta1/namespaces/test/sandboxclaims",
        "https://fixture.invalid//apis/extensions.agents.x-k8s.io/v1beta1/namespaces/test/sandboxclaims",
        "/apis/Extensions.agents.x-k8s.io/v1beta1/namespaces/test/sandboxclaims",
        "/apis/prefix-extensions.agents.x-k8s.io/v1beta1/namespaces/test/sandboxclaims",
        "/apis/extensions.agents.x-k8s.io/v1beta1/namespaces/test/extra-sandboxclaims",
        "/apis/extensions.agents.x-k8s.io/v1beta1/namespaces/test/sandboxwarmpools-extra",
        "/apis/extensions.agents.x-k8s.io/v1beta1/namespaces/test/extra-sandboxwarmpools",
        "/apis/extensions.agents.x-k8s.io/v1beta1/namespaces/test/SandboxWarmPools",
        "/apis/extensions.agents.x-k8s.io/v1beta1/namespaces/test/sandboxtemplates-extra",
        "/apis/extensions.agents.x-k8s.io/v1beta1/namespaces/test/extra-sandboxtemplates",
        "/apis/extensions.agents.x-k8s.io/v1beta1/namespaces/test/SandboxTemplates",
    ] {
        let request = Request::patch(uri).body(()).unwrap();
        assert!(!native_pool_write(&request), "{uri}");
    }
}

#[test]
fn matches_the_resource_in_the_raw_path_segment() {
    for (path, expected) in [
        ("/namespaces/fixture%2Fextra/sandboxclaims", true),
        ("/namespaces/fixture%2Fsandboxclaims/status", false),
        ("/namespaces/fixture//sandboxclaims", false),
    ] {
        let uri = format!("/apis/extensions.agents.x-k8s.io/v1beta1{path}");
        let request = Request::patch(uri.as_str()).body(()).unwrap();
        assert_eq!(native_pool_write(&request), expected, "{uri}");
    }
}

#[test]
fn keeps_the_pool_api_version_used_for_object_identity() {
    const VERSION: &str = NATIVE_POOL_API_VERSION;
    assert_eq!(VERSION, "extensions.agents.x-k8s.io/v1beta1");
}

#[test]
fn scheduler_reason_patterns_respect_exact_edges() {
    for (message, expected) in [
        (r#"persistentvolumeclaim " not found"#, Some("volume")),
        (
            r#"persistentvolumeclaim "fixture-资源" is being deleted"#,
            Some("volume"),
        ),
        (r#"persistentvolumeclaim"fixture" not found"#, None),
        (r#"persistentvolumeclaim "fixture" not Found"#, None),
        (r#"Persistentvolumeclaim "fixture" not found"#, None),
        ("node(s) had untolerated taint {", Some("placement")),
        ("node(s) had untolerated taint ({", None),
        ("exceeded quota: q", Some("quota")),
        ("exceeded quota: .", Some("quota")),
        ("exceeded quota: ", None),
        ("prefix exceeded quota: fixture", None),
        ("Exceeded quota: fixture", None),
        (r#"persistentvolumeclaim fixture" not found"#, None),
        (r#"persistentvolumeclaim fixture" is being deleted"#, None),
        (r#"prefix persistentvolumeclaim "fixture" not found"#, None),
        (
            r#"prefix persistentvolumeclaim "fixture" is being deleted"#,
            None,
        ),
        (r#"persistentvolumeclaim"fixture" is being deleted"#, None),
        (r#"Persistentvolumeclaim "fixture" is being deleted"#, None),
        (r#"persistentvolumeclaim "fixture is being deleted"#, None),
        (r#"persistentvolumeclaim "fixture" is being Deleted"#, None),
        (
            r#"persistentvolumeclaim "fixture" is being deleted on fixture-node"#,
            None,
        ),
        (r#"persistentvolumeclaim "fixture" not fount"#, None),
        (r#"persistentvolumeclaim "fixture" is being deleter"#, None),
        ("node(s) had untolerated taint ", None),
        ("prefix node(s) had untolerated taint {fixture}", None),
        ("Node(s) had untolerated taint {fixture}", None),
    ] {
        assert_eq!(
            scheduling_classes(message).as_slice(),
            expected.as_slice(),
            "{message}"
        );
    }
    let message = r#"persistentvolumeclaim " is being deleted"#;
    assert_eq!(scheduling_classes(message), ["volume"]);
}

#[test]
fn native_pool_writes_keep_namespace_and_resource_boundaries() {
    for (uri, expected) in [
        (
            "/apis/extensions.agents.x-k8s.io/v1beta1/namespaces//sandboxclaims",
            true,
        ),
        (
            "/apis/extensions.agents.x-k8s.io/v1beta1/namespaces/namespaces/sandboxtemplates/status",
            true,
        ),
        (
            "/apis/extensions.agents.x-k8s.io/v1beta1/namespaces/sandboxwarmpools",
            false,
        ),
        (
            "/apis/extensions.agents.x-k8s.io/v1beta1/namespaces/test/namespaces/fixture/sandboxclaims",
            false,
        ),
        (
            "/apis/extensions.agents.x-k8s.io/v1beta1/namespaces%2Ftest/sandboxclaims",
            false,
        ),
        (
            "/apis/extensions.agents.x-k8s.io/v1beta1/namespaces/test/sandboxtemplates%2Fstatus",
            false,
        ),
        (
            "/apis/extensions.agents.x-k8s.io/v1beta1/namespaces/test/pods?next=/namespaces/test/sandboxclaims",
            false,
        ),
        (
            "/apis/extensions.agents.x-k8s.io/v1beta1/namespaces/test?next=/sandboxclaims",
            false,
        ),
    ] {
        let request = Request::delete(uri).body(()).unwrap();
        assert_eq!(native_pool_write(&request), expected, "{uri}");
    }
}

#[test]
fn codex_recovery_refusals_keep_only_the_fixed_labels() {
    use cma_sandbox_adapter::recovery_refusal_code::{redact, PROVIDER_CODES};

    for code in PROVIDER_CODES {
        assert_eq!(redact(Some(code)), code);
    }
    assert_eq!(redact(Some("binary_changed_extra")), "unknown_code");
    assert_eq!(redact(Some("BINARY_CHANGED")), "unknown_code");
    assert_eq!(redact(Some("private provider detail")), "unknown_code");
    assert_eq!(redact(None), "missing_or_invalid_code");
}

#[test]
fn target_startup_policy_refuses_unbound_or_unfinished_evidence() {
    use cma_sandbox_adapter::target_startup_policy::{
        startup_exit_container, startup_expectation_present, startup_subject_matches,
    };

    assert!(startup_expectation_present("sandbox-uid", 1));
    assert!(!startup_expectation_present("sandbox-uid", 0));
    assert!(!startup_expectation_present("", 1));

    let uid = Some("sandbox-uid");
    let running = Some("Running");
    assert!(startup_subject_matches(false, uid, running, "sandbox-uid"));
    assert!(!startup_subject_matches(true, uid, running, "sandbox-uid"));
    assert!(!startup_subject_matches(
        false,
        uid,
        Some("Suspended"),
        "sandbox-uid"
    ));
    assert!(!startup_subject_matches(false, uid, running, "foreign"));
    assert!(!startup_subject_matches(
        false,
        None,
        running,
        "sandbox-uid"
    ));
    assert!(!startup_subject_matches(false, uid, None, "sandbox-uid"));

    let container = Some("containerd://fixture");
    assert_eq!(startup_exit_container(container, -1, true), container);
    assert_eq!(startup_exit_container(container, 1, true), container);
    assert_eq!(startup_exit_container(container, 0, true), None);
    assert_eq!(startup_exit_container(container, 1, false), None);
    assert_eq!(startup_exit_container(Some(""), 1, true), None);
    assert_eq!(startup_exit_container(None, 1, true), None);
}

#[test]
fn target_startup_prefers_current_termination_without_fallback() {
    use cma_sandbox_adapter::target_startup_policy::{
        startup_termination_source, TerminationSource::*,
    };
    assert_eq!(startup_termination_source(Some("active"), None), Prior);
    assert_eq!(
        startup_termination_source(Some("active"), Some(None)),
        Refuse
    );
    assert_eq!(
        startup_termination_source(Some("active"), Some(Some("old"))),
        Refuse
    );
    assert_eq!(
        startup_termination_source(Some("active"), Some(Some("active"))),
        Current
    );
    assert_eq!(startup_termination_source(None, Some(None)), Current);
    assert_eq!(
        startup_termination_source(Some(""), Some(Some("old"))),
        Current
    );
}

#[test]
fn target_startup_revision_and_live_pod_evidence() {
    use cma_sandbox_adapter::target_startup_policy::{
        startup_live_pod_uid, startup_revision_matches,
    };

    assert!(startup_revision_matches(6, 6, Some("hash"), "hash"));
    assert!(!startup_revision_matches(5, 6, Some("hash"), "hash"));
    assert!(!startup_revision_matches(6, 6, Some("Hash"), "hash"));
    assert!(!startup_revision_matches(6, 6, None, "hash"));
    assert_eq!(startup_live_pod_uid(false, Some("uid")), Some("uid"));
    assert_eq!(startup_live_pod_uid(false, Some("")), None);
    assert_eq!(startup_live_pod_uid(false, None), None);
    assert_eq!(startup_live_pod_uid(true, Some("uid")), None);
}

#[test]
fn target_startup_requires_one_exact_template_entry() {
    use cma_sandbox_adapter::target_startup_policy::startup_template_has_runtime_image;

    let wrong = [
        (Some("sidecar"), Some("image")),
        (Some("runtime"), Some("other")),
        (Some("runtime"), None),
        (None, Some("image")),
    ];
    assert!(!startup_template_has_runtime_image(&[], "image"));
    assert!(!startup_template_has_runtime_image(&wrong, "image"));
    let exact = [wrong[0], wrong[1], (Some("runtime"), Some("image"))];
    assert!(startup_template_has_runtime_image(&exact, "image"));
}

#[test]
fn target_startup_accepts_only_exact_qualified_image_ids() {
    use cma_sandbox_adapter::target_startup_policy::startup_image_id_matches;

    let hash = "a".repeat(64);
    let digest = format!("sha256:{hash}");
    let image = format!("registry.example/runtime@{digest}");
    assert_eq!(
        cma_sandbox_adapter::target_startup::image_sha256(&image),
        "-vELkycemRrQWJ5tSvPnXya1-bzmaysbBzZhZQVaHoI"
    );
    for observed in [
        image.clone(),
        digest.clone(),
        format!("docker-pullable://{image}"),
        format!("containerd://{digest}"),
        format!("docker://{digest}"),
        format!("other-registry@old@{digest}"),
    ] {
        assert!(
            startup_image_id_matches(observed.as_bytes(), image.as_bytes()),
            "{observed}"
        );
    }
    for observed in [
        String::new(),
        format!("docker://containerd://{digest}"),
        format!("other://{digest}"),
        format!("other-registry@{digest}@wrong"),
        format!("sha256:{}", "b".repeat(64)),
    ] {
        assert!(
            !startup_image_id_matches(observed.as_bytes(), image.as_bytes()),
            "{observed}"
        );
    }
    for invalid_target in [
        "runtime:latest".into(),
        digest.clone(),
        format!("runtime@sha256:{}", "a".repeat(63)),
        format!("runtime@sha256:{}", "a".repeat(65)),
        format!("runtime@sha256:{}", "A".repeat(64)),
    ] {
        assert!(!startup_image_id_matches(
            invalid_target.as_bytes(),
            invalid_target.as_bytes()
        ));
    }
    let empty_repository = format!("@{digest}");
    assert!(startup_image_id_matches(
        digest.as_bytes(),
        empty_repository.as_bytes()
    ));
}

#[test]
fn target_startup_runtime_name_image_and_readiness_are_exact() {
    use cma_sandbox_adapter::target_startup_policy::{
        startup_runtime_index, startup_runtime_unready, startup_spec_image_matches,
    };

    assert_eq!(
        startup_runtime_index(&["sidecar", "runtime", "runtime"]),
        Some(1)
    );
    assert_eq!(startup_runtime_index(&["Runtime", "runtime-debug"]), None);
    assert!(startup_spec_image_matches("repo:tag", "repo:tag"));
    assert!(!startup_spec_image_matches("repo:Tag", "repo:tag"));
    assert!(startup_runtime_unready(false));
    assert!(!startup_runtime_unready(true));
}

#[test]
fn observation_delay_respects_exact_duration_edges() {
    use cma_sandbox_adapter::observation::refresh_delay;
    use std::time::Duration;

    for (elapsed, expected_millis) in [
        (Duration::ZERO, 20),
        (Duration::new(4, 999_999_999), 20),
        (Duration::from_secs(5), 250),
        (Duration::new(29, 999_999_999), 250),
        (Duration::from_secs(30), 500),
        (Duration::MAX, 500),
    ] {
        assert_eq!(
            refresh_delay(elapsed),
            Duration::from_millis(expected_millis)
        );
    }
}

#[path = "boundary/acp_session_identity.rs"]
mod acp_session_identity;

#[path = "boundary/inspection_timing.rs"]
mod inspection_timing;

#[path = "boundary/managed_context_receipt.rs"]
mod managed_context_receipt;

#[path = "boundary/archive_socket.rs"]
mod archive_socket;

#[path = "boundary/codex_home_plan.rs"]
mod codex_home_plan;

#[path = "boundary/codex_prepared_adoption.rs"]
mod codex_prepared_adoption;

#[path = "boundary/codex_filesystem.rs"]
mod codex_filesystem;

#[path = "boundary/codex_hosted_runtime.rs"]
mod codex_hosted_runtime;

#[path = "boundary/codex_recovery.rs"]
mod codex_recovery;

#[path = "boundary/provider_volumes.rs"]
mod provider_volumes;
#[path = "boundary/home_native_recovery.rs"]
mod home_native_recovery;
#[path = "boundary/home_inventory.rs"]
mod home_inventory;
#[path = "boundary/home_creation.rs"]
mod home_creation;
#[path = "boundary/home_finality_receipts.rs"]
mod home_finality_receipts;

#[path = "boundary/idle_bootstrap.rs"]
mod idle_bootstrap;

#[path = "boundary/receiver_incarnation.rs"]
mod receiver_incarnation;

#[path = "boundary/native_exec.rs"]
mod native_exec;

#[path = "boundary/relay_readiness_retry.rs"]
mod relay_readiness_retry;

#[path = "boundary/native_metrics.rs"]
mod native_metrics;

#[path = "boundary/pod_policy.rs"]
mod pod_policy;

#[path = "boundary/retained_metadata_receipt.rs"]
mod retained_metadata_receipt;

#[path = "boundary/runtime_stream_receiver.rs"]
mod runtime_stream_receiver;

#[path = "boundary/runtime_stream.rs"]
mod runtime_stream;

#[path = "boundary/resume_affinity.rs"]
mod resume_affinity;
#[path = "boundary/resume_placement.rs"]
mod resume_placement;

#[path = "boundary/guarded_mutation.rs"]
mod guarded_mutation;

#[path = "boundary/credential_rotation.rs"]
mod credential_rotation;

#[path = "boundary/attachment_upload.rs"]
mod attachment_upload;

#[path = "boundary/native_home_snapshot.rs"]
mod native_home_snapshot;

#[path = "boundary/memory_preparation.rs"]
mod memory_preparation;

#[path = "boundary/ingress_routing.rs"]
mod ingress_routing;

#[path = "boundary/acp_ownership.rs"]
mod acp_ownership;

#[path = "boundary/tool_confirmation.rs"]
mod tool_confirmation;

#[path = "boundary/hosted_exchange.rs"]
mod hosted_exchange;

#[path = "boundary/prepared_agent_resources.rs"]
mod prepared_agent_resources;

#[path = "boundary/hosted_runtime_status.rs"]
mod hosted_runtime_status;

#[path = "boundary/hosted_hydration.rs"]
mod hosted_hydration;

#[path = "boundary/hosted_context.rs"]
mod hosted_context;

#[path = "boundary/hosted_home.rs"]
mod hosted_home;

#[path = "boundary/hosted_provider_tools.rs"]
mod hosted_provider_tools;

#[path = "boundary/hosted_provider_relay.rs"]
mod hosted_provider_relay;

#[path = "boundary/hosted_provider_binding.rs"]
mod hosted_provider_binding;

#[path = "boundary/hosted_reply.rs"]
mod hosted_reply;

#[path = "boundary/hosted_runtime_decode.rs"]
mod hosted_runtime_decode;

#[path = "boundary/hosted_observation.rs"]
mod hosted_observation;

#[path = "boundary/hosted_sign_in.rs"]
mod hosted_sign_in;

#[path = "boundary/hosted_ingress_components.rs"]
mod hosted_ingress_components;

#[path = "boundary/acp_handshake_settings.rs"]
mod acp_handshake_settings;

#[path = "boundary/protected_setup.rs"]
mod protected_setup;

#[path = "boundary/acp_provider_status.rs"]
mod acp_provider_status;

#[path = "boundary/acp_provider_failure.rs"]
mod acp_provider_failure;

#[path = "boundary/hosted_open_notice.rs"]
mod hosted_open_notice;

#[path = "boundary/hosted_capacity_proof.rs"]
mod hosted_capacity_proof;

#[path = "boundary/hosted_provider_history.rs"]
mod hosted_provider_history;

#[path = "boundary/native_allocation_dispatch.rs"]
mod native_allocation_dispatch;

#[path = "boundary/hosted_acp_write.rs"]
mod hosted_acp_write;

#[path = "boundary/hosted_acp_open_reply_loss.rs"]
mod hosted_acp_open_reply_loss;

#[path = "boundary/hosted_acp_settings_support.rs"]
mod hosted_acp_settings_support;

#[path = "boundary/hosted_acp_declaration.rs"]
mod hosted_acp_declaration;

#[path = "boundary/provider_model.rs"]
mod provider_model;

#[path = "boundary/provider_identity.rs"]
mod provider_identity;

#[path = "boundary/native_runtime_upgrade.rs"]
mod native_runtime_upgrade;
#[path = "boundary/pool_management_status.rs"]
mod pool_management_status;
#[path = "boundary/pool_management_inventory.rs"]
mod pool_management_inventory;
#[path = "boundary/pool_management_selection.rs"]
mod pool_management_selection;
#[path = "boundary/pool_management_target.rs"]
mod pool_management_target;
#[path = "boundary/nonexecuting_evidence.rs"]
mod nonexecuting_evidence;
#[path = "boundary/pool_management_plan.rs"]
mod pool_management_plan;

#[path = "boundary/monitoring_transport.rs"]
mod monitoring_transport;

#[path = "boundary/home_export_job_spec.rs"]
mod home_export_job_spec;

#[path = "boundary/home_export_job_identity.rs"]
mod home_export_job_identity;

#[path = "boundary/home_export_transfer.rs"]
mod home_export_transfer;

#[path = "boundary/home_export_observation.rs"]
mod home_export_observation;

#[path = "boundary/home_snapshot_view.rs"]
mod home_snapshot_view;

#[path = "boundary/home_snapshot_identity.rs"]
mod home_snapshot_identity;

#[path = "boundary/native_home_store.rs"]
mod native_home_store;

#[path = "boundary/native_home_origin.rs"]
mod native_home_origin;

#[path = "boundary/native_home_adoption.rs"]
mod native_home_adoption;

#[path = "boundary/native_pvc.rs"]
mod native_pvc;

#[path = "boundary/runtime_dispatch.rs"]
mod runtime_dispatch;

#[path = "boundary/native_suspend_handoff.rs"]
mod native_suspend_handoff;

#[path = "boundary/home_snapshot_capture_progress.rs"]
mod home_snapshot_capture_progress;

#[path = "boundary/home_view_lifecycle.rs"]
mod home_view_lifecycle;

#[path = "boundary/home_export_job_release.rs"]
mod home_export_job_release;

#[path = "boundary/home_volume_identity.rs"]
mod home_volume_identity;

#[path = "boundary/home_volume_store.rs"]
mod home_volume_store;

#[path = "boundary/archive_core.rs"]
mod archive_core;

#[path = "boundary/permanent_custody.rs"]
mod permanent_custody;

#[path = "boundary/provider_http.rs"]
mod provider_http;

#[path = "boundary/watch_ready.rs"]
mod watch_ready;
#[path = "boundary/watch_timing.rs"]
mod watch_timing;

#[path = "boundary/claim_readiness.rs"]
mod claim_readiness;

#[path = "boundary/pool_claim_guard.rs"]
mod pool_claim_guard;

#[path = "boundary/native_startup_termination.rs"]
mod native_startup_termination;

#[path = "boundary/startup_breaker_policy.rs"]
mod startup_breaker_policy;

#[path = "boundary/nonexecuting_policy.rs"]
mod nonexecuting_policy;

#[path = "boundary/native_home_proof.rs"]
mod native_home_proof;

#[path = "boundary/native_runtime_proof.rs"]
mod native_runtime_proof;

#[path = "boundary/native_runtime_recovery.rs"]
mod native_runtime_recovery;

#[path = "boundary/provider_reclaimer.rs"]
mod provider_reclaimer;

#[path = "boundary/sandbox_owner.rs"]
mod sandbox_owner;

#[path = "boundary/provider_address_policy.rs"]
mod provider_address_policy;

#[path = "boundary/hosted_capacity_recovery.rs"]
mod hosted_capacity_recovery;

#[path = "boundary/provider_attachment_scan.rs"]
mod provider_attachment_scan;

#[path = "boundary/provider_endpoint.rs"]
mod provider_endpoint;

#[path = "boundary/retained_attachment_ready.rs"]
mod retained_attachment_ready;

#[path = "boundary/provider_control_http.rs"]
mod provider_control_http;

#[path = "boundary/native_http_telemetry.rs"]
mod native_http_telemetry;

#[path = "boundary/assignment_transport.rs"]
mod assignment_transport;

#[path = "boundary/native_assignment.rs"]
mod native_assignment;

#[path = "boundary/reflector_cache.rs"]
mod reflector_cache;

#[path = "boundary/reflector_watch.rs"]
mod reflector_watch;

#[path = "boundary/native_funding.rs"]
mod native_funding;

#[path = "boundary/native_sandbox_model.rs"]
mod native_sandbox_model;

#[path = "boundary/attachment_order.rs"]
mod attachment_order;

#[path = "boundary/link_registration.rs"]
mod link_registration;

#[path = "boundary/attachment_discovery.rs"]
mod attachment_discovery;

#[path = "boundary/provider_open.rs"]
mod provider_open;

#[path = "boundary/provider_desktop_policy.rs"]
mod provider_desktop_policy;
#[path = "boundary/provider_desktop.rs"]
mod provider_desktop;

#[path = "boundary/provider_binding_control.rs"]
mod provider_binding_control;

#[path = "boundary/hosted_ownership_retry.rs"]
mod hosted_ownership_retry;

#[path = "boundary/hosted_receiver_selection.rs"]
mod hosted_receiver_selection;

#[path = "boundary/hosted_ownership_recovery.rs"]
mod hosted_ownership_recovery;

#[path = "boundary/native_session_admission.rs"]
mod native_session_admission;

#[path = "boundary/stale_turn_transport.rs"]
mod stale_turn_transport;

#[path = "boundary/context_goal_policy.rs"]
mod context_goal_policy;
#[path = "boundary/retained_json_policy.rs"]
mod retained_json_policy;
#[path = "boundary/managed_context_policy.rs"]
mod managed_context_policy;

#[path = "boundary/hosted_access_tests.rs"]
mod hosted_access_tests;
#[path = "boundary/native_static_network_policy.rs"]
mod native_static_network_policy;

#[path = "boundary/native_home_annotation_patch.rs"]
mod native_home_annotation_patch;

#[path = "boundary/native_home_annotation_watch.rs"]
mod native_home_annotation_watch;

#[path = "boundary/native_runtime_rendering.rs"]
mod native_runtime_rendering;

#[path = "boundary/native_v2_claim_ownership.rs"]
mod native_v2_claim_ownership;

#[path = "boundary/native_claims.rs"]
mod native_claims;

#[path = "boundary/retirement_policy_client.rs"]
mod retirement_policy_client;

#[path = "boundary/native_lifecycle.rs"]
mod native_lifecycle;

#[path = "boundary/native_pool_runtime_admission.rs"]
mod native_pool_runtime_admission;

#[path = "boundary/native_cleanup_inventory.rs"]
mod native_cleanup_inventory;

#[path = "boundary/native_cleanup_pod_metadata.rs"]
mod native_cleanup_pod_metadata;

#[path = "boundary/native_pool_cleanup.rs"]
mod native_pool_cleanup;

#[path = "boundary/native_claim_rollback.rs"]
mod native_claim_rollback;

#[path = "boundary/native_home_inventory.rs"]
mod native_home_inventory;

#[path = "boundary/native_sandbox_census.rs"]
mod native_sandbox_census;

#[path = "boundary/native_v2_cleanup.rs"]
mod native_v2_cleanup;

#[path = "boundary/native_reconciliation.rs"]
mod native_reconciliation;
#[path = "boundary/startup_timing.rs"]
mod startup_timing;

#[path = "boundary/deployment_policy.rs"]
mod deployment_policy;

#[path = "boundary/backend_policy.rs"]
mod backend_policy;

#[path = "boundary/control_correlation_policy.rs"]
mod control_correlation_policy;

#[path = "boundary/deployment_route_policy.rs"]
mod deployment_route_policy;

#[path = "boundary/retained_deployment_policy.rs"]
mod retained_deployment_policy;

#[path = "boundary/deployment_metadata_policy.rs"]
mod deployment_metadata_policy;

#[path = "boundary/runtime_route_policy.rs"]
mod runtime_route_policy;
#[path = "boundary/update_capture.rs"]
mod update_capture;

#[path = "boundary/tool_binding_policy.rs"]
mod tool_binding_policy;

#[path = "boundary/memory_authority_policy.rs"]
mod memory_authority_policy;
#[path = "boundary/acp_evidence_tests.rs"]
mod acp_evidence_tests;
#[path = "boundary/permission_retention_policy.rs"]
mod permission_retention_policy;

#[path = "boundary/output_json_budget_policy.rs"]
mod output_json_budget_policy;

#[path = "boundary/acp_shared_policy.rs"]
mod acp_shared_policy;

#[path = "boundary/acp_mutex_policy.rs"]
mod acp_mutex_policy;


#[path = "boundary/acp_watch_policy.rs"]
mod acp_watch_policy;

#[path = "boundary/subscription_policy.rs"]
mod subscription_policy;

#[path = "boundary/acp_split_policy.rs"]
mod acp_split_policy;

#[path = "boundary/context_refresh_mode.rs"]
mod context_refresh_mode;

#[path = "boundary/acp_socket_policy.rs"]
mod acp_socket_policy;

#[path = "boundary/acp_identity_policy.rs"]
mod acp_identity_policy;

#[path = "boundary/acp_typed_policy.rs"]
mod acp_typed_policy;
#[path = "boundary/native_caller_witness.rs"]
mod native_caller_witness;

#[path = "boundary/desktop_socket.rs"]
mod desktop_socket;

#[path = "boundary/native_http_observation.rs"]
mod native_http_observation;

#[path = "boundary/native_status.rs"]
mod native_status;

#[path = "boundary/native_http_exchange.rs"]
mod native_http_exchange;

#[path = "boundary/hosted_conversation_transport.rs"]
mod hosted_conversation_transport;

#[path = "boundary/acp_inbound_policy.rs"]
mod acp_inbound_policy;

#[path = "boundary/acp_ingress_policy.rs"]
mod acp_ingress_policy;
#[path = "boundary/managed_context_relocation.rs"]
mod managed_context_relocation;

#[path = "boundary/snapshot_export.rs"]
mod snapshot_export;

#[path = "boundary/adapter_error.rs"]
mod adapter_error;

#[path = "boundary/home_port.rs"]
mod home_port;

#[path = "boundary/released_runtime.rs"]
mod released_runtime;

#[path = "boundary/hosted_files.rs"]
mod hosted_files;
