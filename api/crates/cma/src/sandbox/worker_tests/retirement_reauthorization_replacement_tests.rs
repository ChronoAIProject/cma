use super::*;
use layer2_core::sandbox::RetirementAuthorityVersion;

#[tokio::test]
async fn retirement_reauthorization_replaces_an_admission_after_the_owner_callback() {
    for generation in [None, Some(7)] {
        let h = Harness::new(Vec::new(), 0, Duration::from_secs(30)).await;
        let parked = park_for_owner_reauthorization(&h, true).await;
        let recovery = parked.work.retirement_credential_recovery.unwrap();
        let admitted = RetirementAuthorityVersion {
            grant: [1; 16],
            scope: recovery.expected_scope,
            granted_at_ms: recovery.newer_than_ms + 1,
            token_generation: generation,
        };
        *h.credentials.retirement_authority.lock().unwrap() = Some(admitted);
        let id = &parked.id;
        h.run(id, stamp_time(&parked.work.ready_at)).await;
        let before_callback = h.stored(id).await;
        assert_eq!(
            before_callback
                .work
                .retirement_credential_recovery
                .as_ref()
                .unwrap()
                .admitted,
            Some(admitted)
        );

        // The callback changes owner authority while its wake sees an already admitted row.
        let replacement = RetirementAuthorityVersion {
            grant: [2; 16],
            scope: if generation.is_none() {
                [4; 32]
            } else {
                admitted.scope
            },
            granted_at_ms: admitted.granted_at_ms + 1,
            token_generation: Some(8),
        };
        *h.credentials.retirement_authority.lock().unwrap() = Some(replacement);
        let due = stamp_time(&before_callback.work.ready_at);
        let peer = h.worker_with("peer", h.credentials.clone(), Duration::from_secs(30));
        let revokes = || {
            h.actions
                .snapshot()
                .into_iter()
                .filter(|action| action.starts_with("revoke:"))
                .collect::<Vec<_>>()
        };
        assert!(peer.run_one(id, due).await.unwrap());
        let readmitted = h.stored(id).await;
        let recovery = readmitted
            .work
            .retirement_credential_recovery
            .as_ref()
            .unwrap();
        assert_eq!(recovery.admitted, Some(replacement));
        assert!(!recovery.authorization_updated);
        let previous = before_callback
            .in_flight_operation()
            .expect("admitted retirement lease");
        assert_eq!(readmitted.in_flight_operation(), Some(previous));
        assert_eq!(readmitted.work.ready_at, before_callback.work.ready_at);
        assert!(readmitted.revision > before_callback.revision);
        assert!(readmitted.work.lease.is_none());
        assert_eq!(
            readmitted.credential.revoke_debt,
            parked.credential.revoke_debt
        );
        assert!(revokes().is_empty());

        let successor = h.worker_with("successor", h.credentials.clone(), Duration::from_secs(30));
        assert!(successor.run_one(id, due).await.unwrap());
        let key = &parked.credential.revoke_debt[0].provider_key_id;
        assert_eq!(revokes(), [format!("revoke:{key}")]);
        assert!(h.stored(id).await.credential.revoke_debt.is_empty());
    }
}
