use cma_runtime_wire::resource_execution_protocol::{
    Digest, OpaqueId, ProtocolError, ReceiverChallengeV1, ReceiverKey, ReceiverKind,
};

#[test]
fn receiver_lease_keeps_bounds_and_refusal_order() {
    let bytes = br#"{"protocol":1,"receiver":{"kind":"runtime","instance":"runtime","incarnation":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","boot":"boot"},"nonce":"nonce","created_tick_ms":2,"deadline_tick_ms":3002}"#;
    let valid: ReceiverChallengeV1 = serde_json::from_slice(bytes).unwrap();
    assert_eq!(serde_json::to_vec(&valid).unwrap(), bytes);
    let wrong = ReceiverKey {
        boot: OpaqueId::new("other").unwrap(),
        ..valid.receiver.clone()
    };

    for mismatch in [
        wrong.clone(),
        ReceiverKey {
            kind: ReceiverKind::ReleaseProducer,
            ..valid.receiver.clone()
        },
        ReceiverKey {
            instance: OpaqueId::new("other-instance").unwrap(),
            ..valid.receiver.clone()
        },
        ReceiverKey {
            incarnation: Digest::new(&"b".repeat(64)).unwrap(),
            ..valid.receiver.clone()
        },
    ] {
        assert!(!valid.receiver.same_receiver(&mismatch));
        assert_eq!(
            valid.check_at(&mismatch, 500),
            Err(ProtocolError::AudienceMismatch)
        );
    }
    assert!(valid.receiver.same_receiver(&valid.receiver));
    assert_eq!(valid.validate(), Ok(()));
    assert_eq!(
        valid.check_at(&valid.receiver, 1),
        Err(ProtocolError::Expired)
    );
    assert_eq!(valid.check_at(&valid.receiver, 2), Ok(()));
    assert_eq!(valid.check_at(&valid.receiver, 3001), Ok(()));
    assert_eq!(
        valid.check_at(&valid.receiver, 3002),
        Err(ProtocolError::Expired)
    );
    assert_eq!(
        valid.check_at(&wrong, 3002),
        Err(ProtocolError::AudienceMismatch)
    );

    for deadline_tick_ms in [0, 2, 3003] {
        let invalid = ReceiverChallengeV1 {
            deadline_tick_ms,
            ..valid.clone()
        };
        assert_eq!(invalid.validate(), Err(ProtocolError::InvalidIdentity));
        assert_eq!(
            invalid.check_at(&wrong, 3002),
            Err(ProtocolError::InvalidIdentity)
        );
        let unsupported = ReceiverChallengeV1 {
            protocol: 2,
            ..invalid
        };
        assert_eq!(unsupported.validate(), Err(ProtocolError::Unsupported));
        assert_eq!(
            unsupported.check_at(&wrong, 3002),
            Err(ProtocolError::Unsupported)
        );
    }
    let last = ReceiverChallengeV1 {
        created_tick_ms: u64::MAX - 1,
        deadline_tick_ms: u64::MAX,
        ..valid
    };
    assert_eq!(last.check_at(&last.receiver, u64::MAX - 1), Ok(()));
    assert_eq!(
        last.check_at(&last.receiver, u64::MAX),
        Err(ProtocolError::Expired)
    );
}
