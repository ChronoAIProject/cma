use super::{actor_identity, barrier_identity, frozen_identity};
use crate::resource_revocation::phase;
use crate::revocation_rules::RevocationPhase;
use cma_runtime_wire::resource_execution_protocol as wire;
use layer2_core::{
    AgentId, LaunchId, SandboxId, SubjectId,
    resource_access::{
        ResourceActor, ResourceOwner, ResourceSelector, ResourceShare, ShareChange, ShareMode,
        ShareMutationReceipt,
        execution::{RevocationIntentV1, RevocationOperationV1, RevocationPhaseV1},
    },
};

fn id(raw: &str) -> wire::OpaqueId {
    wire::OpaqueId::new(raw).unwrap()
}

fn digest(raw: char) -> wire::Digest {
    wire::Digest::new(&raw.to_string().repeat(64)).unwrap()
}

fn generation(raw: u64) -> wire::Generation {
    wire::Generation::new(raw).unwrap()
}

fn key() -> wire::RevocationKeyV1 {
    wire::RevocationKeyV1 {
        operation_id: digest('1'),
        family: wire::GrantFamilyKey {
            origin: digest('2'),
            share_id: id("family-share-3"),
            generation: generation(11),
        },
        watermark: generation(13),
    }
}

#[test]
fn raw_actor_attribution_keeps_every_variant_and_field() {
    let person = SubjectId::new("subject-17");
    let examples = [
        (
            ResourceActor::Human {
                subject: person.clone(),
            },
            (0, ["subject-17", "", "", "", ""]),
        ),
        (
            ResourceActor::Api {
                subject: person.clone(),
                delegation_id: None,
            },
            (1, ["subject-17", "", "", "", ""]),
        ),
        (
            ResourceActor::Api {
                subject: person.clone(),
                delegation_id: Some("delegation-19".into()),
            },
            (2, ["subject-17", "delegation-19", "", "", ""]),
        ),
        (
            ResourceActor::Trigger {
                subject: person,
                launch_id: LaunchId("launch-23".into()),
            },
            (3, ["subject-17", "launch-23", "", "", ""]),
        ),
        (
            channel(),
            (4, ["bridge", "grant", "platform", "chat", "sender"]),
        ),
    ];
    for (raw, expected) in &examples {
        assert_eq!(&actor_identity(raw), expected);
    }
}

fn channel() -> ResourceActor {
    ResourceActor::Channel {
        bridge_id: "bridge".into(),
        grant_id: "grant".into(),
        platform: "platform".into(),
        chat_id: "chat".into(),
        sender_id: "sender".into(),
    }
}

fn operation() -> RevocationOperationV1 {
    RevocationOperationV1 {
        protocol: 1,
        key: key(),
        epoch: generation(17),
        intent: RevocationIntentV1 {
            selector: ResourceSelector::Agent {
                agent_id: AgentId("agent-19".into()),
            },
            owner: ResourceOwner::Person {
                subject: SubjectId::new("person-23"),
            },
            actor: channel(),
            key_sha256: digest('3'),
            change: ShareChange::Revoke {
                share_id: "requested-share-29".into(),
            },
            expected_share_revision: 31,
            sandbox_id: SandboxId("sandbox-37".into()),
            sandbox_created_at: "2026-03-01T01:02:03Z".into(),
            ancestry: digest('4'),
            original_policy_revision: 41,
            proposed_id: id("proposal-43"),
            requested_at: "2026-03-02T04:05:06Z".into(),
            fingerprint: digest('5'),
        },
        frozen_members: 47,
        erased_ordinals: Default::default(),
        frozen_at_unix_ms: 53,
        deadline_unix_ms: 10053,
        phase: RevocationPhaseV1::Pending,
    }
}

#[test]
fn raw_frozen_operation_keeps_the_identity_and_change_scope() {
    let mut operation = operation();
    let observed = frozen_identity(&operation).unwrap();
    let expected = [
        "1".repeat(64),
        "2".repeat(64),
        "family-share-3".into(),
        "agent-19".into(),
        "person-23".into(),
        "bridge".into(),
        "grant".into(),
        "platform".into(),
        "chat".into(),
        "sender".into(),
        "3".repeat(64),
        "requested-share-29".into(),
        "sandbox-37".into(),
        "2026-03-01T01:02:03Z".into(),
        "4".repeat(64),
        "proposal-43".into(),
        "2026-03-02T04:05:06Z".into(),
        "5".repeat(64),
    ];
    assert_eq!(observed.text, expected.each_ref().map(String::as_str));
    assert_eq!(
        observed.numbers,
        [11, 13, 17, 0, 0, 4, 0, 31, 41, 47, 53, 10053]
    );

    operation.intent.selector = ResourceSelector::Sandbox {
        sandbox_id: SandboxId("scope-59".into()),
    };
    operation.intent.owner = ResourceOwner::Organization {
        subject: SubjectId::new("org-61"),
    };
    for (mode, tag) in [
        (ShareMode::View, 1),
        (ShareMode::ViewWrite, 2),
        (ShareMode::OrgRoles, 3),
    ] {
        operation.intent.change = ShareChange::SetMode {
            share_id: "mode-share-67".into(),
            mode,
        };
        let observed = frozen_identity(&operation).unwrap();
        assert_eq!(observed.text[3], "scope-59");
        assert_eq!(observed.text[4], "org-61");
        assert_eq!(observed.text[11], "mode-share-67");
        assert_eq!(
            (
                observed.numbers[3],
                observed.numbers[4],
                observed.numbers[6]
            ),
            (1, 1, tag)
        );
    }
    operation.intent.change = ShareChange::Create {
        target_org_id: SubjectId::new("org-71"),
        mode: ShareMode::View,
    };
    assert!(matches!(
        frozen_identity(&operation),
        Err(super::ExecutionError::EvidenceMismatch)
    ));
}

#[test]
fn raw_phase_keeps_pending_and_effective_distinct() {
    let operation = operation();
    assert!(matches!(phase(&operation.phase), RevocationPhase::Pending));
    let intent = operation.intent;
    let effective = RevocationPhaseV1::Effective {
        receipt: Box::new(ShareMutationReceipt {
            operation_id: "1".repeat(64),
            command_fingerprint: "5".repeat(64),
            sandbox_id: intent.sandbox_id,
            sandbox_created_at: intent.sandbox_created_at,
            share: ResourceShare {
                id: "requested-share-29".into(),
                owner: intent.owner,
                selector: intent.selector,
                target_org_id: SubjectId::new("org-73"),
                link: None,
                mode: ShareMode::View,
                issuer_actor: intent.actor.clone(),
                created_at: "2026-02-01T00:00:00Z".into(),
                revoked_at: None,
                revision: 31,
            },
            actor: intent.actor,
            at: intent.requested_at,
            policy_revision: 41,
        }),
    };
    assert!(matches!(phase(&effective), RevocationPhase::Effective));
}

#[test]
fn raw_barrier_keeps_execution_release_and_receiver_binding() {
    let receiver = wire::ReceiverKey {
        kind: wire::ReceiverKind::Runtime,
        instance: id("replica-79"),
        incarnation: digest('6'),
        boot: id("boot-83"),
    };
    let mut receipt = wire::BarrierReceiptV1 {
        protocol: 1,
        request: wire::BarrierRequestV1 {
            protocol: 1,
            revocation: key(),
            member: wire::MemberKey::Execution {
                execution: wire::ExecutionKey {
                    command_id: id("command-89"),
                    command_fingerprint: digest('7'),
                    dispatch_sequence: generation(97),
                    prompt_id: id("prompt-101"),
                    turn_id: id("turn-103"),
                    agent_id: id("agent-107"),
                    receiver: receiver.clone(),
                    attempt: generation(109),
                },
            },
            registration: digest('8'),
            reason: wire::StopReason::ShareRevoked,
        },
        barrier_sequence: generation(113),
        durable_watermark: generation(127),
    };
    let observed = barrier_identity(&receipt);
    let expected = [
        "1".repeat(64),
        "2".repeat(64),
        "family-share-3".into(),
        "8".repeat(64),
        "command-89".into(),
        "7".repeat(64),
        "prompt-101".into(),
        "turn-103".into(),
        "agent-107".into(),
        "replica-79".into(),
        "6".repeat(64),
        "boot-83".into(),
    ];
    assert_eq!(observed.text, expected.each_ref().map(String::as_str));
    assert_eq!(observed.numbers, [1, 113, 127, 1, 11, 13, 0, 0, 0, 97, 109]);

    receipt.request.reason = wire::StopReason::CapabilityNarrowed;
    receipt.request.member = wire::MemberKey::Release {
        release: wire::ReleaseKey {
            response_id: id("response-131"),
            content_fingerprint: digest('9'),
            receiver: wire::ReceiverKey {
                kind: wire::ReceiverKind::ReleaseProducer,
                instance: id("replica-137"),
                incarnation: digest('a'),
                boot: id("boot-139"),
            },
        },
    };
    let observed = barrier_identity(&receipt);
    let expected = [
        "1".repeat(64),
        "2".repeat(64),
        "family-share-3".into(),
        "8".repeat(64),
        "response-131".into(),
        "9".repeat(64),
        "".into(),
        "".into(),
        "".into(),
        "replica-137".into(),
        "a".repeat(64),
        "boot-139".into(),
    ];
    assert_eq!(observed.text, expected.each_ref().map(String::as_str));
    assert_eq!(observed.numbers, [1, 113, 127, 1, 11, 13, 1, 1, 1, 0, 0]);
}
