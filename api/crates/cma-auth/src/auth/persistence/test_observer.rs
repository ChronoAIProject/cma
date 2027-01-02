//! Test-only store boundary for deterministic wait and identity-race injection.
use super::*;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Default)]
pub struct ReadGate {
    pub reached: tokio::sync::Notify,
    pub release: tokio::sync::Notify,
}

pub struct ObservedAuthStore {
    pub inner: Arc<dyn AuthStore>,
    pub wait: Duration,
    pub wrong_subject: bool,
    pub reads: Mutex<Vec<(&'static str, &'static str)>>,
    pub held_read: Mutex<Option<(&'static str, Arc<ReadGate>)>>,
    pub held_browser_session_result: Mutex<Option<Arc<ReadGate>>>,
    pub api_bearer_insertions: AtomicUsize,
    pub fail_api_bearer_read: AtomicBool,
    pub lose_subject_ack: AtomicBool,
    pub fail_subject_read: AtomicBool,
    #[cfg(test)]
    pub(crate) fail_waiting_read: AtomicBool,
    pub refuse_subject_insert: AtomicBool,
    pub defer_subject_insert: AtomicBool,
    pub access_wakes: Mutex<Vec<SubjectId>>,
    pub pending_subject: Mutex<Option<SubjectAuthState>>,
}
impl ObservedAuthStore {
    pub fn new(inner: Arc<dyn AuthStore>, wait: Duration) -> Self {
        Self {
            inner,
            wait,
            wrong_subject: false,
            reads: Mutex::new(Vec::new()),
            held_read: Mutex::new(None),
            held_browser_session_result: Mutex::default(),
            api_bearer_insertions: AtomicUsize::new(0),
            fail_api_bearer_read: AtomicBool::new(false),
            lose_subject_ack: AtomicBool::new(false),
            fail_subject_read: AtomicBool::new(false),
            #[cfg(test)]
            fail_waiting_read: AtomicBool::new(false),
            refuse_subject_insert: AtomicBool::new(false),
            defer_subject_insert: AtomicBool::new(false),
            access_wakes: Mutex::default(),
            pending_subject: Mutex::new(None),
        }
    }
    async fn observe(&self, operation: &'static str) {
        self.reads.lock().unwrap().push((
            operation,
            layer2_core::diagnostic_context::DiagnosticContext::current().phase,
        ));
        let gate = {
            let mut held = self.held_read.lock().unwrap();
            if held.as_ref().is_some_and(|(name, _)| *name == operation) {
                held.take().map(|(_, gate)| gate)
            } else {
                None
            }
        };
        if let Some(gate) = gate {
            gate.reached.notify_one();
            gate.release.notified().await;
        }
        if !self.wait.is_zero() {
            tokio::time::sleep(self.wait).await;
        }
    }
}
#[async_trait::async_trait]
impl AuthStore for ObservedAuthStore {
    // formal: no decision — Forward the verified grant unchanged to the backing test store.
    async fn insert_proxy_grant(
        &self,
        grant: crate::auth::nyxid_proxy::ProxyGrant,
    ) -> Result<bool, StoreError> {
        self.inner.insert_proxy_grant(grant).await
    }
    // formal: no decision — Return the backing test store's receipt for this exact digest.
    async fn proxy_grant(
        &self,
        id: &[u8; 32],
    ) -> Result<Option<crate::auth::nyxid_proxy::ProxyGrant>, StoreError> {
        self.inner.proxy_grant(id).await
    }
    fn wake_waiting_creations(&self, owner: &SubjectId) {
        self.access_wakes.lock().unwrap().push(owner.clone());
        self.reads
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .push(("creations", ""));
    }
    async fn waiting_for_access(&self, owner: &SubjectId, id: &str) -> Result<bool, StoreError> {
        self.observe("waiting").await;
        #[cfg(test)]
        if self.fail_waiting_read.load(Ordering::SeqCst) {
            return Err(StoreError::Unavailable("unreadable waiting fixture".into()));
        }
        Ok(owner.as_str() == "owner" && id == "waiting")
    }
    async fn browser_session(
        &self,
        id: &SecretDigest,
    ) -> Result<Option<(BrowserLogin, Option<SubjectAuthState>)>, StoreError> {
        self.observe("join").await;
        let mut result = self.inner.browser_session(id).await?;
        let gate = self.held_browser_session_result.lock().unwrap().take();
        if let Some(gate) = gate {
            gate.reached.notify_one();
            gate.release.notified().await;
        }
        if self.wrong_subject {
            if let Some((_, Some(state))) = &mut result {
                state.subject = SubjectId::new("crossed-fixture");
            }
        }
        Ok(result)
    }
    async fn browser_login(&self, id: &SecretDigest) -> Result<Option<BrowserLogin>, StoreError> {
        self.observe("login").await;
        self.inner.browser_login(id).await
    }
    async fn subject(&self, subject: &SubjectId) -> Result<Option<SubjectAuthState>, StoreError> {
        self.observe("subject").await;
        if self.fail_subject_read.load(Ordering::SeqCst) {
            return Err(StoreError::Unavailable("unreadable subject fixture".into()));
        }
        let mut result = self.inner.subject(subject).await?;
        if self.wrong_subject {
            if let Some(state) = &mut result {
                state.subject = SubjectId::new("crossed-fixture");
            }
        }
        Ok(result)
    }
    async fn insert_api_bearer(&self, custody: ApiBearerCustody) -> Result<bool, StoreError> {
        self.api_bearer_insertions.fetch_add(1, Ordering::Relaxed);
        self.inner.insert_api_bearer(custody).await
    }
    async fn api_bearer(&self, id: &SecretDigest) -> Result<Option<ApiBearerCustody>, StoreError> {
        self.observe("api_bearer").await;
        if self.fail_api_bearer_read.load(Ordering::Relaxed) {
            return Err(StoreError::Unavailable(
                "fixture custody read failed".into(),
            ));
        }
        self.inner.api_bearer(id).await
    }
    async fn put_login_attempt(&self, attempt: LoginAttempt) -> Result<(), StoreError> {
        self.inner.put_login_attempt(attempt).await
    }
    async fn take_login_attempt(
        &self,
        id: &SecretDigest,
        binding: &SecretDigest,
    ) -> Result<Option<LoginAttempt>, StoreError> {
        self.inner.take_login_attempt(id, binding).await
    }
    async fn put_browser_login(&self, login: BrowserLogin) -> Result<(), StoreError> {
        self.inner.put_browser_login(login).await
    }
    async fn delete_browser_login(&self, id: &SecretDigest) -> Result<(), StoreError> {
        self.inner.delete_browser_login(id).await
    }
    // formal: no decision — Forward the fixture's shared mark.
    async fn access_mark(&self, owner: &SubjectId) -> Result<Option<String>, StoreError> {
        self.observe("access_mark").await;
        self.inner.access_mark(owner).await
    }

    // formal: blocked — Consume the first applicable fixture fault and await the backing write before losing its acknowledgement. | async, test store | Decided by access_publication::publication. | auth::person_access::tests::publication_tests::fixture_refusal_precedes_deferral_and_store_failure_precedes_ack_loss
    async fn publish_fetched_access(
        &self,
        mark: &str,
        previous: crate::SignInSubject<'_>,
        state: SubjectAuthState,
    ) -> Result<bool, StoreError> {
        use crate::access_publication::{publication, Action, Observation};
        let refused = self.refuse_subject_insert.swap(false, Ordering::SeqCst);
        // Leave the one-shot delay armed when this attempt was refused.
        let deferred = self
            .defer_subject_insert
            .fetch_and(refused, Ordering::SeqCst);
        // Simulate the same dispositions as a real write. A normal send
        // must still pass through the backing store before acknowledgement.
        match publication(Observation::Write {
            refused,
            uncertain: deferred,
        }) {
            Action::Reconcile => return Ok(false),
            Action::Pending => {
                *self
                    .pending_subject
                    .lock()
                    .unwrap_or_else(|error| error.into_inner()) = Some(state);
                return Err(StoreError::Unavailable("pending subject write".into()));
            }
            Action::WakeAndRead => {}
            _ => return Err(StoreError::Unavailable("pending subject write".into())),
        }
        let stored = self
            .inner
            .publish_fetched_access(mark, previous, state)
            .await?;
        self.reads
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .push(("written", ""));
        let lost = self.lose_subject_ack.swap(false, Ordering::SeqCst);
        match publication(Observation::Write {
            refused: !lost && !stored,
            uncertain: lost,
        }) {
            Action::WakeAndRead | Action::Reconcile => Ok(stored),
            _ => Err(StoreError::Unavailable("lost write acknowledgement".into())),
        }
    }
    async fn insert_subject(&self, state: SubjectAuthState) -> Result<bool, StoreError> {
        self.inner.insert_subject(state).await
    }
    async fn replace_unfenced_subject(&self, state: SubjectAuthState) -> Result<bool, StoreError> {
        self.inner.replace_unfenced_subject(state).await
    }
    async fn replace_subject(
        &self,
        incarnation: &str,
        revision: u64,
        state: SubjectAuthState,
    ) -> Result<bool, StoreError> {
        #[cfg(test)]
        self.observe("replace_subject").await;
        self.inner
            .replace_subject(incarnation, revision, state)
            .await
    }
}
