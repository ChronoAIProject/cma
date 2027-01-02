use super::*;

#[tokio::test]
async fn exhausted_revision_returns_only_a_reliably_displaced_binding() {
    for (unreadable, retained) in [(false, false), (true, false), (false, true)] {
        let f = Fixture::new(vec![]).await;
        let owner = request().subject;
        let mut previous = SubjectAuthState::new(
            owner.clone(),
            Authorization::none(),
            Default::default(),
            None,
        );
        previous.revision = i64::MAX as u64;
        previous.validate().unwrap();
        f.store.put_subject(previous.clone()).await.unwrap();
        let fetched = f.fetch().await;
        if retained {
            let mut winner = SubjectAuthState::new(
                owner.clone(),
                Authorization::none(),
                Default::default(),
                Some(fetched.tokens.clone()),
            );
            winner.access_handle = Some(fetched.handle.clone());
            f.store.put_subject(winner).await.unwrap();
        }
        f.observed
            .fail_subject_read
            .store(unreadable, Ordering::SeqCst);
        let result = f
            .auth
            .publish_access(&request(), Some(&previous), fetched)
            .await;
        f.check_returns(usize::from(!unreadable && !retained));
        assert_eq!(result.is_ok(), retained);
        if !retained {
            assert_eq!(
                f.store.subject(&owner).await.unwrap().unwrap().revision,
                previous.revision
            );
            assert!(f.observed.access_wakes.lock().unwrap().is_empty());
        }
    }
}

struct PublicationWakes(Arc<ObservedAuthStore>);

#[async_trait::async_trait]
impl crate::auth::service_authorization::RetirementWake for PublicationWakes {
    async fn wake_retirement(&self, _: &SubjectId) -> Result<(), layer2_core::StoreError> {
        panic!("publication uses the retirement notification")
    }

    fn notify_retirement_wake(&self) {
        self.0.reads.lock().unwrap().push(("retirement", ""));
    }
}

#[async_trait::async_trait]
impl crate::auth::SandboxRenewalWake for PublicationWakes {
    async fn wake_sandbox_renewals(&self, _: &SubjectId) -> Result<(), layer2_core::StoreError> {
        self.0.reads.lock().unwrap().push(("renewals", ""));
        Ok(())
    }
}

#[tokio::test]
async fn publication_orders_the_write_hints_and_winner_read() {
    for (lost, refused, expected) in [
        (
            false,
            false,
            &["written", "retirement", "creations", "renewals", "subject"][..],
        ),
        (
            true,
            false,
            &["written", "subject", "creations", "renewals"][..],
        ),
        (false, true, &["subject"][..]),
    ] {
        let mut f = Fixture::new(vec![]).await;
        let wakes = Arc::new(PublicationWakes(f.observed.clone()));
        let auth = Arc::get_mut(&mut f.auth).unwrap();
        auth.retirement_wake = Some(wakes.clone());
        auth.sandbox_renewal_wake = Some(wakes);
        let fetched = f.fetch().await;
        f.observed.reads.lock().unwrap().clear();
        f.observed.lose_subject_ack.store(lost, Ordering::SeqCst);
        f.observed
            .refuse_subject_insert
            .store(refused, Ordering::SeqCst);
        let result = f.auth.publish_access(&request(), None, fetched).await;
        assert_eq!(result.is_ok(), !refused);
        assert_eq!(
            f.observed
                .reads
                .lock()
                .unwrap()
                .iter()
                .map(|(name, _)| *name)
                .collect::<Vec<_>>(),
            expected
        );
        f.check_returns(usize::from(refused));
    }
}

#[tokio::test]
async fn a_return_waits_for_the_owner_read_even_after_a_definite_refusal() {
    use crate::auth::persistence::test_observer::ReadGate;
    for erasure in [false, true] {
        let f = Fixture::new(vec![]).await;
        let owner = request().subject;
        let fetched = f.fetch().await;
        if erasure {
            let mut row = SubjectAuthState::new(
                owner.clone(),
                Authorization::none(),
                Default::default(),
                Some(fetched.tokens.clone()),
            );
            row.access_handle = Some(fetched.handle.clone());
            f.store.put_subject(row).await.unwrap();
        }
        let gate = Arc::new(ReadGate::default());
        *f.observed.held_read.lock().unwrap() = Some(("subject", gate.clone()));
        let operation = async {
            if erasure {
                f.auth
                    .return_access_for_erasure(&erasing(&owner))
                    .await
                    .unwrap();
            } else {
                f.observed
                    .refuse_subject_insert
                    .store(true, Ordering::SeqCst);
                assert!(f
                    .auth
                    .publish_access(&request(), None, fetched)
                    .await
                    .is_err());
            }
        };
        let observe = async {
            gate.reached.notified().await;
            f.check_returns(0);
            gate.release.notify_one();
        };
        tokio::time::timeout(Duration::from_secs(10), async {
            tokio::join!(operation, observe)
        })
        .await
        .unwrap();
        f.check_returns(1);
    }
}

#[tokio::test]
async fn fixture_refusal_precedes_deferral_and_store_failure_precedes_ack_loss() {
    let f = Fixture::new(vec![]).await;
    let owner = request().subject;
    let mark = f.observed.access_mark(&owner).await.unwrap().unwrap();
    let row = SubjectAuthState::new(owner, Authorization::none(), Default::default(), None);
    let write = |row| {
        f.observed
            .publish_fetched_access(&mark, crate::SignInSubject::Absent, row)
    };
    f.observed
        .refuse_subject_insert
        .store(true, Ordering::SeqCst);
    f.observed
        .defer_subject_insert
        .store(true, Ordering::SeqCst);
    f.observed.lose_subject_ack.store(true, Ordering::SeqCst);
    assert!(!write(row.clone()).await.unwrap());
    assert!(f.observed.pending_subject.lock().unwrap().is_none());
    assert!(write(row.clone()).await.is_err());
    assert!(f.observed.pending_subject.lock().unwrap().is_some());
    let mut bad = row.clone();
    bad.revision = 0;
    assert!(matches!(
        write(bad).await,
        Err(layer2_core::StoreError::Malformed(_))
    ));
    assert!(f.observed.lose_subject_ack.load(Ordering::SeqCst));
    assert!(write(row).await.is_err());
    assert!(f.store.subject(&request().subject).await.unwrap().is_some());
    assert!(!f.observed.lose_subject_ack.load(Ordering::SeqCst));
}

#[tokio::test]
async fn a_working_crossed_owner_cannot_win_or_authorize_a_return() {
    let f = Fixture::new(vec![]).await;
    f.sign_in().await;
    let owner = request().subject;
    let mut crossed = ObservedAuthStore::new(f.store.clone(), Duration::ZERO);
    crossed.wrong_subject = true;
    let auth = AuthState::with_store(
        crate::http_projection_fixture::PROJECTION,
        AuthMode::Trusted {
            subject: owner.to_string(),
        },
        None,
        Arc::new(crossed),
    );
    assert!(auth.current_access(&owner).await.is_err());
    let pair = f.fetch().await;
    assert!(auth
        .return_if_displaced(&owner, &pair.handle, None)
        .await
        .is_err());
    assert!(matches!(auth.store.erasure_binding(&erasing(&owner)).await,
        Err(layer2_core::StoreError::Unavailable(detail)) if detail == "cannot confirm binding owner"));
    let mut missing = erasing(&owner);
    missing.subject = None;
    assert!(matches!(auth.store.erasure_binding(&missing).await,
        Err(layer2_core::StoreError::Unavailable(detail)) if detail == "missing erasure owner"));
    f.check_returns(0);
}

#[tokio::test]
async fn invalid_path_segments_never_start_a_return() {
    let f = Fixture::new(vec![]).await;
    let mut pair = f.fetch().await;
    let unconfigured = AuthState::with_store(
        crate::http_projection_fixture::PROJECTION,
        AuthMode::Trusted {
            subject: "owner".into(),
        },
        None,
        f.store.clone(),
    );
    for id in ["", ".", "..", "a b", "a\n", "é"] {
        pair.handle.binding_id = SecretValue::new(id.to_owned());
        assert!(
            matches!(fetch::give_back(&unconfigured, &pair.handle).await,
            Err(layer2_core::StoreError::Unavailable(detail)) if detail == "cannot prepare binding return")
        );
        assert!(matches!(fetch::give_back(&f.auth, &pair.handle).await,
            Err(layer2_core::StoreError::Malformed(detail)) if detail == "invalid binding id"));
    }
    f.check_returns(0);
}

#[tokio::test]
async fn erasure_selects_an_owner_before_reading_the_pair() {
    let f = Fixture::new(vec![]).await;
    let owner = request().subject;
    let mut receipt = erasing(&owner);
    let subject = receipt.subject.take();
    f.observed.reads.lock().unwrap().clear();
    assert!(f.observed.erasure_binding(&receipt).await.is_err());
    assert!(f.observed.reads.lock().unwrap().is_empty());
    receipt.subject = subject;
    f.observed.fail_subject_read.store(true, Ordering::SeqCst);
    assert!(f.observed.erasure_binding(&receipt).await.is_err());
    f.observed.fail_subject_read.store(false, Ordering::SeqCst);
    assert!(f
        .observed
        .erasure_binding(&receipt)
        .await
        .unwrap()
        .is_none());
    assert_eq!(
        f.observed
            .reads
            .lock()
            .unwrap()
            .iter()
            .map(|entry| entry.0)
            .collect::<Vec<_>>(),
        ["subject", "subject"]
    );
    f.check_returns(0);
}
