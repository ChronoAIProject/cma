use super::*;
use crate::sandbox::credential::CredentialError;
use crate::sandbox::worker::settle_revive_credential;
use layer2_core::sandbox::SandboxLifecycleResult;

#[test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
fn access_gap_revive_pauses_with_the_same_home_and_conversation_and_can_be_retried() {
    const WHAT: &str = "access-gap-revive";
    let setup = setup_runtime();
    for missing in [false, true] {
        let link = "https://issuer.example.test/oauth-consent?app=client&service=model";
        let revival = on_fixture_thread(&setup, || async {
            let revival = Revival::admit(false).await;
            let mut stale = revival.revive.clone();
            stale.attempt += 1;
            assert!(matches!(
                settle_revive_credential(
                    &revival.store,
                    &stale,
                    Err(CredentialError::WaitingForAccess)
                )
                .await,
                Err(PhaseBError::CustodyLost)
            ));
            let error = if missing {
                CredentialError::MissingConsent {
                    services: vec!["model".into()],
                    consent_url: Some(link.into()),
                }
            } else {
                CredentialError::WaitingForAccess
            };
            let result =
                settle_revive_credential(&revival.store, &revival.revive, Err(error)).await;
            if missing {
                assert!(matches!(result, Err(PhaseBError::Fatal)));
            } else {
                assert!(
                    matches!(result,Err(PhaseBError::RetryAfter(delay)) if delay==Duration::from_secs(1))
                );
            }
            // The deadline can race the refusal. A named service still takes precedence.
            revival.expire_deadline().await;
            revival
        });
        revival.runtime.allow_rollback();
        let adapter = Arc::new(Interposer::new(revival.runtime.adapter.clone(), None));
        let (worker, _) = on_fixture_thread(&setup, || {
            production_worker(&revival.store, &revival.custody, &adapter)
        });
        let workers = Workers::new(TWO_MIB);
        let sites = sweep_until_settled(&setup, &workers, WHAT, &revival, &worker);
        let paused = on_fixture_thread(&setup, || revival.snapshot());
        assert_eq!(paused.sandbox.status, SandboxStatus::Paused);
        assert!(paused.sandbox.runtime.is_none());
        assert_eq!(
            paused.sandbox.lifecycle.home,
            revival.reviving.lifecycle.home
        );
        assert_eq!(
            paused.sandbox.credential.current,
            revival.reviving.credential.current
        );
        assert_eq!(paused.agent.status, AgentStatus::Paused);
        assert_eq!(paused.agent.conversation, revival.agent.conversation);
        assert_eq!(revival.provider(), (0, 0, 0, 0));
        let result =
            SandboxLifecycleResult::observe(&paused.sandbox, None, SystemTime::now(), false)
                .unwrap();
        assert!(!result.continuing);
        if missing {
            assert_eq!(result.code, Some("service_not_allowed"));
            assert_eq!(result.services.unwrap(), ["model"]);
            assert_eq!(result.consent_url.as_deref(), Some(link));
        } else {
            assert_eq!(result.code, Some("sandbox_revive_access_timeout"));
            assert!(result.services.is_none() && result.consent_url.is_none());
        }
        on_fixture_thread(&setup, || async {
            let next = revival
                .store
                .admit_named_revive_fixture(
                    &paused.sandbox,
                    &revival.revive.lease.owner_member,
                    revival.revive.owner_epoch,
                    "another-revive",
                )
                .await;
            assert!(next.lease.op_fence > revival.revive.lease.op_fence);
            revival.runtime.accept_batch_reply();
            let active = revival.runtime.revive(&next).await;
            assert_eq!(active.status, SandboxStatus::Active);
            assert!(active.lifecycle.committed_revive_failure.is_none());
            assert!(active.lifecycle.revive_consent.is_none());
            let agent = revival
                .store
                .get_agent(&revival.agent.id)
                .await
                .unwrap()
                .unwrap();
            assert_eq!(agent.conversation, paused.agent.conversation);
        });
        on_fixture_thread(&setup, move || revival.remove());
        workers.verify(sites);
    }
}
