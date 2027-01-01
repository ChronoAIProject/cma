use super::{capability_kind, grant_fields, intent_fields, provider_outcome};
use crate::effect_intent_identity::{EffectAuthority, EffectGrant};
use crate::resource_effect_rules::ProviderOutcome;
use cma_runtime_wire::resource_execution_protocol as wire;

fn id(value: &str) -> wire::OpaqueId {
    wire::OpaqueId::new(value).unwrap()
}

fn digest(byte: char) -> wire::Digest {
    wire::Digest::new(&byte.to_string().repeat(64)).unwrap()
}

fn generation(value: u64) -> wire::Generation {
    wire::Generation::new(value).unwrap()
}

#[test]
fn raw_provider_status_keeps_every_outcome() {
    for (raw, expected) in [
        (wire::EffectOutcome::Prepared, ProviderOutcome::Prepared),
        (
            wire::EffectOutcome::SubmissionUnknown,
            ProviderOutcome::SubmissionUnknown,
        ),
        (wire::EffectOutcome::Submitted, ProviderOutcome::Submitted),
        (
            wire::EffectOutcome::CommitConfirmed,
            ProviderOutcome::CommitConfirmed,
        ),
        (wire::EffectOutcome::Rejected, ProviderOutcome::Rejected),
        (
            wire::EffectOutcome::ReconciliationRequired,
            ProviderOutcome::ReconciliationRequired,
        ),
    ] {
        assert_eq!(provider_outcome(raw), expected);
    }
}

#[test]
fn raw_effect_keeps_identity_for_each_receiver_operation_and_key() {
    let mut raw = wire::EffectIntentV1 {
        effect_id: id("effect-17"),
        execution: wire::ExecutionKey {
            command_id: id("command-19"),
            command_fingerprint: digest('a'),
            dispatch_sequence: generation(23),
            prompt_id: id("prompt-29"),
            turn_id: id("turn-31"),
            agent_id: id("agent-37"),
            receiver: wire::ReceiverKey {
                kind: wire::ReceiverKind::Runtime,
                instance: id("replica-41"),
                incarnation: digest('b'),
                boot: id("boot-43"),
            },
            attempt: generation(47),
        },
        registration: digest('c'),
        grant: wire::ExecutionBasisV1::IndependentOwner {
            owner: digest('d'),
            actor: digest('e'),
            target_ancestry: digest('f'),
            capability: wire::ProtectedCapability::OperateAgent,
        },
        operation: wire::EffectOperationClass::ModelRequest,
        request_digest: digest('1'),
        provider_idempotency: None,
    };
    let verify = |raw: &wire::EffectIntentV1, kind, operation, key| {
        let actual = intent_fields(raw);
        assert_eq!(actual.id, "effect-17");
        assert_eq!(actual.execution.command, "command-19");
        assert_eq!(actual.execution.fingerprint, "a".repeat(64));
        assert_eq!(actual.execution.dispatch, 23);
        assert_eq!(actual.execution.prompt, "prompt-29");
        assert_eq!(actual.execution.turn, "turn-31");
        assert_eq!(actual.execution.agent, "agent-37");
        assert_eq!(actual.execution.receiver.kind, kind);
        assert_eq!(actual.execution.receiver.instance, "replica-41");
        assert_eq!(actual.execution.receiver.incarnation, "b".repeat(64));
        assert_eq!(actual.execution.receiver.boot, "boot-43");
        assert_eq!(actual.execution.attempt, 47);
        assert_eq!(actual.registration, "c".repeat(64));
        assert_eq!(actual.operation, operation);
        assert_eq!(actual.request, "1".repeat(64));
        assert_eq!(actual.provider_idempotency, key);
        let EffectGrant::Owner(authority) = actual.grant else {
            panic!("owner grant")
        };
        check_authority(authority);
    };
    verify(&raw, 0, 0, None);
    raw.execution.receiver.kind = wire::ReceiverKind::ReleaseProducer;
    raw.operation = wire::EffectOperationClass::ToolRequest;
    raw.provider_idempotency = Some(digest('2'));
    let key = "2".repeat(64);
    verify(&raw, 1, 1, Some(key.as_str()));
    raw.operation = wire::EffectOperationClass::RepositoryRequest;
    verify(&raw, 1, 2, Some(key.as_str()));
}

fn check_authority(authority: EffectAuthority<'_>) {
    assert_eq!(authority.owner, "d".repeat(64));
    assert_eq!(authority.actor, "e".repeat(64));
    assert_eq!(authority.target, "f".repeat(64));
    assert_eq!(authority.capability, 6);
}

#[test]
fn raw_grant_keeps_each_authority_scope_and_capability() {
    let share = wire::ExecutionBasisV1::Share {
        grant: wire::GrantKey {
            family: wire::GrantFamilyKey {
                origin: digest('3'),
                share_id: id("share-53"),
                generation: generation(59),
            },
            share_revision: generation(61),
            target_ancestry: digest('4'),
            capability: wire::ProtectedCapability::ReadHistory,
            policy_revision: generation(67),
            actor: digest('5'),
        },
    };
    let EffectGrant::Share(actual) = grant_fields(&share) else {
        panic!("share grant")
    };
    assert_eq!(actual.origin, "3".repeat(64));
    assert_eq!(actual.share, "share-53");
    assert_eq!(actual.generation, 59);
    assert_eq!(actual.share_revision, 61);
    assert_eq!(actual.target, "4".repeat(64));
    assert_eq!(actual.capability, 1);
    assert_eq!(actual.policy_revision, 67);
    assert_eq!(actual.actor, "5".repeat(64));

    let independent = |authority| wire::ExecutionBasisV1::Independent {
        authority,
        owner: digest('d'),
        actor: digest('e'),
        target_ancestry: digest('f'),
        capability: wire::ProtectedCapability::OperateAgent,
    };
    let operator = independent(wire::IndependentAuthorityV1::GlobalOperator);
    let EffectGrant::Operator(authority) = grant_fields(&operator) else {
        panic!("operator grant")
    };
    check_authority(authority);
    let organization = independent(wire::IndependentAuthorityV1::OwningOrganization {
        issuer: digest('6'),
        organization: digest('7'),
        role: digest('8'),
    });
    let EffectGrant::Organization {
        authority,
        issuer,
        organization,
        role,
    } = grant_fields(&organization)
    else {
        panic!("organization grant")
    };
    check_authority(authority);
    assert_eq!(issuer, "6".repeat(64));
    assert_eq!(organization, "7".repeat(64));
    assert_eq!(role, "8".repeat(64));
    let binding = independent(wire::IndependentAuthorityV1::ExternalBinding {
        binding: digest('9'),
        generation: generation(71),
    });
    let EffectGrant::Binding {
        authority,
        binding,
        generation,
    } = grant_fields(&binding)
    else {
        panic!("binding grant")
    };
    check_authority(authority);
    assert_eq!(binding, "9".repeat(64));
    assert_eq!(generation, 71);

    for (raw, expected) in [
        (wire::ProtectedCapability::ReadDetails, 0),
        (wire::ProtectedCapability::ReadHistory, 1),
        (wire::ProtectedCapability::ReadArtifacts, 2),
        (wire::ProtectedCapability::ReadFiles, 3),
        (wire::ProtectedCapability::Prompt, 4),
        (wire::ProtectedCapability::ResolveApproval, 5),
        (wire::ProtectedCapability::OperateAgent, 6),
    ] {
        assert_eq!(capability_kind(raw), expected);
    }
}
