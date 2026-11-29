//! Select the joined reader without changing the default request chain.
use super::{
    cookie_authorization::{
        self, BrowserVerification, CustodyError, PROVIDER_VERIFICATION_TIMEOUT,
    },
    persistence::BrowserLogin,
    *,
};
use tokio::time::{timeout_at, Instant};

impl AuthState {
    pub fn with_browser_session_join(mut self: Arc<Self>, enabled: bool) -> Arc<Self> {
        Arc::get_mut(&mut self)
            .expect("auth configured before sharing")
            .browser_session_join_enabled = enabled;
        self
    }

    pub(super) async fn read_browser_session(
        &self,
        id: &SecretDigest,
    ) -> Result<Option<(BrowserLogin, Option<SubjectAuthState>)>, StoreError> {
        if self.browser_session_join_enabled {
            return self.store.browser_session(id).await;
        }
        let Some(login) = self.store.browser_login(id).await? else {
            return Ok(None);
        };
        // Expiry and the subject point read remain ordered at the original call site.
        Ok(Some((login, None)))
    }

    pub(super) async fn resolve_browser_session(
        &self,
        id: SecretDigest,
        login: BrowserLogin,
        state: Option<SubjectAuthState>,
        browser_proof: Option<&mut Option<relay::BrowserRelayProof>>,
    ) -> Result<Option<RequestAuth>, StoreError> {
        if login.expires_at <= SystemTime::now() {
            let _ = self.store.delete_browser_login(&id).await;
            return Ok(None);
        }
        let Some(mut state) = self.browser_subject(&login, state).await? else {
            return Ok(Some(RequestAuth {
                binding: None,
                credential_source: layer2_core::resource_access::CredentialSource::Retained,
                subject: login.subject,
                authorization: Authorization::none(),
                profile: Profile::default(),
                delegated_credential: None,
            }));
        };
        if state.subject != login.subject {
            return Err(StoreError::Malformed(
                "browser authority crossed its identity boundary".into(),
            ));
        }
        let had_tokens = state.tokens.is_some();
        let incarnation = state.incarnation.clone();
        refresh::refresh_if_needed(self, &mut state).await?;
        if state.incarnation != incarnation || (had_tokens && state.tokens.is_none()) {
            return Ok(None);
        }
        let deadline = Instant::now() + PROVIDER_VERIFICATION_TIMEOUT;
        let result = match self
            .verify_browser_attempt(&id, &login, &state, deadline)
            .await
        {
            Ok(result) => result,
            Err(CustodyError::Store(error)) => return Err(error),
            Err(CustodyError::Changed) => {
                // This is a restart of authentication. The handler has not been dispatched.
                metrics::counter!("cma_browser_cookie_rotation_total", "outcome" => "retry")
                    .increment(1);
                let retried =
                    timeout_at(deadline, self.retry_browser_rotation(&id, &state, deadline)).await;
                match retried {
                    Ok(Ok(Some(result))) => {
                        metrics::counter!("cma_browser_cookie_rotation_total", "outcome" => "recovered").increment(1);
                        Some(result)
                    }
                    Ok(Err(CustodyError::Store(error))) => return Err(error),
                    Ok(Ok(None) | Err(CustodyError::Changed)) | Err(_) => {
                        metrics::counter!("cma_browser_cookie_rotation_total", "outcome" => "sign_in_required").increment(1);
                        None
                    }
                }
            }
        };
        let Some((request, receipt)) = result else {
            return Ok(None);
        };
        if let Some(receipt) = receipt {
            identity_lifetime::retain(&receipt.evidence);
            if let Some(slot) = browser_proof.filter(|_| request.delegated_credential.is_some()) {
                *slot = Some(relay::BrowserRelayProof::capture(id, receipt));
            }
        }
        Ok(Some(request))
    }

    async fn browser_subject(
        &self,
        login: &BrowserLogin,
        joined: Option<SubjectAuthState>,
    ) -> Result<Option<SubjectAuthState>, StoreError> {
        if self.browser_session_join_enabled {
            Ok(joined)
        } else {
            self.store.subject(&login.subject).await
        }
    }

    async fn retry_browser_rotation(
        &self,
        id: &SecretDigest,
        previous: &SubjectAuthState,
        deadline: Instant,
    ) -> Result<Option<(RequestAuth, Option<BrowserVerification>)>, CustodyError> {
        let Some((login, joined)) = self.read_browser_session(id).await? else {
            return Ok(None);
        };
        if login.subject != previous.subject || login.expires_at <= SystemTime::now() {
            return Ok(None);
        }
        let Some(state) = self.browser_subject(&login, joined).await? else {
            return Ok(None);
        };
        if state.subject != previous.subject
            || state.incarnation != previous.incarnation
            || state.token_generation <= previous.token_generation
            || state.usable_tokens(SystemTime::now()).is_none()
        {
            return Ok(None);
        }
        // A token may expire between the generation check and verification.
        Ok(self
            .verify_browser_attempt(id, &login, &state, deadline)
            .await?
            .filter(|(_, receipt)| receipt.is_some()))
    }

    async fn verify_browser_attempt(
        &self,
        id: &SecretDigest,
        login: &BrowserLogin,
        state: &SubjectAuthState,
        deadline: Instant,
    ) -> Result<Option<(RequestAuth, Option<BrowserVerification>)>, CustodyError> {
        let budget = deadline.saturating_duration_since(Instant::now());
        if budget.is_zero() {
            return Err(CustodyError::Changed);
        }
        let mut receipt = None;
        let resolved = cookie_authorization::request_for_browser_cookie_with_receipt(
            self,
            &login.subject,
            state,
            budget,
            &mut receipt,
        )
        .await?;
        // Logout may commit on another replica while provider verification runs.
        if !self.store.browser_login(id).await?.is_some_and(|current| {
            current.subject == login.subject && current.expires_at > SystemTime::now()
        }) {
            return Ok(None);
        }
        if let Some(receipt) = &receipt {
            cookie_authorization::check_evidence_lifetime(self, &receipt.evidence)?;
        }
        Ok(resolved.map(|request| (request, receipt)))
    }
}

#[cfg(test)]
#[path = "browser_session_tests.rs"]
mod tests;
