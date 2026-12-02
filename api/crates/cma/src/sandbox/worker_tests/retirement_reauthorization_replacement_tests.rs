use super::retirement_reauthorization_disable_tests::{assert_same_debt, ReauthorizationFixture};
use crate::outbox::credential::CredentialFailure;
use crate::store::outbox_debts::{AttemptError, AttemptResult, WriteDisposition};
use layer2_core::{sandbox::RetirementAuthorityVersion, OutboxStatus};

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn retirement_reauthorization_replaces_an_admission_after_the_owner_callback() {
    for generation in [None, Some(7)] {
        let original = RetirementAuthorityVersion {
            grant: [3; 16],
            scope: [4; 32],
            granted_at_ms: 1_700_000_000_000,
            token_generation: generation.map(|value| value - 1),
        };
        let fixture =
            ReauthorizationFixture::open("sbx_k1_replacement_reauthorization", Some(original))
                .await;
        let parked = fixture.park().await;
        let admitted = RetirementAuthorityVersion {
            grant: [1; 16],
            scope: original.scope,
            granted_at_ms: original.granted_at_ms + 1,
            token_generation: generation,
        };
        fixture.callback(admitted);
        let (row, claim) = fixture.claim("fixture-admitting-worker").await;
        let initial = fixture.effect(&row, true).await.unwrap();
        assert_eq!(
            initial,
            AttemptResult::Readmit {
                admission: admitted
            }
        );
        assert_eq!(
            fixture.finish_claim(&claim, initial).await,
            WriteDisposition::Applied(OutboxStatus::Pending)
        );
        let before = fixture.row().await;
        assert_same_debt(&parked, &before);
        assert_eq!(
            before
                .get_document("reauthorization_admission")
                .unwrap()
                .get_str("grant_id")
                .unwrap(),
            "01".repeat(16)
        );

        let replacement = RetirementAuthorityVersion {
            grant: [2; 16],
            scope: original.scope,
            granted_at_ms: admitted.granted_at_ms + 1,
            token_generation: Some(8),
        };
        let (row, replacing) = fixture.claim("fixture-replacing-worker").await;
        assert_eq!(row.reauthorization_admission, Some(admitted));
        let claimed = fixture.row().await;
        for refused in [
            RetirementAuthorityVersion {
                scope: [9; 32],
                ..replacement
            },
            RetirementAuthorityVersion {
                grant: [5; 16],
                granted_at_ms: admitted.granted_at_ms,
                ..replacement
            },
        ] {
            fixture.callback(refused);
            assert_eq!(
                fixture.effect(&row, true).await,
                Err(CredentialFailure::Retry(
                    AttemptError::ReauthorizationRequired
                ))
            );
            assert_eq!(fixture.row().await, claimed);
            assert!(fixture.calls().is_empty());
        }
        fixture.callback(replacement);
        let readmission = fixture.effect(&row, true).await.unwrap();
        assert_eq!(
            readmission,
            AttemptResult::Readmit {
                admission: replacement
            }
        );
        assert_eq!(
            fixture.finish_claim(&claim, readmission.clone()).await,
            WriteDisposition::Superseded
        );
        assert_eq!(fixture.row().await, claimed);
        assert_eq!(
            fixture.finish_claim(&replacing, readmission).await,
            WriteDisposition::Applied(OutboxStatus::Pending)
        );

        let after = fixture.row().await;
        let saved = after.get_document("reauthorization_admission").unwrap();
        assert_eq!(saved.get_str("grant_id").unwrap(), "02".repeat(16));
        assert_eq!(saved.get_str("scope_digest").unwrap(), "04".repeat(32));
        assert_eq!(
            saved.get_i64("granted_at_ms").unwrap(),
            replacement.granted_at_ms as i64
        );
        assert_eq!(saved.get_i64("token_generation").unwrap(), 8);
        assert_same_debt(&before, &after);
        assert_eq!(
            after.get_i64("claim_revision").unwrap(),
            before.get_i64("claim_revision").unwrap() + 1
        );
        assert!(after.get("claim").is_none());
        assert_eq!(fixture.custody_count().await, 1);
        assert!(fixture.calls().is_empty());
        fixture.assert_slot_released().await;

        let (row, successor) = fixture.claim("fixture-successor").await;
        assert_eq!(row.reauthorization_admission, Some(replacement));
        let settled = fixture.effect(&row, true).await.unwrap();
        assert!(matches!(settled, AttemptResult::Settled { .. }));
        assert_eq!(
            fixture.finish_claim(&successor, settled).await,
            WriteDisposition::Applied(OutboxStatus::Settled)
        );
        assert_eq!(
            fixture
                .calls()
                .iter()
                .filter(|call| **call == "delete_removed_key")
                .count(),
            1
        );
        assert_eq!(fixture.custody_count().await, 0);
        fixture.assert_slot_released().await;
        fixture.finish().await;
    }
}
