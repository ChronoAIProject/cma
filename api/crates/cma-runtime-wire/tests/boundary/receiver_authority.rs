use cma_runtime_wire::resource_execution_protocol::*;

fn receiver(kind: ReceiverKind) -> ReceiverKey {
    ReceiverKey {
        kind,
        instance: OpaqueId::new("instance").unwrap(),
        incarnation: Digest::new(&"a".repeat(64)).unwrap(),
        boot: OpaqueId::new("boot").unwrap(),
    }
}

fn digest(c: char) -> Digest {
    Digest::new(&c.to_string().repeat(64)).unwrap()
}

fn generation(n: u64) -> Generation {
    Generation::new(n).unwrap()
}

fn release() -> ReleaseKey {
    ReleaseKey {
        response_id: OpaqueId::new("response").unwrap(),
        content_fingerprint: digest('b'),
        receiver: receiver(ReceiverKind::ReleaseProducer),
    }
}

fn execution_barrier() -> BarrierRequestV1 {
    BarrierRequestV1 {
        protocol: 1,
        revocation: RevocationKeyV1 {
            operation_id: digest('1'),
            family: GrantFamilyKey {
                origin: digest('2'),
                share_id: OpaqueId::new("shared").unwrap(),
                generation: generation(3),
            },
            watermark: generation(4),
        },
        member: MemberKey::Execution {
            execution: ExecutionKey {
                command_id: OpaqueId::new("command").unwrap(),
                command_fingerprint: digest('3'),
                dispatch_sequence: generation(2),
                prompt_id: OpaqueId::new("prompt").unwrap(),
                turn_id: OpaqueId::new("turn").unwrap(),
                agent_id: OpaqueId::new("agent").unwrap(),
                receiver: receiver(ReceiverKind::Runtime),
                attempt: generation(1),
            },
        },
        registration: digest('4'),
        reason: StopReason::ShareRevoked,
    }
}

#[test]
fn execution_and_release_use_separate_audiences_and_grant_revisions() {
    use ExecutionOperation::*;
    use ProtectedCapability as Cap;
    for (operation, capability) in [
        (Prompt, Cap::Prompt),
        (RecoverablePrompt, Cap::Prompt),
        (Steer, Cap::Prompt),
        (PermissionAnswer, Cap::ResolveApproval),
        (Configure, Cap::OperateAgent),
        (ContextChange, Cap::OperateAgent),
    ] {
        assert_eq!(operation.capability(), capability);
    }
    let request = execution_barrier();
    assert_eq!(request.member.receiver(), &receiver(ReceiverKind::Runtime));
    let mut wrong = request.clone();
    let MemberKey::Execution { execution } = &mut wrong.member else {
        unreachable!()
    };
    execution.receiver.kind = ReceiverKind::ReleaseProducer;
    assert_eq!(wrong.validate(), Err(ProtocolError::AudienceMismatch));
    wrong.protocol = 2;
    assert_eq!(wrong.validate(), Err(ProtocolError::Unsupported));
    let release_member = MemberKey::Release { release: release() };
    assert_eq!(
        release_member.receiver(),
        &receiver(ReceiverKind::ReleaseProducer)
    );
    for revision in [2, 3, 4] {
        let basis = ExecutionBasisV1::Share {
            grant: GrantKey {
                family: request.revocation.family.clone(),
                share_revision: generation(revision),
                target_ancestry: digest('a'),
                capability: Cap::ReadHistory,
                policy_revision: generation(3),
                actor: digest('2'),
            },
        };
        assert_eq!(basis.capability(), Cap::ReadHistory);
        assert_eq!(basis.family(), Some(&request.revocation.family));
        assert_eq!(
            basis.validate(),
            if revision == 4 {
                Err(ProtocolError::InvalidIdentity)
            } else {
                Ok(())
            }
        );
    }
    let independent = ExecutionBasisV1::IndependentOwner {
        owner: digest('b'),
        actor: digest('3'),
        target_ancestry: digest('4'),
        capability: Cap::ReadFiles,
    };
    assert!(independent.family().is_none());
    assert_eq!(independent.capability(), Cap::ReadFiles);
}

fn share_basis(capability: ProtectedCapability) -> ExecutionBasisV1 {
    ExecutionBasisV1::Share {
        grant: GrantKey {
            family: execution_barrier().revocation.family,
            share_revision: generation(3),
            target_ancestry: digest('b'),
            capability,
            policy_revision: generation(3),
            actor: digest('c'),
        },
    }
}

#[test]
fn member_and_share_boundaries_cover_generation_edges() {
    use ProtocolError::*;
    let execution = execution_barrier();
    let release = BarrierRequestV1 {
        member: MemberKey::Release { release: release() },
        ..execution.clone()
    };

    for mut request in [execution, release] {
        assert_eq!(request.member.validate(), Ok(()));
        assert_eq!(request.validate(), Ok(()));
        match &mut request.member {
            MemberKey::Execution { execution } => {
                execution.receiver.kind = ReceiverKind::ReleaseProducer
            }
            MemberKey::Release { release } => release.receiver.kind = ReceiverKind::Runtime,
        }
        assert_eq!(request.member.validate(), Err(AudienceMismatch));
        assert_eq!(request.validate(), Err(AudienceMismatch));
        for protocol in [0, 2, u32::MAX] {
            request.protocol = protocol;
            assert_eq!(request.validate(), Err(Unsupported));
        }
    }

    let maximum = 9_223_372_036_854_775_807;
    for (share, policy, expected) in [
        (1, 1, Ok(())),
        (1, 2, Ok(())),
        (2, 1, Err(InvalidIdentity)),
        (maximum - 1, maximum, Ok(())),
        (maximum, maximum, Ok(())),
        (maximum, maximum - 1, Err(InvalidIdentity)),
    ] {
        let mut basis = share_basis(ProtectedCapability::ReadDetails);
        let ExecutionBasisV1::Share { grant } = &mut basis else {
            unreachable!()
        };
        grant.share_revision = generation(share);
        grant.policy_revision = generation(policy);
        assert_eq!(basis.validate(), expected, "{share} {policy}");
    }
    let independent = ExecutionBasisV1::IndependentOwner {
        owner: digest('1'),
        actor: digest('2'),
        target_ancestry: digest('3'),
        capability: ProtectedCapability::ReadFiles,
    };
    assert_eq!(independent.validate(), Ok(()));
}
