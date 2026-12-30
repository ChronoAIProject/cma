#[path = "boundary/cleanup_watch.rs"]
mod cleanup_watch;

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
fn scheduler_taint_reasons_match_kubernetes_formats() {
    for message in [
        "node(s) had untolerated taint {fixture-key: fixture-value}",
        "node(s) had untolerated taint(s)",
        "0/2 nodes are available: 2 node(s) had untolerated taint(s). preemption: 2 no fit.",
    ] {
        assert_eq!(scheduling_classes(message), ["placement"], "{message}");
    }

    for message in [
        "node(s) had untolerated taint (fixture-key: fixture-value)",
        "node(s) had untolerated taint(s): fixture-key",
        "node(s) had untolerated taint(s",
        "prefix node(s) had untolerated taint(s)",
        "Node(s) had untolerated taint(s)",
    ] {
        assert!(scheduling_classes(message).is_empty(), "{message}");
    }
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
fn archive_attribute_bounds_preserve_exact_observations() {
    use cma_sandbox_adapter::archive_source::attributes_policy::{
        attribute_slot_available, bounded_attribute_bytes, exact_attribute_read,
    };

    assert!(attribute_slot_available(127));
    assert!(!attribute_slot_available(128));
    assert_eq!(bounded_attribute_bytes(0, 0), Some((0, 0)));
    assert_eq!(bounded_attribute_bytes(0, 1_048_576), Some((1_048_576, 1_048_576)));
    assert_eq!(bounded_attribute_bytes(0, 1_048_577), None);
    assert_eq!(bounded_attribute_bytes(1_048_575, 1), Some((1, 1_048_576)));
    assert_eq!(bounded_attribute_bytes(1_048_576, 1), None);
    assert_eq!(bounded_attribute_bytes(usize::MAX, 1), None);
    assert_eq!(bounded_attribute_bytes(0, -1), None);
    assert!(exact_attribute_read(0, 0));
    assert!(exact_attribute_read(3, 3));
    assert!(!exact_attribute_read(3, 2));
    assert!(!exact_attribute_read(3, 4));
    assert!(!exact_attribute_read(0, -1));
}

#[test]
fn archive_private_file_checks_owner_modes_and_size() {
    use cma_sandbox_adapter::archive_source::private_file_policy::{
        archive_file_mode_allowed, archive_owner_size_allowed, archive_publication_parent_allowed,
    };

    assert!(archive_file_mode_allowed(0o100600));
    assert!(!archive_file_mode_allowed(0o100640));
    assert!(!archive_file_mode_allowed(0o100601));
    assert!(archive_owner_size_allowed(501, 501, 4096, 4096));
    assert!(!archive_owner_size_allowed(501, 501, 4097, 4096));
    assert!(!archive_owner_size_allowed(502, 501, 4096, 4096));
    assert!(archive_publication_parent_allowed(501, 501, 0o40755));
    assert!(!archive_publication_parent_allowed(501, 501, 0o40775));
    assert!(!archive_publication_parent_allowed(501, 501, 0o40757));
    assert!(!archive_publication_parent_allowed(502, 501, 0o40755));
}

#[test]
fn retained_output_identity_keeps_distinct_refusals() {
    use cma_sandbox_adapter::retained_output_identity::{session_id_refusal, SessionIdCheck};

    for (id, expected) in [
        (SessionIdCheck::Missing, Some("missing")),
        (SessionIdCheck::NonString, Some("not_string")),
        (SessionIdCheck::String("live"), None),
        (SessionIdCheck::String("livE"), Some("different")),
        (SessionIdCheck::String("live "), Some("different")),
    ] {
        assert_eq!(session_id_refusal(id, "live"), expected);
    }
}

fn snapshot_request_fixture() -> cma_sandbox_adapter::HomeSnapshotRequest {
    use cma_sandbox_adapter::{
        HomeSnapshotRequest, HomeVolumeAttachment, HomeVolumePolicy, HomeVolumeReceipt,
        HomeVolumeRequest,
    };
    HomeSnapshotRequest {
        capture_id: "capture-é".into(),
        epoch: 0x0102_0304_0506_0708,
        home: HomeVolumeAttachment {
            request: HomeVolumeRequest {
                volume_id: "home-one".into(),
                sandbox_id: "sbx_one".into(),
                policy: HomeVolumePolicy {
                    mode: Default::default(),
                    storage_class: "test-home".into(),
                    capacity_gib: 4,
                    template_name: "seed".into(),
                    template_generation: "seed-uid".into(),
                },
                scope: None,
            },
            receipt: HomeVolumeReceipt {
                native_authority: None,
                volume_id: "home-one".into(),
                request_sha256: "2b309f645f5ad226edb8b520f6152d94a8e60b63156d2fac8a6e79dc7a588be6"
                    .into(),
                storage_reference: "disk-one".into(),
                storage_generation: "disk-uid".into(),
            },
        },
        snapshot_class: "snapshot-class".into(),
    }
}

#[test]
fn snapshot_request_digest_pins_legacy_fields_and_utf8_widths() {
    use cma_sandbox_adapter::AdapterError;

    let mut request = snapshot_request_fixture();
    request.validate().unwrap();
    assert_eq!(
        request.computed_sha256(),
        "917bf5e2f5866882e195f1896bb31ea3704c7664ed77194dfd5d37f597e8fea8"
    );
    let mut header = request.clone();
    header.capture_id = format!("{}a", "é".repeat(126));
    header.snapshot_class = "c".repeat(253);
    header.validate().unwrap();
    let bad_capture =
        AdapterError::Rejected("home snapshot authority does not match its capture".into());
    header.capture_id.push('b');
    assert_eq!(header.validate().unwrap_err(), bad_capture);
    header.capture_id.pop();
    header.snapshot_class.push('c');
    assert_eq!(header.validate().unwrap_err(), bad_capture);
    header.snapshot_class = "class\u{0080}name".into();
    assert_eq!(header.validate().unwrap_err(), bad_capture);
    header.snapshot_class = "snapshot-class".into();
    header.epoch = 0;
    assert_eq!(header.validate().unwrap_err(), bad_capture);

    request.home.receipt.request_sha256 = "stale".into();
    assert_eq!(
        request.computed_sha256(),
        "b1088b9dec9b9b8ed428111a3115b5091d02b54d310ad4383b61109c55f2fd90"
    );
    request.epoch = 0;
    assert_eq!(
        request.validate().unwrap_err(),
        AdapterError::Rejected("home storage receipt does not match its allocation".into())
    );
}

#[test]
fn snapshot_receipt_requires_source_authority_and_exact_provider_fields() {
    use cma_sandbox_adapter::{AdapterError, HomeSnapshotReceipt};

    let mut request = snapshot_request_fixture();
    let receipt = HomeSnapshotReceipt {
        capture_id: "capture-é".into(),
        request_sha256: "917bf5e2f5866882e195f1896bb31ea3704c7664ed77194dfd5d37f597e8fea8".into(),
        snapshot_reference: format!("{}a", "é".repeat(126)),
        snapshot_generation: "generation".into(),
    };
    receipt.validate_for(&request).unwrap();
    let bad_receipt =
        AdapterError::Rejected("home snapshot authority does not match its capture".into());
    for invalid in [
        HomeSnapshotReceipt {
            capture_id: "another-capture".into(),
            ..receipt.clone()
        },
        HomeSnapshotReceipt {
            request_sha256: "f".repeat(64),
            ..receipt.clone()
        },
        HomeSnapshotReceipt {
            snapshot_reference: "é".repeat(127),
            ..receipt.clone()
        },
        HomeSnapshotReceipt {
            snapshot_generation: " gen".into(),
            ..receipt.clone()
        },
    ] {
        assert_eq!(invalid.validate_for(&request).unwrap_err(), bad_receipt);
    }
    request.home.receipt.request_sha256.clear();
    let bad_source_receipt = HomeSnapshotReceipt {
        capture_id: "wrong".into(),
        ..receipt
    };
    assert_eq!(
        bad_source_receipt.validate_for(&request).unwrap_err(),
        AdapterError::Rejected("home storage receipt does not match its allocation".into()),
    );
}

#[test]
fn snapshot_export_clock_preserves_timestamp_and_refusal_order() {
    use cma_sandbox_adapter::{
        AdapterError, HomeSnapshotConversationIdentity, HomeSnapshotExportRequest,
        HomeSnapshotObservation, HomeSnapshotReceipt,
    };

    let mut request = HomeSnapshotExportRequest {
        snapshot: snapshot_request_fixture(),
        observation: HomeSnapshotObservation {
            receipt: HomeSnapshotReceipt {
                capture_id: "capture-é".into(),
                request_sha256: "917bf5e2f5866882e195f1896bb31ea3704c7664ed77194dfd5d37f597e8fea8"
                    .into(),
                snapshot_reference: "snapshot-one".into(),
                snapshot_generation: "snapshot-uid".into(),
            },
            captured_at: Some("1970-01-01T00:00:00Z".into()),
            ready: true,
        },
        runtime_generation: 1,
        conversations: vec![HomeSnapshotConversationIdentity {
            agent_id: "a".into(),
            conversation_id: "conversation-one".into(),
        }],
    };
    assert_eq!(request.capture_time_unix_seconds().unwrap(), 0);
    assert_eq!(
        request.computed_sha256().unwrap(),
        "c364995ad00b77a15b2bbed86d7c7922817d331c0e58bce6afd1feb8354723cb",
    );
    request.observation.captured_at = Some("1970-01-01T01:00:00+01:00".into());
    assert_eq!(request.capture_time_unix_seconds().unwrap(), 0);
    assert_eq!(
        request.computed_sha256().unwrap(),
        "7bcb910557fdca4acd0a7c2a8e1b6809b40d65df213537b6340c4df3f18fce82",
    );

    let export_refusal =
        AdapterError::Rejected("snapshot export authority or receipt is inconsistent".into());
    request.observation.captured_at = Some("1969-12-31T23:59:59.999Z".into());
    assert_eq!(request.capture_time_unix_seconds().unwrap(), 0);
    request.observation.captured_at = Some("1969-12-31T23:59:59Z".into());
    request.validate().unwrap();
    assert_eq!(
        request.capture_time_unix_seconds().unwrap_err(),
        export_refusal
    );
    request.observation.captured_at = Some("1970-01-01T00:00:00Z".into());
    request.runtime_generation = 0;
    assert_eq!(request.validate().unwrap_err(), export_refusal);
    request.runtime_generation = 1;
    request.observation.ready = false;
    assert_eq!(request.validate().unwrap_err(), export_refusal);
    request.observation.ready = true;
    for timestamp in [None, Some("unparsed".into())] {
        request.observation.captured_at = timestamp;
        assert_eq!(request.validate().unwrap_err(), export_refusal);
    }

    request.snapshot.home.receipt.request_sha256.clear();
    assert_eq!(
        request.capture_time_unix_seconds().unwrap_err(),
        AdapterError::Rejected("home storage receipt does not match its allocation".into()),
    );
}

#[test]
fn snapshot_export_conversation_authority_is_bounded_and_ordered() {
    use cma_sandbox_adapter::{
        AdapterError, HomeSnapshotConversationIdentity, HomeSnapshotExportRequest,
    };

    fn identity(
        agent_id: impl Into<String>,
        conversation_id: impl Into<String>,
    ) -> HomeSnapshotConversationIdentity {
        HomeSnapshotConversationIdentity {
            agent_id: agent_id.into(),
            conversation_id: conversation_id.into(),
        }
    }

    let validate = HomeSnapshotExportRequest::validate_conversations;
    validate(&[]).unwrap();
    validate(&[identity("A_0-.".repeat(12) + "A_0-", "é".repeat(128))]).unwrap();
    let refused =
        AdapterError::Rejected("snapshot export authority or receipt is inconsistent".into());
    for pair in [
        identity("", "one"),
        identity("a".repeat(65), "one"),
        identity(".reserved", "one"),
        identity("café", "one"),
        identity("a", ""),
        identity("a", "é".repeat(128) + "a"),
        identity("a", "one\u{a0}"),
        identity("a", "on\u{85}e"),
    ] {
        assert_eq!(validate(&[pair]).unwrap_err(), refused);
    }
    let a = identity("a", "one");
    let b = identity("b", "two");
    validate(&[a.clone(), b.clone()]).unwrap();
    for pair in [
        [b, a.clone()],
        [a.clone(), identity("a", "two")],
        [a, identity("b", "one")],
    ] {
        assert_eq!(validate(&pair).unwrap_err(), refused);
    }
    let mut identities: Vec<_> = (0..256)
        .map(|index| identity(format!("a-{index:03}"), format!("conversation-{index:03}")))
        .collect();
    validate(&identities).unwrap();
    identities.push(identity("a-256", "conversation-256"));
    assert_eq!(validate(&identities).unwrap_err(), refused);
}
