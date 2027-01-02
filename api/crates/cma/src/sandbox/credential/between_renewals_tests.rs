//! A reader that saw the end of a sign-in and has not exchanged the retained handle yet.
use super::*;
use crate::auth::{persistence::MemoryAuthStore, AuthMode, AuthState};
use cma_auth::{person_access::StoredAccess, AccessHandle, DurableSubjectTokens, SubjectAuthState};
use std::sync::atomic::{AtomicUsize, Ordering};

pub(crate) struct BetweenRenewals {
    pub store: Arc<MemoryAuthStore>,
    pub observed: AtomicUsize,
    auth: Arc<AuthState>,
    owner: SubjectId,
}

impl BetweenRenewals {
    pub(crate) async fn new(owner: &SubjectId) -> Arc<Self> {
        let store = Arc::new(MemoryAuthStore::default());
        let mut row = SubjectAuthState::new(
            owner.clone(),
            layer2_core::Authorization::none(),
            Default::default(),
            Some(DurableSubjectTokens {
                access_token: SecretValue::new("spent".into()),
                expires_at: SystemTime::UNIX_EPOCH,
                refresh_token: None,
            }),
        );
        row.access_handle = Some(AccessHandle {
            binding_id: SecretValue::new("binding".into()),
            signing_key: SecretValue::new("fixture".into()),
        });
        row.revision = 4;
        row.token_generation = 3;
        store.put_subject(row).await.unwrap();
        Arc::new(Self {
            auth: AuthState::with_store(
                crate::auth::http_projection::PROJECTION,
                AuthMode::Trusted {
                    subject: owner.as_str().to_owned(),
                },
                None,
                store.clone(),
            ),
            store,
            owner: owner.clone(),
            observed: AtomicUsize::new(0),
        })
    }
}

#[async_trait::async_trait]
impl OwnerTokenSource for BetweenRenewals {
    async fn token_for(&self, owner: &SubjectId) -> Result<Option<SecretValue>, String> {
        assert_eq!(owner, &self.owner);
        Ok(None)
    }

    async fn retirement_access(&self, owner: &SubjectId) -> Option<StoredAccess> {
        assert_eq!(owner, &self.owner);
        self.observed.fetch_add(1, Ordering::SeqCst);
        self.auth.retirement_access(owner).await
    }
}
