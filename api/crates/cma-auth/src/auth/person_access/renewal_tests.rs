use super::*;
use crate::auth::{
    cookie_authorization::verify_submission, persistence::test_observer::ReadGate, refresh,
};

// The refusal identifies a credential. The persisted generation may have
// advanced even when the provider returned the same credential twice.
#[tokio::test]
async fn a_new_generation_with_the_same_refused_credential_can_be_renewed_once() {
    let f = Fixture::new(vec![]).await;
    let owner = request().subject;
    let mut row = f
        .auth
        .publish_access(&request(), None, f.fetch().await)
        .await
        .unwrap();
    let refused = row.tokens.as_ref().unwrap().access_token.clone();
    f.calls.lock().unwrap().renewed = Some(refused.expose().to_owned());
    refresh::refresh(&f.auth, &mut row, true).await.unwrap();
    assert_eq!(row.token_generation, 2);
    assert_eq!(row.tokens.as_ref().unwrap().access_token, refused);
    f.calls.lock().unwrap().renewed = None;
    let answer = f
        .auth
        .renew_refused_credential(&owner, &refused)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(answer.expose(), renewed_token());
    assert_eq!(f.calls.lock().unwrap().exchanges, 2);
    assert_eq!(
        f.store
            .subject(&owner)
            .await
            .unwrap()
            .unwrap()
            .token_generation,
        3
    );
}

#[tokio::test]
async fn a_submission_cannot_adopt_a_successor_after_the_assertion_expires() {
    let f = Fixture::configured(vec![], true).await;
    let initial = f
        .auth
        .publish_access(&request(), None, f.fetch().await)
        .await
        .unwrap();
    let mut current = initial.clone();
    refresh::refresh(&f.auth, &mut current, true).await.unwrap();
    let first = Arc::new(ReadGate::default());
    let second = Arc::new(ReadGate::default());
    f.calls.lock().unwrap().held_verification = Some(first.clone());
    let auth = f.auth.clone();
    let expires = SystemTime::now() + Duration::from_secs(1);
    let job = tokio::spawn(async move {
        let mut row = initial;
        let result = verify_submission(&auth, &request().subject, &mut row, expires).await;
        (row.token_generation, result)
    });
    tokio::time::timeout(Duration::from_secs(5), first.reached.notified())
        .await
        .unwrap();
    f.calls.lock().unwrap().held_verification = Some(second.clone());
    first.release.notify_one();
    tokio::time::timeout(Duration::from_secs(5), second.reached.notified())
        .await
        .unwrap();
    assert_eq!(f.calls.lock().unwrap().verification_reads, 2);
    if let Ok(left) = expires.duration_since(SystemTime::now()) {
        tokio::time::sleep(left + Duration::from_millis(1)).await;
    }
    second.release.notify_one();
    let (generation, result) = job.await.unwrap();
    assert!(matches!(
        result,
        Err(layer2_core::StoreError::Unavailable(_))
    ));
    assert_eq!(generation, 1);
    assert_eq!(f.calls.lock().unwrap().exchanges, 1);
}

#[tokio::test]
async fn a_terminal_reply_invalidates_before_the_reread_and_a_failure_releases_before_adoption() {
    for outcome in ["ended", "refused", "renewed"] {
        let f = Fixture::new(vec![]).await;
        let row = f
            .auth
            .publish_access(&request(), None, f.fetch().await)
            .await
            .unwrap();
        let subject = row.subject.clone();
        let store = &f.auth.identity_store;
        let key = store.key(row.tokens.as_ref().unwrap().access_token.expose());
        let epoch = store.token_epoch(&key).unwrap();
        let reply = Arc::new(ReadGate::default());
        {
            let mut calls = f.calls.lock().unwrap();
            calls.held_exchange = Some(reply.clone());
            calls.end_handle = outcome == "ended";
            calls.refuse_handle = outcome == "refused";
        }
        let auth = f.auth.clone();
        let job = tokio::spawn(async move {
            let mut row = row;
            refresh::refresh(&auth, &mut row, true).await?;
            Ok::<_, layer2_core::StoreError>(row)
        });
        tokio::time::timeout(Duration::from_secs(5), reply.reached.notified())
            .await
            .unwrap();
        let mut held = f.store.subject(&subject).await.unwrap().unwrap();
        assert!(held.refresh_lease.is_some());
        assert!(store.token_current(&key, &epoch));
        let read = Arc::new(ReadGate::default());
        *f.observed.held_read.lock().unwrap() = Some(("subject", read.clone()));
        reply.release.notify_one();
        tokio::time::timeout(Duration::from_secs(5), read.reached.notified())
            .await
            .unwrap();
        assert_eq!(store.token_current(&key, &epoch), outcome != "ended");
        assert_eq!(
            f.store.subject(&subject).await.unwrap().unwrap().revision,
            held.revision
        );
        if outcome == "refused" {
            let after = Arc::new(ReadGate::default());
            *f.observed.held_read.lock().unwrap() = Some(("subject", after.clone()));
            read.release.notify_one();
            tokio::time::timeout(Duration::from_secs(5), after.reached.notified())
                .await
                .unwrap();
            let released = f.store.subject(&subject).await.unwrap().unwrap();
            assert!(released.refresh_lease.is_none());
            assert_eq!(released.token_generation, held.token_generation);
            f.sign_in().await;
            after.release.notify_one();
            let winner = job.await.unwrap().unwrap();
            assert_ne!(winner.incarnation, held.incarnation);
            assert_eq!(winner.renewal(), Renewal::SignIn);
        } else {
            held.revision += 1;
            held.profile.display_name = Some("Updated".into());
            f.store.put_subject(held.clone()).await.unwrap();
            read.release.notify_one();
            let saved = job.await.unwrap().unwrap();
            assert_eq!(saved.profile.display_name.as_deref(), Some("Updated"));
            assert_eq!(saved.revision, held.revision + 1);
            assert_eq!(saved.token_generation, held.token_generation + 1);
            assert!(saved.refresh_lease.is_none());
            assert_eq!(saved.tokens.is_none(), outcome == "ended");
        }
        assert_eq!(f.calls.lock().unwrap().exchanges, 1);
    }
}
