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
    let operator = ExecutionBasisV1::Independent {
        authority: IndependentAuthorityV1::GlobalOperator,
        owner: digest('5'),
        actor: digest('6'),
        target_ancestry: digest('7'),
        capability: Cap::ReadArtifacts,
    };
    assert_eq!(operator.family(), None);
    assert_eq!(operator.capability(), Cap::ReadArtifacts);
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
fn barrier_and_finality_receipts_preserve_refusal_order() {
    use ProtocolError::*;
    let request = execution_barrier();
    let mut barrier = BarrierReceiptV1 {
        protocol: 1,
        request: request.clone(),
        barrier_sequence: generation(5),
        durable_watermark: generation(4),
    };
    assert_eq!(barrier.validate_for(&request), Ok(()));
    let mut changed = request.clone();
    changed.revocation.family.share_id = OpaqueId::new("other-share").unwrap();
    assert_eq!(barrier.validate_for(&changed), Err(EvidenceMismatch));
    let MemberKey::Execution { execution } = &mut changed.member else {
        unreachable!()
    };
    execution.attempt = generation(2);
    changed.revocation = request.revocation.clone();
    assert_eq!(barrier.validate_for(&changed), Err(EvidenceMismatch));
    let MemberKey::Execution { execution } = &mut changed.member else {
        unreachable!()
    };
    execution.receiver.kind = ReceiverKind::ReleaseProducer;
    assert_eq!(barrier.validate_for(&changed), Err(AudienceMismatch));
    barrier.protocol = 2;
    assert_eq!(barrier.validate_for(&changed), Err(Unsupported));
    barrier.protocol = 1;
    let mut stop = StopReceiptV1 {
        protocol: 1,
        barrier,
        stop_sequence: generation(6),
        evidence: StopEvidenceKind::CooperativeQuiescence,
        quiescence: QuiescenceV1 {
            queues_purged: true,
            descendants_absent: true,
            output_closed: true,
            submitters_closed: true,
            pending_local_effects_settled: true,
            local_changes_digest: digest('4'),
            effects: EffectJournalV1 {
                high_water: 3,
                digest: digest('5'),
                unresolved_count: 3,
            },
        },
    };
    assert_eq!(stop.validate_for(&request), Ok(()));
    stop.stop_sequence = generation(5);
    assert_eq!(stop.validate_for(&request), Err(EvidenceMismatch));
    stop.stop_sequence = generation(6);
    stop.quiescence.effects.unresolved_count = 4;
    assert_eq!(stop.quiescence.validate(), Err(EvidenceMismatch));
    stop.quiescence.effects.unresolved_count = 3;
    stop.quiescence.pending_local_effects_settled = false;
    assert_eq!(stop.validate_for(&request), Err(EvidenceMismatch));
    let request = BarrierRequestV1 {
        member: MemberKey::Release { release: release() },
        ..request
    };
    let mut receipt = ReleaseReceiptV1 {
        protocol: 1,
        barrier: BarrierReceiptV1 {
            request: request.clone(),
            ..stop.barrier
        },
        close_sequence: generation(6),
        producers_closed: true,
        pending_chunks_discarded: true,
        transport_drained: true,
        released_bytes: 22,
    };
    assert_eq!(receipt.validate_for(&request), Ok(()));
    receipt.close_sequence = generation(5);
    assert_eq!(receipt.validate_for(&request), Err(EvidenceMismatch));
    receipt.close_sequence = generation(6);
    receipt.transport_drained = false;
    assert_eq!(receipt.validate_for(&request), Err(EvidenceMismatch));
}

#[test]
fn release_permits_require_exact_successor_evidence() {
    use ProtocolError::*;
    let mut previous = ReleasePermitV1 {
        protocol: 1,
        release: release(),
        basis: share_basis(ProtectedCapability::ReadFiles),
        registration: digest('a'),
        challenge: ReceiverChallengeV1 {
            protocol: 1,
            receiver: receiver(ReceiverKind::ReleaseProducer),
            nonce: OpaqueId::new("previous").unwrap(),
            created_tick_ms: 40,
            deadline_tick_ms: 70,
        },
        sequence: generation(1),
    };
    let mut next = previous.clone();
    next.sequence = generation(2);
    next.challenge.nonce = OpaqueId::new("current").unwrap();
    next.challenge.created_tick_ms = 41;
    next.challenge.deadline_tick_ms = 71;
    assert_eq!(next.validate_after(&previous), Ok(()));
    let mut changed = next.clone();
    changed.release.response_id = OpaqueId::new("other-response").unwrap();
    assert_eq!(changed.validate_after(&previous), Err(EvidenceMismatch));
    changed = next.clone();
    changed.basis = share_basis(ProtectedCapability::ReadHistory);
    assert_eq!(changed.validate_after(&previous), Err(EvidenceMismatch));
    changed.basis = share_basis(ProtectedCapability::Prompt);
    assert_eq!(changed.validate(), Err(EvidenceMismatch));
    changed.challenge.protocol = 2;
    assert_eq!(changed.validate(), Err(Unsupported));
    changed = next.clone();
    changed.challenge.nonce = previous.challenge.nonce.clone();
    assert_eq!(changed.validate_after(&previous), Err(EvidenceMismatch));
    previous.sequence = generation(9_223_372_036_854_775_807);
    assert_eq!(next.validate_after(&previous), Err(InvalidIdentity));
    changed = next;
    changed.registration = digest('b');
    assert_eq!(changed.validate_after(&previous), Err(EvidenceMismatch));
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
