use super::*;
use cma_auth::auth::persistence::{
    test_observer::ObservedAuthStore, DurableSubjectTokens, SubjectAuthState,
};
use layer2_core::{
    account_deletion::{AccountDeletionError, AccountStanding},
    sandbox::RetirementAuthorityVersion,
};

#[derive(Clone, Copy)]
enum Case {
    Erasing,
    StandingUnavailable,
    WrongToken,
    GenerationChanged,
    IncarnationChanged,
    ProviderRefused,
    Current,
}

struct Standing {
    erasing: bool,
    unavailable: bool,
    calls: AtomicUsize,
}

#[async_trait::async_trait]
impl AccountStanding for Standing {
    async fn erasing(&self, subject: &SubjectId) -> Result<bool, AccountDeletionError> {
        assert_eq!(subject.as_str(), "owner");
        self.calls.fetch_add(1, Ordering::SeqCst);
        if self.unavailable {
            Err(AccountDeletionError::Unavailable)
        } else {
            Ok(self.erasing)
        }
    }
}

struct RecordingGrant {
    case: Case,
    standing: Arc<Standing>,
    observations: Arc<ObservedAuthStore>,
    store: Arc<MemoryAuthStore>,
    calls: AtomicUsize,
}

#[async_trait::async_trait]
impl GrantAuthority for RecordingGrant {
    fn issuer(&self) -> Option<&Url> {
        None
    }

    async fn retirement_authority_version(
        &self,
        _auth: &AuthState,
        token: &SecretValue,
        required: &BTreeSet<ServiceId>,
    ) -> Result<Option<RetirementAuthorityVersion>, StoreError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        assert_eq!(self.standing.calls.load(Ordering::SeqCst), 1);
        assert_eq!(
            self.observations
                .reads
                .lock()
                .unwrap()
                .iter()
                .map(|(name, _)| *name)
                .collect::<Vec<_>>(),
            ["subject"],
        );
        assert_eq!(token.expose(), "fixture-token");
        assert_eq!(
            required,
            &BTreeSet::from([ServiceId::new("fixture-service")])
        );

        let owner = SubjectId::new("owner");
        match self.case {
            Case::GenerationChanged | Case::IncarnationChanged => {
                let mut current = self.store.subject(&owner).await.unwrap().unwrap();
                if matches!(self.case, Case::GenerationChanged) {
                    current.token_generation += 1;
                    current.revision += 1;
                } else {
                    current.incarnation = "different-incarnation".into();
                }
                self.store.put_subject(current).await.unwrap();
            }
            Case::ProviderRefused => {
                return Err(StoreError::Malformed("fixture provider refusal".into()))
            }
            Case::Current => {}
            Case::Erasing | Case::StandingUnavailable | Case::WrongToken => {
                panic!("provider must not see refused custody")
            }
        }
        Ok(Some(RetirementAuthorityVersion {
            grant: [1; 16],
            scope: [2; 32],
            granted_at_ms: 3,
            token_generation: Some(99),
        }))
    }

    async fn account(
        &self,
        _auth: &AuthState,
        _subject: &SubjectId,
    ) -> Result<Option<VerifiedAccountGrant>, StoreError> {
        unreachable!("the retirement path reads a provider version")
    }

    async fn missing(
        &self,
        _auth: &AuthState,
        _intent: &RecoveryIntent,
    ) -> Result<Option<BTreeSet<ServiceId>>, StoreError> {
        unreachable!("the retirement path reads a provider version")
    }

    async fn consent_url(
        &self,
        _auth: &AuthState,
        _intent: &RecoveryIntent,
        _state: &str,
        _challenge: &str,
        _reviewed: Option<&str>,
    ) -> Result<Option<Url>, StoreError> {
        unreachable!("the retirement path reads a provider version")
    }

    async fn redeem(
        &self,
        _auth: &AuthState,
        _intent: &RecoveryIntent,
        _code: &str,
        _verifier: &SecretValue,
    ) -> Result<Option<ConsentIdentity>, StoreError> {
        unreachable!("the retirement path reads a provider version")
    }
}

#[tokio::test]
async fn retirement_owner_grant_checks_standing_and_custody_around_provider_read() {
    let owner = SubjectId::new("owner");
    let required = [ServiceId::new("fixture-service")].into();

    for (case, calls, reads) in [
        (Case::Erasing, 0, 0),
        (Case::StandingUnavailable, 0, 0),
        (Case::WrongToken, 0, 1),
        (Case::GenerationChanged, 1, 2),
        (Case::IncarnationChanged, 1, 2),
        (Case::ProviderRefused, 1, 1),
        (Case::Current, 1, 2),
    ] {
        let store = Arc::new(MemoryAuthStore::default());
        let initial = SubjectAuthState::new(
            owner.clone(),
            AuthState::trusted_authorization(),
            Default::default(),
            Some(DurableSubjectTokens {
                access_token: SecretValue::new("fixture-token".into()),
                refresh_token: None,
                expires_at: SystemTime::now() + Duration::from_secs(3600),
            }),
        );
        store.put_subject(initial.clone()).await.unwrap();

        let standing = Arc::new(Standing {
            erasing: matches!(case, Case::Erasing),
            unavailable: matches!(case, Case::StandingUnavailable),
            calls: AtomicUsize::new(0),
        });
        let observations = Arc::new(ObservedAuthStore::new(store.clone(), Duration::ZERO));
        let provider = Arc::new(RecordingGrant {
            case,
            standing: standing.clone(),
            observations: observations.clone(),
            store,
            calls: AtomicUsize::new(0),
        });
        let auth = auth(observations.clone())
            .with_account_standing(standing.clone())
            .with_fixture_grant_authority(provider.clone());
        let token = SecretValue::new(
            if matches!(case, Case::WrongToken) {
                "wrong-fixture"
            } else {
                "fixture-token"
            }
            .into(),
        );
        let published = auth
            .retirement_authority_version(&owner, &token, &required)
            .await;

        assert_eq!(standing.calls.load(Ordering::SeqCst), 1);
        assert_eq!(provider.calls.load(Ordering::SeqCst), calls);
        assert_eq!(observations.reads.lock().unwrap().len(), reads);
        match case {
            Case::StandingUnavailable => assert!(
                matches!(published, Err(StoreError::Unavailable(message)) if message == "owner account standing is unavailable")
            ),
            Case::ProviderRefused => assert!(
                matches!(published, Err(StoreError::Malformed(message)) if message == "fixture provider refusal")
            ),
            Case::Current => assert_eq!(
                published.unwrap(),
                Some(RetirementAuthorityVersion {
                    grant: [1; 16],
                    scope: [2; 32],
                    granted_at_ms: 3,
                    token_generation: Some(initial.token_generation),
                })
            ),
            _ => assert_eq!(published.unwrap(), None),
        }
    }
}
