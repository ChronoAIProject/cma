use super::*;
use cma_types::DeterministicKeyTree;

fn candidate(origin: Option<Origin>, payload: DebtPayload, attempts: u64) -> DebtCandidate {
    DebtCandidate {
        debt_key: "debt".into(),
        sandbox_id: "sandbox".into(),
        kind: CompensationDebtKind::ChannelUnbind,
        mint_quiescence_anchor_ms: None,
        credential_issuance_authority: None,
        next_attempt_at_ms: 1,
        origin_fence: Some(7),
        shard_id: 3,
        attempts,
        claim_revision: Some(attempts),
        owner_id: SubjectId::new("owner"),
        origin,
        payload,
        reauthorization_parked: false,
        reauthorization_admission: None,
        sealed_grant: None,
        stored_origin_fence: None,
        stored_claim: None,
        stored_claim_revision: None,
        stored_effect: Document::new(),
    }
}

#[test]
fn only_a_recorded_origin_with_a_readable_payload_names_an_effect() {
    let origin = Origin {
        resource: DebtResource::Sandbox(SandboxId("sandbox".into())),
        sandbox_id: SandboxId("sandbox".into()),
        owner_id: SubjectId::new("owner"),
        op_id: "operation".into(),
        op_fence: 7,
        write_fence: 9,
    };
    let readable = || DebtPayload::Channels(Vec::new());
    // Every other payload that can be read names the same effect of the same target, and another one of another target.
    for payload in [
        DebtPayload::Credentials(Vec::new()),
        DebtPayload::HomeGroup(Vec::new()),
        DebtPayload::MigratedCredential {
            mint: None,
            key_ids: Vec::new(),
            unobserved: true,
        },
        DebtPayload::MigratedHome(Document::new()),
    ] {
        let debt = candidate(Some(origin.clone()), payload, 0);
        let key = debt.effect_key("unbind", "target");
        assert!(key.is_some());
        assert_ne!(key, debt.effect_key("unbind", "other"));
    }
    let damaged = || DebtPayload::Invalid(AttemptError::InvalidPayload);
    let expected = DeterministicKeyTree::new("sandbox", "operation", 7).compensation_effect_key(
        CompensationDebtKind::ChannelUnbind,
        "unbind",
        "target",
    );
    // A retry of the same debt keeps the key. Each other value changes it.
    for attempts in [0, 1, 8] {
        let debt = candidate(Some(origin.clone()), readable(), attempts);
        assert_eq!(debt.effect_key("unbind", "target"), Some(expected.clone()));
        assert_ne!(debt.effect_key("unbind", "other"), Some(expected.clone()));
        assert_ne!(debt.effect_key("revoke", "target"), Some(expected.clone()));
    }
    assert!(candidate(None, readable(), 0)
        .effect_key("unbind", "target")
        .is_none());
    assert!(candidate(Some(origin), damaged(), 0)
        .effect_key("unbind", "target")
        .is_none());
    assert!(candidate(None, damaged(), 0)
        .effect_key("unbind", "target")
        .is_none());
}
