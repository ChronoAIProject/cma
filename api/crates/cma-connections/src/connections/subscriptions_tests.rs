use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Mutex,
    },
};

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use tokio::sync::Notify;

use super::*;

#[path = "subscriptions_refresh_tests.rs"]
mod refresh_cases;

#[derive(Default)]
struct MemoryStore(Mutex<HashMap<SubjectId, SubscriptionRecord>>);

#[async_trait::async_trait]
impl SubscriptionStore for MemoryStore {
    async fn get(
        &self,
        owner: &SubjectId,
    ) -> Result<Option<SubscriptionRecord>, SubscriptionError> {
        Ok(self.0.lock().unwrap().get(owner).cloned())
    }
    async fn insert(&self, record: SubscriptionRecord) -> Result<bool, SubscriptionError> {
        let mut records = self.0.lock().unwrap();
        if records.contains_key(&record.owner) {
            return Ok(false);
        }
        records.insert(record.owner.clone(), record);
        Ok(true)
    }
    async fn replace(
        &self,
        expected: &SubscriptionRecord,
        next: SubscriptionRecord,
    ) -> Result<bool, SubscriptionError> {
        let mut records = self.0.lock().unwrap();
        let Some(current) = records.get(&expected.owner) else {
            return Ok(false);
        };
        if current.incarnation != expected.incarnation || current.revision != expected.revision {
            return Ok(false);
        }
        assert_eq!(expected.owner, next.owner);
        assert_eq!(expected.incarnation, next.incarnation);
        assert_eq!(expected.revision + 1, next.revision);
        records.insert(next.owner.clone(), next);
        Ok(true)
    }
}

fn cache(account: &str, lifetime: u64) -> SecretValue {
    let claims = serde_json::json!({
        "exp": (SystemTime::now() + Duration::from_secs(lifetime)).duration_since(SystemTime::UNIX_EPOCH).unwrap().as_secs(),
        "https://api.openai.com/auth": {"chatgpt_account_id": account, "chatgpt_plan_type":"plus"},
    });
    SecretValue::new(serde_json::json!({"tokens": {
        "access_token":format!("fixture.{}.fixture", URL_SAFE_NO_PAD.encode(claims.to_string())),
        "refresh_token":"renewable-secret", "id_token":"id-secret", "account_id":account,
    }}).to_string())
}

struct Native {
    calls: AtomicUsize,
    entered: Notify,
    release: Semaphore,
    renewed: SecretValue,
    completion: Mutex<Option<oneshot::Sender<Result<SecretValue, SubscriptionError>>>>,
}

#[async_trait::async_trait]
impl NativeSubscriptionAuth for Native {
    async fn start(&self) -> Result<NativeLogin, SubscriptionError> {
        let (sender, completion) = oneshot::channel();
        *self.completion.lock().unwrap() = Some(sender);
        let (cancel, _cancelled) = oneshot::channel();
        Ok(NativeLogin {
            device: DeviceLogin {
                login_id: uuid::Uuid::new_v4().to_string(),
                verification_url: "https://auth.openai.com/codex/device".into(),
                user_code: "ABCD-1234".into(),
            },
            completion,
            cancel: Some(cancel),
        })
    }
    async fn refresh(&self, _cache: &SecretValue) -> Result<SecretValue, SubscriptionError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.entered.notify_one();
        let permit = self.release.acquire().await.unwrap();
        permit.forget();
        Ok(self.renewed.clone())
    }
}

async fn fixture(
    renewed: SecretValue,
) -> (
    Arc<CodexSubscriptions>,
    Arc<MemoryStore>,
    Arc<Native>,
    SubjectId,
) {
    let store = Arc::new(MemoryStore::default());
    let owner = SubjectId::new("owner");
    let mut record = SubscriptionRecord::empty(owner.clone());
    record.cache = Some(cache("account", 1));
    store.insert(record).await.unwrap();
    let native = Arc::new(Native {
        calls: AtomicUsize::new(0),
        entered: Notify::new(),
        release: Semaphore::new(0),
        renewed,
        completion: Mutex::new(None),
    });
    let manager = Arc::new(CodexSubscriptions {
        store: store.clone(),
        native: native.clone(),
        worker: "worker".into(),
        login_capacity: Arc::new(Semaphore::new(4)),
    });
    (manager, store, native, owner)
}

#[tokio::test]
async fn concurrent_agents_refresh_one_native_credential_and_share_the_result() {
    let (manager, store, native, owner) = fixture(cache("account", 3600)).await;
    let first = {
        let manager = manager.clone();
        let owner = owner.clone();
        tokio::spawn(async move { manager.tokens(&owner, false, None).await })
    };
    native.entered.notified().await;
    let second = {
        let manager = manager.clone();
        let owner = owner.clone();
        tokio::spawn(async move { manager.tokens(&owner, false, None).await })
    };
    native.release.add_permits(1);
    let first = first.await.unwrap().unwrap();
    let second = second.await.unwrap().unwrap();
    assert_eq!(first.access_token, second.access_token);
    assert_eq!(native.calls.load(Ordering::SeqCst), 1);
    assert!(store
        .get(&owner)
        .await
        .unwrap()
        .unwrap()
        .refresh_lease
        .is_none());
}

#[tokio::test]
async fn intent_checks_utf8_bytes_and_both_control_ranges() {
    let (manager, store, native, owner) = fixture(cache("account", 3600)).await;
    for invalid in [
        String::new(),
        "a".repeat(257),
        format!("{}a", "é".repeat(128)),
        "a\u{1f}b".to_owned(),
        "a\u{7f}b".to_owned(),
        "a\u{85}b".to_owned(),
        "a\u{9f}b".to_owned(),
    ] {
        assert!(matches!(
            manager.start(&owner, &invalid).await,
            Err(SubscriptionError::Changed)
        ));
    }
    assert!(native.completion.lock().unwrap().is_none());
    assert!(store.get(&owner).await.unwrap().unwrap().pending.is_none());
    for accepted in [
        "x".to_owned(),
        "é".repeat(128),
        " \u{a0}\u{2003}".to_owned(),
    ] {
        assert_eq!(
            manager.start(&owner, &accepted).await.unwrap().intent,
            accepted
        );
    }
}

#[tokio::test]
async fn login_write_checks_the_exact_deadline_after_authority() {
    use BrokerHandoffState::{Cancelled, Expired, Pending, Satisfied};

    let deadline = SystemTime::UNIX_EPOCH - Duration::from_secs(1);
    let before = deadline - Duration::from_nanos(1);
    let heartbeat = deadline + Duration::from_nanos(1);
    for (stored, intent, write, now, expected, expected_samples) in [
        (
            Pending,
            "matching",
            Some(Cancelled),
            deadline,
            Err(SubscriptionError::Expired),
            1,
        ),
        (
            Pending,
            "matching",
            Some(Satisfied),
            deadline,
            Err(SubscriptionError::Expired),
            1,
        ),
        (
            Pending,
            "matching",
            None,
            deadline,
            Err(SubscriptionError::Expired),
            1,
        ),
        (Pending, "matching", Some(Expired), deadline, Ok(()), 2),
        (Pending, "matching", Some(Cancelled), before, Ok(()), 2),
        (
            Pending,
            "foreign",
            Some(Cancelled),
            deadline,
            Err(SubscriptionError::Changed),
            0,
        ),
        (
            Satisfied,
            "matching",
            Some(Cancelled),
            deadline,
            Err(SubscriptionError::Changed),
            0,
        ),
    ] {
        let (manager, store, _, owner) = fixture(cache("account", 3600)).await;
        manager.start(&owner, "matching").await.unwrap();
        {
            let mut records = store.0.lock().unwrap();
            let login = records.get_mut(&owner).unwrap().pending.as_mut().unwrap();
            login.state = stored;
            login.expires_at = deadline;
        }
        let original = store.get(&owner).await.unwrap().unwrap();
        let mut samples = [now, heartbeat].into_iter();
        let result = manager
            .update_login(&owner, intent, None, write, || samples.next().unwrap())
            .await;
        assert_eq!(result, expected);
        assert_eq!(samples.len(), 2 - expected_samples);
        let current = store.get(&owner).await.unwrap().unwrap();
        let login = current.pending.unwrap();
        if expected.is_ok() {
            assert_eq!(current.revision, original.revision + 1);
            assert_eq!(login.heartbeat_at, heartbeat);
            assert_eq!(Some(login.state), write);
        } else {
            assert_eq!(current.revision, original.revision);
            assert_eq!(login.heartbeat_at, original.pending.unwrap().heartbeat_at);
            assert_eq!(login.state, stored);
        }
    }
}

#[tokio::test]
async fn newer_login_wins_over_an_inflight_refresh() {
    let (manager, store, native, owner) = fixture(cache("account", 3600)).await;
    let refreshing = {
        let manager = manager.clone();
        let owner = owner.clone();
        tokio::spawn(async move { manager.tokens(&owner, false, None).await })
    };
    native.entered.notified().await;
    let current = store.get(&owner).await.unwrap().unwrap();
    let mut newer = current.clone();
    newer.revision += 1;
    newer.cache = Some(cache("new-account", 3600));
    newer.refresh_lease = None;
    assert!(store.replace(&current, newer.clone()).await.unwrap());
    native.release.add_permits(1);
    assert_eq!(
        refreshing.await.unwrap().unwrap_err(),
        SubscriptionError::Changed
    );
    assert_eq!(store.get(&owner).await.unwrap().unwrap().cache, newer.cache);
    assert_eq!(
        manager
            .tokens(&owner, false, Some("account"))
            .await
            .unwrap_err(),
        SubscriptionError::SignInRequired
    );
}

#[tokio::test]
async fn invalid_refresh_never_publishes_another_accounts_credentials() {
    let (manager, store, native, owner) = fixture(cache("foreign-account", 3600)).await;
    let original = store.get(&owner).await.unwrap().unwrap().cache;
    native.release.add_permits(1);
    assert_eq!(
        manager.tokens(&owner, false, None).await.unwrap_err(),
        SubscriptionError::InvalidAccount
    );
    let retained = store.get(&owner).await.unwrap().unwrap();
    assert_eq!(retained.cache, original);
    assert!(retained.refresh_lease.is_none());
}

#[tokio::test]
async fn login_is_owner_bound_resumable_and_cancellation_fences_completion() {
    let (manager, store, native, owner) = fixture(cache("account", 3600)).await;
    let pending = manager.start(&owner, "login-one").await.unwrap();
    assert_eq!(
        manager
            .start(&owner, "login-one")
            .await
            .unwrap()
            .device
            .login_id,
        pending.device.login_id
    );
    assert_eq!(
        manager
            .status(&SubjectId::new("foreign"), "login-one")
            .await
            .unwrap_err(),
        SubscriptionError::SignInRequired
    );
    let original = store.get(&owner).await.unwrap().unwrap().cache;
    manager.cancel(&owner, "login-one").await.unwrap();
    let completed_cache = cache("different-account", 3600);
    assert_eq!(
        manager
            .update_login(
                &owner,
                "login-one",
                Some(completed_cache.clone()),
                Some(BrokerHandoffState::Satisfied),
                SystemTime::now,
            )
            .await
            .unwrap_err(),
        SubscriptionError::Changed
    );
    let _ = native
        .completion
        .lock()
        .unwrap()
        .take()
        .unwrap()
        .send(Ok(completed_cache));
    assert_eq!(
        manager.status(&owner, "login-one").await.unwrap().state,
        BrokerHandoffState::Cancelled
    );
    assert_eq!(store.get(&owner).await.unwrap().unwrap().cache, original);
}

#[tokio::test]
async fn initial_subscription_read_preserves_record_insert_and_reread() {
    use std::collections::VecDeque;

    struct Store {
        reads: Mutex<VecDeque<Result<Option<SubscriptionRecord>, SubscriptionError>>>,
        insert: Mutex<Option<Result<bool, SubscriptionError>>>,
    }

    #[async_trait::async_trait]
    impl SubscriptionStore for Store {
        async fn get(
            &self,
            owner: &SubjectId,
        ) -> Result<Option<SubscriptionRecord>, SubscriptionError> {
            assert_eq!(owner.as_str(), "owner");
            self.reads.lock().unwrap().pop_front().expect("expected read")
        }

        async fn insert(&self, record: SubscriptionRecord) -> Result<bool, SubscriptionError> {
            assert_eq!(record.owner.as_str(), "owner");
            assert_eq!(record.revision, 1);
            assert!(record.cache.is_none() && record.pending.is_none() && record.refresh_lease.is_none());
            self.insert.lock().unwrap().take().expect("expected insert")
        }

        async fn replace(
            &self,
            _: &SubscriptionRecord,
            _: SubscriptionRecord,
        ) -> Result<bool, SubscriptionError> {
            panic!("initial lookup does not replace subscription records")
        }
    }

    let (_, _, native, _) = fixture(cache("account", 3600)).await;
    let owner = SubjectId::new("owner");
    let mut saved = SubscriptionRecord::empty(owner.clone());
    saved.revision = 7;
    let cases = [
        (vec![Ok(Some(saved.clone()))], None, Ok(7)),
        (vec![Ok(None)], Some(Ok(true)), Ok(1)),
        (vec![Ok(None), Ok(Some(saved))], Some(Ok(false)), Ok(7)),
        (vec![Err(SubscriptionError::Cancelled)], None, Err(SubscriptionError::Cancelled)),
        (vec![Ok(None)], Some(Err(SubscriptionError::Changed)), Err(SubscriptionError::Changed)),
    ];

    for (reads, insert, expected) in cases {
        let store = Arc::new(Store {
            reads: Mutex::new(reads.into()),
            insert: Mutex::new(insert),
        });
        let manager = CodexSubscriptions {
            store: store.clone(),
            native: native.clone(),
            worker: "worker".into(),
            login_capacity: Arc::new(Semaphore::new(1)),
        };
        let actual = manager.get_or_create(&owner).await.map(|record| record.revision);
        assert_eq!(actual, expected);
        assert!(store.reads.lock().unwrap().is_empty());
        assert!(store.insert.lock().unwrap().is_none());
    }
}

#[tokio::test]
async fn concurrent_login_replays_the_committed_device_without_starting_its_own_worker() {
    struct RacingStore(Arc<MemoryStore>);

    #[async_trait::async_trait]
    impl SubscriptionStore for RacingStore {
        async fn get(
            &self,
            owner: &SubjectId,
        ) -> Result<Option<SubscriptionRecord>, SubscriptionError> {
            self.0.get(owner).await
        }

        async fn insert(&self, record: SubscriptionRecord) -> Result<bool, SubscriptionError> {
            self.0.insert(record).await
        }

        async fn replace(
            &self,
            expected: &SubscriptionRecord,
            mut candidate: SubscriptionRecord,
        ) -> Result<bool, SubscriptionError> {
            assert!(expected.pending.is_none());
            let winner = candidate.pending.as_mut().unwrap();
            winner.device.login_id = "committed-device".into();
            winner.worker = "committed-worker".into();
            assert!(self.0.replace(expected, candidate).await?);
            Ok(false)
        }
    }

    let (_, store, native, owner) = fixture(cache("account", 3600)).await;
    let manager = Arc::new(CodexSubscriptions {
        store: Arc::new(RacingStore(store.clone())),
        native,
        worker: "contending-worker".into(),
        login_capacity: Arc::new(Semaphore::new(1)),
    });

    let replayed = manager.start(&owner, "exact-intent").await.unwrap();
    assert_eq!(replayed.intent, "exact-intent");
    assert_eq!(replayed.device.login_id, "committed-device");
    assert_eq!(replayed.worker, "committed-worker");
    assert_eq!(manager.login_capacity.available_permits(), 1);
    assert_eq!(store.get(&owner).await.unwrap().unwrap().revision, 2);
}

#[tokio::test]
async fn finished_login_publishes_renewable_authority_before_it_becomes_satisfied() {
    let (manager, store, native, owner) = fixture(cache("account", 3600)).await;
    manager.start(&owner, "login-two").await.unwrap();
    let fresh = cache("subscribed-account", 3600);
    native
        .completion
        .lock()
        .unwrap()
        .take()
        .unwrap()
        .send(Ok(fresh.clone()))
        .unwrap();
    tokio::time::timeout(Duration::from_secs(1), async {
        while manager.status(&owner, "login-two").await.unwrap().state
            == BrokerHandoffState::Pending
        {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    assert_eq!(
        manager.status(&owner, "login-two").await.unwrap().state,
        BrokerHandoffState::Satisfied
    );
    assert_eq!(store.get(&owner).await.unwrap().unwrap().cache, Some(fresh));
    assert_eq!(
        manager
            .tokens(&owner, false, None)
            .await
            .unwrap()
            .account_id,
        "subscribed-account"
    );
    assert_eq!(native.calls.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn unreadable_login_completion_preserves_the_previous_cache() {
    let (manager, store, native, owner) = fixture(cache("account", 3600)).await;
    let original = store.get(&owner).await.unwrap().unwrap().cache;
    manager.start(&owner, "unreadable-cache").await.unwrap();
    native
        .completion
        .lock()
        .unwrap()
        .take()
        .unwrap()
        .send(Ok(SecretValue::new("invalid fixture".into())))
        .unwrap();
    let terminal = tokio::time::timeout(Duration::from_secs(1), async {
        loop {
            let login = manager.status(&owner, "unreadable-cache").await.unwrap();
            if login.state != BrokerHandoffState::Pending {
                break login.state;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    assert_eq!(terminal, BrokerHandoffState::Failed);
    assert_eq!(store.get(&owner).await.unwrap().unwrap().cache, original);
}
