use serde_json::{json, Value};

use super::*;

const BASE_CAPABILITIES: [&str; 3] = ["conversation_wire", "owned_attachment", "durable_output"];

fn image(component: &str, digest: char) -> String {
    format!(
        "example.invalid/{component}@sha256:{}",
        digest.to_string().repeat(64)
    )
}

fn image_row(component: &str, digest: char, release: &str, features: &[&str]) -> Value {
    let capabilities = BASE_CAPABILITIES
        .into_iter()
        .chain(features.iter().copied())
        .collect::<Vec<_>>();
    json!({
        "image": image(component, digest),
        "release": release,
        "capabilities": capabilities
    })
}

fn document() -> Value {
    json!({
        "schema": "cma-runtime-compatibility-v1",
        "target": {
            "agent_manager": image("manager", 'a'),
            "event_gateway": image("gateway", 'b')
        },
        "lanes": [
            {
                "lane": "agent",
                "epoch": 2,
                "minimum_release": "1.9.0",
                "images": [
                    image_row("agent", 'f', "1.8.0", &["workspace_removal"]),
                    image_row("agent", '6', "1.9.0", &[]),
                    image_row("agent", '5', "1.10.0", &["browser"]),
                    image_row("agent", '1', "1.11.0", &["browser", "resource_preparation", "process_restart"])
                ],
                "revoked": [image("agent", '0')]
            },
            {
                "lane": "machine",
                "epoch": 3,
                "minimum_release": "2.4.0",
                "images": [
                    image_row("machine", '2', "2.3.0", &[]),
                    image_row("machine", '3', "2.4.0", &["browser"]),
                    image_row("machine", '4', "2.5.0", &[])
                ],
                "revoked": []
            }
        ]
    })
}

fn manifest(document: &Value) -> Result<CompatibilityManifest, CompatibilityManifestError> {
    CompatibilityManifest::from_verified_json(document.to_string().as_bytes())
}

fn request<'a>(document: &'a Value, pinned_image: &'a str) -> CompatibilityRequest<'a> {
    CompatibilityRequest {
        target: QualificationTarget {
            agent_manager: document["target"]["agent_manager"].as_str().unwrap(),
            event_gateway: document["target"]["event_gateway"].as_str().unwrap(),
        },
        lane: ReleasedLane::Agent,
        epoch: NonZeroU32::new(2).unwrap(),
        pinned_image: Some(pinned_image),
        availability: ImageAvailability::Unobserved,
        operation: RuntimeOperation::Execution,
    }
}

#[test]
fn exact_oldest_retained_and_latest_images_are_qualified_per_lane() {
    let document = document();
    let manifest = manifest(&document).unwrap();
    for (component, lane, epoch, digests) in [
        ("agent", ReleasedLane::Agent, 2, &['6', '5', '1'][..]),
        ("machine", ReleasedLane::Machine, 3, &['3', '4'][..]),
    ] {
        for digest in digests {
            let pin = image(component, *digest);
            let request = CompatibilityRequest {
                lane,
                epoch: NonZeroU32::new(epoch).unwrap(),
                ..request(&document, &pin)
            };
            let assessment = assess_runtime_compatibility(Some(&manifest), request);
            assert_eq!(assessment.state(), CompatibilityState::Supported);
            assert_eq!(assessment.action(), CompatibilityAction::None);
        }
    }
    for (component, digest, lane, epoch) in [
        ("agent", 'f', ReleasedLane::Agent, 2),
        ("machine", '2', ReleasedLane::Machine, 3),
    ] {
        let pin = image(component, digest);
        let request = CompatibilityRequest {
            lane,
            epoch: NonZeroU32::new(epoch).unwrap(),
            ..request(&document, &pin)
        };
        let assessment = assess_runtime_compatibility(Some(&manifest), request);
        assert_eq!(assessment.state(), CompatibilityState::UpdateRequired);
        assert_eq!(assessment.reason(), CompatibilityReason::BelowMinimum);
    }
}

#[test]
fn qualification_does_not_transfer_to_another_build_pair_epoch_lane_or_digest() {
    use CompatibilityReason as Reason;
    let document = document();
    let manifest = manifest(&document).unwrap();
    let pin = image("agent", '6');
    let alt_build = image("gateway", 'c');
    let alt_image = image("agent", 'e');
    let wrong_repo = image("other-agent", '6');
    let target = request(&document, &pin).target;
    for request in [
        CompatibilityRequest {
            target: QualificationTarget {
                event_gateway: &alt_build,
                ..target
            },
            ..request(&document, &pin)
        },
        CompatibilityRequest {
            target: QualificationTarget {
                agent_manager: &alt_build,
                ..target
            },
            ..request(&document, &pin)
        },
        CompatibilityRequest {
            epoch: NonZeroU32::new(9).unwrap(),
            ..request(&document, &pin)
        },
    ] {
        assert_eq!(
            assess_runtime_compatibility(Some(&manifest), request).reason(),
            Reason::QualificationUnavailable
        );
    }
    for request in [
        CompatibilityRequest {
            lane: ReleasedLane::Machine,
            epoch: NonZeroU32::new(3).unwrap(),
            ..request(&document, &pin)
        },
        request(&document, &alt_image),
        request(&document, &wrong_repo),
        request(&document, "example.invalid/agent:latest"),
        CompatibilityRequest {
            pinned_image: None,
            ..request(&document, &pin)
        },
    ] {
        assert_eq!(
            assess_runtime_compatibility(Some(&manifest), request).reason(),
            Reason::ImageUnknown
        );
    }
    assert_eq!(
        assess_runtime_compatibility(None, request(&document, &pin)).state(),
        CompatibilityState::Unverifiable
    );
}

#[test]
fn mandatory_and_optional_capabilities_have_different_scope() {
    use CompatibilityReason as Reason;
    let mut document = document();
    let pin = image("agent", '5');
    let legacy_pin = image("agent", 'f');
    let latest = image("agent", '1');
    let initial = manifest(&document).unwrap();
    for (operation, expected) in [
        (RuntimeOperation::Execution, Reason::Qualified),
        (RuntimeOperation::Browser, Reason::Qualified),
        (
            RuntimeOperation::ResourcePreparation,
            Reason::CapabilityUnavailable,
        ),
        (
            RuntimeOperation::ProcessRestart,
            Reason::CapabilityUnavailable,
        ),
        (
            RuntimeOperation::WorkspaceRemoval,
            Reason::CapabilityUnavailable,
        ),
    ] {
        let assessment = assess_runtime_compatibility(
            Some(&initial),
            CompatibilityRequest {
                operation,
                ..request(&document, &pin)
            },
        );
        assert_eq!(assessment.reason(), expected);
        if expected == Reason::CapabilityUnavailable {
            assert_eq!(assessment.state(), CompatibilityState::FeatureLimited);
        }
    }
    for operation in [
        RuntimeOperation::ProcessRestart,
        RuntimeOperation::ResourcePreparation,
    ] {
        assert_eq!(
            assess_runtime_compatibility(
                Some(&initial),
                CompatibilityRequest {
                    operation,
                    ..request(&document, &latest)
                },
            )
            .state(),
            CompatibilityState::Supported
        );
    }
    for missing in BASE_CAPABILITIES {
        document["lanes"][0]["images"][2]["capabilities"] = json!(BASE_CAPABILITIES
            .iter()
            .copied()
            .filter(|capability| *capability != missing)
            .chain(["browser", "workspace_removal"])
            .collect::<Vec<_>>());
        let manifest = manifest(&document).unwrap();
        for operation in [RuntimeOperation::Execution, RuntimeOperation::Browser] {
            let assessment = assess_runtime_compatibility(
                Some(&manifest),
                CompatibilityRequest {
                    operation,
                    ..request(&document, &pin)
                },
            );
            assert_eq!(assessment.reason(), Reason::BaselineUnavailable);
            assert_eq!(assessment.state(), CompatibilityState::UpdateRequired);
        }
        for removable in [&pin, &legacy_pin] {
            assert_eq!(
                assess_runtime_compatibility(
                    Some(&manifest),
                    CompatibilityRequest {
                        operation: RuntimeOperation::WorkspaceRemoval,
                        ..request(&document, removable)
                    },
                )
                .state(),
                CompatibilityState::Supported
            );
        }
    }
}

#[test]
fn unknown_unpullable_and_revoked_have_distinct_redacted_results() {
    use CompatibilityReason as Reason;
    let document = document();
    let manifest = manifest(&document).unwrap();
    let pin = image("agent", '6');
    let revoked = image("agent", '0');
    let unknown = image("agent", 'e');
    assert_eq!(
        assess_runtime_compatibility(Some(&manifest), request(&document, &unknown)).reason(),
        Reason::ImageUnknown
    );
    let unrelated_failure = assess_runtime_compatibility(
        Some(&manifest),
        CompatibilityRequest {
            availability: ImageAvailability::Unavailable { image: &unknown },
            ..request(&document, &pin)
        },
    );
    assert_eq!(unrelated_failure.reason(), Reason::Qualified);
    for (image, reason, state) in [
        (&pin, Reason::ImageUnavailable, "unverifiable"),
        (&revoked, Reason::ImageRevoked, "revoked"),
    ] {
        let assessment = assess_runtime_compatibility(
            Some(&manifest),
            CompatibilityRequest {
                availability: ImageAvailability::Unavailable { image },
                ..request(&document, image)
            },
        );
        assert_eq!(assessment.reason(), reason);
        assert_eq!(
            serde_json::to_value(assessment).unwrap(),
            json!({
                "state": state,
                "reason": if reason == Reason::ImageRevoked { "image_revoked" } else { "image_unavailable" },
                "action": "review_update"
            })
        );
    }
}

#[test]
fn malformed_or_ambiguous_manifests_fail_before_assessment() {
    use CompatibilityManifestError as Error;
    let original = document();
    let cases = [
        (
            "/schema",
            json!("cma-runtime-compatibility-v2"),
            Error::UnsupportedSchema,
        ),
        (
            "/target/agent_manager",
            original["target"]["event_gateway"].clone(),
            Error::InvalidEvidence,
        ),
        (
            "/target/event_gateway",
            json!("example.invalid/gateway:latest"),
            Error::InvalidEvidence,
        ),
        ("/lanes", json!([]), Error::InvalidEvidence),
        (
            "/lanes/1",
            original["lanes"][0].clone(),
            Error::InvalidEvidence,
        ),
        ("/lanes/0/epoch", json!(0), Error::InvalidFormat),
        (
            "/lanes/0/minimum_release",
            json!("v1.9.0"),
            Error::InvalidFormat,
        ),
        (
            "/lanes/0/minimum_release",
            json!("1.9.1"),
            Error::InvalidEvidence,
        ),
        (
            "/lanes/0/images/1/capabilities",
            json!(["browser"]),
            Error::InvalidEvidence,
        ),
        (
            "/lanes/0/images/2/capabilities",
            json!(["invented"]),
            Error::InvalidFormat,
        ),
        (
            "/lanes/0/images/0",
            original["lanes"][0]["images"][1].clone(),
            Error::InvalidEvidence,
        ),
        (
            "/lanes/0/images/3/image",
            json!("example.invalid/agent:latest"),
            Error::InvalidEvidence,
        ),
        (
            "/lanes/0/revoked",
            json!([image("agent", '1'), image("agent", '1')]),
            Error::InvalidEvidence,
        ),
    ];
    for (pointer, value, expected) in cases {
        let mut document = original.clone();
        *document.pointer_mut(pointer).unwrap() = value;
        assert_eq!(manifest(&document).unwrap_err(), expected, "{pointer}");
    }
    assert_eq!(
        CompatibilityManifest::from_verified_json(&vec![b' '; 256 * 1024 + 1]).unwrap_err(),
        Error::Oversized
    );
}
