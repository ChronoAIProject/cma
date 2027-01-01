use cma_sandbox_domain::outbox_debt::*;
use cma_types::{CompensationDebtKind, SandboxId, SubjectId};
use serde_json::{from_value, json, to_value};

#[test]
fn shared_outbox_records_keep_original_storage_shape() {
    let target = CredentialTarget::Mint {
        mint_op_id: "mint".into(),
        provider_identity: "provider".into(),
        request_digest: "digest".into(),
    };
    assert_eq!(
        to_value(&target).unwrap(),
        json!({"kind":"mint","mint_op_id":"mint","provider_identity":"provider","request_digest":"digest"})
    );
    assert!(from_value::<CredentialTarget>(
        json!({"kind":"mint","mint_op_id":"mint","provider_identity":"provider","request_digest":"digest","foreign":true})
    ).is_err());

    let reference = DebtRef {
        key: "debt".into(),
        kind: CompensationDebtKind::CredentialRevoke,
        origin_fence: 7,
    };
    let groups = ExpectedDebtGroups {
        credential: ExpectedDebtGroup::Debts {
            debts: vec![reference],
        },
        channel: ExpectedDebtGroup::NoEffect {
            evidence_id: "channel".into(),
        },
        home: ExpectedDebtGroup::NoEffect {
            evidence_id: "home".into(),
        },
    };
    let stored = json!({
        "credential":{"disposition":"debts","debts":[{"key":"debt","kind":"credential_revoke","origin_fence":7}]},
        "channel":{"disposition":"no_effect","evidence_id":"channel"},
        "home":{"disposition":"no_effect","evidence_id":"home"}
    });
    assert_eq!(to_value(&groups).unwrap(), stored);
    assert_eq!(from_value::<ExpectedDebtGroups>(stored).unwrap(), groups);
    assert!(from_value::<ExpectedDebtGroup>(json!({
        "disposition":"no_effect","evidence_id":"home","unexpected":0
    }))
    .is_err());

    let origin = OwnerSlotReleaseOrigin {
        op_id: None,
        op_fence: 17,
    };
    assert_eq!(
        to_value(origin).unwrap(),
        json!({"op_id":null,"op_fence":17})
    );
    let no_effect = RetirementNoEffectProof {
        evidence_id: "evidence".into(),
        kind: CompensationDebtKind::ChannelUnbind,
        owner_id: SubjectId("owner".into()),
        sandbox_id: SandboxId("sandbox".into()),
        op_id: "retire".into(),
        origin_fence: 6,
    };
    assert_eq!(
        to_value(&no_effect).unwrap(),
        json!({"evidence_id":"evidence","kind":"channel_unbind","owner_id":"owner","sandbox_id":"sandbox","op_id":"retire","origin_fence":6})
    );

    let cleanup_shape = json!({
        "claim_key":"claim-key","pool_id":"pool","claim_name":"claim",
        "sandbox_id":"sandbox","is_prepared_refill":true
    });
    let cleanup = from_value::<PoolClaimCleanupPayload>(cleanup_shape.clone()).unwrap();
    assert_eq!(cleanup.claim_uid, None);
    assert_eq!(cleanup.last_known_pvc_uid, None);
    assert_eq!(to_value(cleanup).unwrap(), cleanup_shape);
    assert!(from_value::<PoolClaimCleanupPayload>(json!({
        "claim_key":"claim-key","pool_id":"pool","claim_name":"claim","sandbox_id":"sandbox",
        "is_prepared_refill":false,"provider":"unrecognized"
    }))
    .is_err());
}
