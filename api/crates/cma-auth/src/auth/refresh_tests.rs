use bson::{doc, Document};
use layer2_core::{Authorization, SubjectId};

use super::*;
use crate::auth::cookie_authorization::{require_matching_custody, CustodyError};

fn read_bson_authority(mut state: SubjectAuthState) -> SubjectAuthState {
    let tokens = state.tokens.as_mut().unwrap();
    let document = doc! { "token_expires_at": DateTime::from_system_time(tokens.expires_at) };
    let bytes = document.to_vec().unwrap();
    let stored = Document::from_reader(bytes.as_slice()).unwrap();
    tokens.expires_at = stored
        .get_datetime("token_expires_at")
        .unwrap()
        .to_system_time();
    state
}

#[test]
fn refreshed_expiry_matches_exact_browser_custody_after_bson_round_trip() {
    let millisecond = DateTime::from_system_time(SystemTime::now()).to_system_time();
    let now = millisecond + Duration::from_nanos(456_789);
    let lifetime = Duration::from_secs(3600);
    let returned = SubjectAuthState::new(
        SubjectId::new("fixture-owner"),
        Authorization::none(),
        Default::default(),
        Some(DurableSubjectTokens {
            access_token: SecretValue::new("fixture-access".into()),
            refresh_token: None,
            expires_at: refreshed_expiry(now, Some(lifetime.as_secs())).unwrap(),
        }),
    );
    let stored = read_bson_authority(returned.clone());
    let exact = |candidate: &SubjectAuthState| {
        require_matching_custody(
            &returned,
            returned.tokens.as_ref().unwrap(),
            candidate,
            true,
        )
    };
    assert!(exact(&stored).is_ok());
    assert_eq!(
        stored.tokens.as_ref().unwrap().expires_at,
        millisecond + lifetime
    );

    let mut changed_expiry = stored.clone();
    changed_expiry.tokens.as_mut().unwrap().expires_at += Duration::from_millis(1);
    assert!(matches!(
        exact(&read_bson_authority(changed_expiry)),
        Err(CustodyError::Changed)
    ));

    let mut replaced_token = stored.clone();
    replaced_token.tokens.as_mut().unwrap().access_token = SecretValue::new("fixture-other".into());
    assert!(matches!(exact(&replaced_token), Err(CustodyError::Changed)));

    let mut next_generation = stored.clone();
    next_generation.revision += 1;
    next_generation.token_generation += 1;
    assert!(matches!(
        exact(&next_generation),
        Err(CustodyError::Changed)
    ));

    let mut expired = stored;
    expired.tokens.as_mut().unwrap().expires_at = SystemTime::UNIX_EPOCH;
    let expired_readback = read_bson_authority(expired.clone());
    assert!(matches!(
        require_matching_custody(
            &expired,
            expired.tokens.as_ref().unwrap(),
            &expired_readback,
            true
        ),
        Err(CustodyError::Changed)
    ));
}

use crate::auth::cookie_authorization::current_custody;
use crate::auth::persistence::{
    test_observer::{ObservedAuthStore, ReadGate},
    AuthStore, MemoryAuthStore, SubjectRefreshLease,
};
use crate::auth::AuthMode;
use lease::{acquire, Acquisition};
use std::sync::Arc;

struct LeaseFixture {
    auth: Arc<AuthState>,
    observer: Arc<ObservedAuthStore>,
    store: Arc<MemoryAuthStore>,
    row: SubjectAuthState,
}

impl LeaseFixture {
    fn new() -> Self {
        let store = Arc::new(MemoryAuthStore::default());
        let observer = Arc::new(ObservedAuthStore::new(store.clone(), Duration::ZERO));
        let auth = AuthState::with_store(
            crate::http_projection_fixture::PROJECTION,
            AuthMode::Trusted {
                subject: "owner".into(),
            },
            None,
            observer.clone(),
        );
        let row = SubjectAuthState::new(
            SubjectId::new("owner"),
            Authorization::none(),
            Default::default(),
            Some(DurableSubjectTokens {
                access_token: SecretValue::new("initial".into()),
                refresh_token: None,
                expires_at: SystemTime::now() + Duration::from_secs(3600),
            }),
        );
        Self {
            auth,
            observer,
            store,
            row,
        }
    }

    fn events(&self) -> Vec<&'static str> {
        self.observer
            .reads
            .lock()
            .unwrap()
            .iter()
            .map(|(name, _)| *name)
            .collect()
    }

    fn hold_write(&self) -> Arc<ReadGate> {
        let gate = Arc::new(ReadGate::default());
        *self.observer.held_read.lock().unwrap() = Some(("replace_subject", gate.clone()));
        gate
    }
}

#[tokio::test(start_paused = true)]
async fn a_contended_lease_waits_and_a_lost_write_reads_the_winner() {
    let f = LeaseFixture::new();
    let mut locked = f.row.clone();
    locked.refresh_lease = Some(SubjectRefreshLease {
        holder: "elsewhere".into(),
        expires_at: SystemTime::now() + Duration::from_secs(3600),
    });
    f.store.put_subject(locked).await.unwrap();
    let gate = f.hold_write();
    let start = tokio::time::Instant::now();
    let pending = acquire(&f.auth, &f.row, true);
    tokio::pin!(pending);
    assert!(futures_util::poll!(&mut pending).is_pending());
    assert_eq!(f.events(), ["subject"]);
    f.store.put_subject(f.row.clone()).await.unwrap();
    tokio::select! {
        _ = gate.reached.notified() => {},
        _ = &mut pending => panic!("claim returned before replacement"),
        _ = tokio::time::sleep(Duration::from_secs(1)) => panic!("no claim"),
    }
    assert_eq!(start.elapsed(), Duration::from_millis(50));
    assert_eq!(f.events(), ["subject", "subject", "replace_subject"]);
    let mut winner = f.row.clone();
    winner.revision += 1;
    winner.token_generation += 1;
    winner.tokens.as_mut().unwrap().access_token = SecretValue::new("newer".into());
    f.store.put_subject(winner.clone()).await.unwrap();
    gate.release.notify_one();
    let Acquisition::Current(current) = pending.await.unwrap() else {
        panic!("lost replacement became a claim")
    };
    assert_eq!(start.elapsed(), Duration::from_millis(100));
    assert_eq!(current.tokens, winner.tokens);
    assert_eq!(
        f.events(),
        ["subject", "subject", "replace_subject", "subject"]
    );
}

#[tokio::test]
async fn release_rereads_after_a_conflict_and_keeps_a_foreign_holder() {
    let f = LeaseFixture::new();
    f.store.put_subject(f.row.clone()).await.unwrap();
    let Acquisition::Owned(claim, mut next) = acquire(&f.auth, &f.row, true).await.unwrap() else {
        panic!("missing initial claim")
    };
    f.observer.reads.lock().unwrap().clear();
    let gate = f.hold_write();
    let release = claim.abandon(&f.auth);
    tokio::pin!(release);
    assert!(futures_util::poll!(&mut release).is_pending());
    assert_eq!(f.events(), ["subject", "replace_subject"]);
    next.revision += 1;
    next.refresh_lease.as_mut().unwrap().holder = "new-holder".into();
    f.store.put_subject(next.clone()).await.unwrap();
    gate.release.notify_one();
    release.await.unwrap();
    assert_eq!(f.events(), ["subject", "replace_subject", "subject"]);
    assert!(claim.finish(&f.auth, None).await.unwrap().is_none());
    let saved = f.store.subject(&next.subject).await.unwrap().unwrap();
    assert_eq!(saved.refresh_lease, next.refresh_lease);
    assert_eq!(saved.revision, next.revision);
}

#[tokio::test]
async fn ordinary_adoption_precedes_edits_but_a_forced_claim_refuses_them() {
    let f = LeaseFixture::new();
    let mut edited = f.row.clone();
    edited.tokens.as_mut().unwrap().access_token = SecretValue::new("edited".into());
    f.store.put_subject(edited.clone()).await.unwrap();
    assert!(
        matches!(acquire(&f.auth, &f.row, false).await, Ok(Acquisition::Current(row)) if row.tokens == edited.tokens)
    );
    assert!(
        matches!(acquire(&f.auth, &f.row, true).await, Err(StoreError::Malformed(reason)) if reason == "subject tokens changed without a generation")
    );
    edited.tokens = f.row.tokens.clone();
    edited.access_handle = Some(crate::AccessHandle {
        binding_id: SecretValue::new("binding".into()),
        signing_key: SecretValue::new("fixture".into()),
    });
    f.store.put_subject(edited).await.unwrap();
    assert!(matches!(
        acquire(&f.auth, &f.row, true).await,
        Err(StoreError::Malformed(_))
    ));
    assert_eq!(f.events(), ["subject", "subject", "subject"]);
}

#[tokio::test]
async fn custody_reads_only_after_selection_and_preserves_store_failure() {
    let f = LeaseFixture::new();
    let mut row = f.row.clone();
    row.tokens = None;
    assert!(matches!(
        current_custody(&f.auth, &row).await,
        Err(CustodyError::Changed)
    ));
    assert!(f.events().is_empty());
    assert!(matches!(
        current_custody(&f.auth, &f.row).await,
        Err(CustodyError::Changed)
    ));
    f.store.put_subject(row).await.unwrap();
    assert!(matches!(
        current_custody(&f.auth, &f.row).await,
        Err(CustodyError::Changed)
    ));
    let mut renewed = f.row.clone();
    renewed.tokens.as_mut().unwrap().expires_at += Duration::from_secs(1);
    f.store.put_subject(renewed.clone()).await.unwrap();
    assert!(current_custody(&f.auth, &f.row).await.is_ok());
    assert!(matches!(
        require_matching_custody(&f.row, f.row.tokens.as_ref().unwrap(), &renewed, true),
        Err(CustodyError::Changed)
    ));
    f.store.set_unavailable(true);
    assert!(matches!(
        current_custody(&f.auth, &f.row).await,
        Err(CustodyError::Store(_))
    ));
    assert_eq!(f.events(), ["subject"; 4]);
}
