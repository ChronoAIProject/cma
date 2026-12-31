use cma_sandbox_domain::{profiles::sandbox::ModelAccess, status::SandboxStatus};
use cma_sandbox_ops::suggestion_worker_rules::*;

#[test]
fn suggestion_owner_scope_rule() {
    assert!(suggestion_owner_scope("own", "own", "own"));
    assert!(!suggestion_owner_scope("own", "own", "other"));
    assert!(!suggestion_owner_scope("own", "other", "own"));
}

#[test]
fn suggestion_value_matches_rule() {
    assert!(suggestion_value_matches("unchanged", "unchanged"));
    assert!(!suggestion_value_matches("key-one", "key-two"));
    assert!(!suggestion_value_matches("digest-one", "digest-two"));
}

#[test]
fn suggestion_runtime_authorized_rule() {
    use ModelAccess::{ChronoaiManaged, OwnCredentials};
    use SandboxStatus::{Active, Paused};
    assert!(suggestion_runtime_authorized(
        Active,
        ChronoaiManaged,
        false,
        Some(7),
        Some(7)
    ));
    assert!(!suggestion_runtime_authorized(
        Active,
        ChronoaiManaged,
        false,
        Some(7),
        Some(8)
    ));
    assert!(!suggestion_runtime_authorized(
        Active,
        ChronoaiManaged,
        false,
        None,
        None
    ));
    assert!(!suggestion_runtime_authorized(
        Active,
        ChronoaiManaged,
        true,
        Some(7),
        Some(7)
    ));
    assert!(!suggestion_runtime_authorized(
        Active,
        OwnCredentials,
        false,
        Some(7),
        Some(7)
    ));
    assert!(!suggestion_runtime_authorized(
        Paused,
        ChronoaiManaged,
        false,
        Some(7),
        Some(7)
    ));
}

#[test]
fn suggestion_expiry_permits_rule() {
    assert!(suggestion_expiry_permits(Some(161), 100, 60));
    assert!(!suggestion_expiry_permits(Some(160), 100, 60));
    assert!(!suggestion_expiry_permits(None, 100, 60));
    assert!(!suggestion_expiry_permits(Some(u64::MAX), u64::MAX, 1));
}

#[test]
fn suggestion_running_rule() {
    assert!(suggestion_running(Some(1), 1));
    assert!(!suggestion_running(Some(5), 1));
    assert!(!suggestion_running(None, 1));
}

#[test]
fn suggestion_slot_available_rule() {
    assert!(suggestion_slot_available(0));
    assert!(suggestion_slot_available(1));
    assert!(!suggestion_slot_available(2));
    assert!(!suggestion_slot_available(3));
}

#[test]
fn suggestion_tick_succeeded_rule() {
    assert!(suggestion_tick_succeeded(&Some(Ok::<u32, u32>(3))));
    assert!(!suggestion_tick_succeeded(&Some(Err::<u32, u32>(4))));
    assert!(!suggestion_tick_succeeded(&None::<Result<u32, u32>>));
}

#[test]
fn suggestion_credential_authorized_rule() {
    assert!(suggestion_credential_authorized(true, true, 5, Some(6)));
    assert!(!suggestion_credential_authorized(true, true, 5, Some(5)));
    assert!(!suggestion_credential_authorized(true, false, 0, Some(6)));
    assert!(!suggestion_credential_authorized(false, true, 0, Some(6)));
    assert!(suggestion_credential_authorized(true, true, 0, None));
    assert!(!suggestion_credential_authorized(true, true, 1, None));
}

#[tokio::test(start_paused = true)]
async fn scheduler_caps_in_flight_claims_and_drains_on_shutdown() {
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    };
    use std::time::Duration;

    use cma_sandbox_ops::suggestion_worker::{SuggestionWorker, TitleProxy, TitleRuntimeEndpoint};
    use layer2_core::{
        sandbox::{
            agent_io::AnswerContext, store::InMemorySandboxStore, suggestions::*, AgentReadError,
            Sandbox,
        },
        AgentId, SubjectId,
    };
    use tokio::sync::{watch, Semaphore};

    struct HeldClaims {
        started: AtomicUsize,
        release: Semaphore,
    }

    #[async_trait::async_trait]
    impl SuggestionStore for HeldClaims {
        async fn read_suggestions(
            &self,
            _: &SubjectId,
            _: &AgentId,
            _: AnswerContext,
        ) -> Result<SuggestionReading, AgentReadError> {
            panic!("no work was claimed")
        }

        async fn claim_suggestions(
            &self,
            _: u64,
        ) -> Result<Option<SuggestionWork>, AgentReadError> {
            self.started.fetch_add(1, Ordering::SeqCst);
            self.release.acquire().await.unwrap().forget();
            Ok(None)
        }

        async fn complete_suggestions(
            &self,
            _: &SuggestionWork,
            _: SuggestionCompletion,
        ) -> Result<(), AgentReadError> {
            panic!("no work was claimed")
        }
    }

    struct UnusedEndpoint;

    #[async_trait::async_trait]
    impl TitleRuntimeEndpoint for UnusedEndpoint {
        async fn endpoint(&self, _: &Sandbox) -> Option<TitleProxy> {
            panic!("no work was claimed")
        }
    }

    let claims = Arc::new(HeldClaims {
        started: AtomicUsize::new(0),
        release: Semaphore::new(0),
    });
    let worker = SuggestionWorker::new(
        Arc::new(InMemorySandboxStore::default()),
        claims.clone(),
        |_, _| Box::pin(async { panic!("no work was claimed") }),
        Arc::new(UnusedEndpoint),
        "fixture-model".into(),
        Arc::new(
            serde_json::from_value(serde_json::json!({
                "mode": "all", "accounts": [], "capabilities": ["suggested_followup_admission"]
            }))
            .unwrap(),
        ),
        None,
    );
    let (stop, shutdown) = watch::channel(false);
    let task = worker.spawn(shutdown);

    for expected in [1, 2, 2] {
        tokio::time::advance(Duration::from_secs(1)).await;
        for _ in 0..8 {
            tokio::task::yield_now().await;
        }
        assert_eq!(claims.started.load(Ordering::SeqCst), expected);
    }
    stop.send(true).unwrap();
    tokio::time::timeout(Duration::from_secs(1), task)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(claims.started.load(Ordering::SeqCst), 2);
}
