//! Select the joined reader without changing the default request chain.
use super::{
    bearer_authorization::BearerUse,
    browser_session_retry as retry,
    cookie_authorization::{
        self, BrowserVerification, CustodyError, PROVIDER_VERIFICATION_TIMEOUT,
    },
    persistence::BrowserLogin,
    *,
};
use crate::standing_rules::{
    browser_refresh_plan, browser_retained_caller, browser_session_release, browser_verification_plan,
    BrowserRefreshPlan, BrowserRetryCause, BrowserSessionRelease, BrowserVerificationError,
    BrowserVerificationPlan,
};
use tokio::time::{timeout_at, Instant};

impl AuthState {
    pub fn with_browser_session_join(mut self: Arc<Self>, enabled: bool) -> Arc<Self> {
        Arc::get_mut(&mut self)
            .expect("auth configured before sharing")
            .browser_session_join_enabled = enabled;
        self
    }

    // formal: core — Run the selected reader at its original login address and project the point result. | standing_rules::browser_login_read
    pub(super) async fn read_browser_session(
        &self,
        id: &SecretDigest,
    ) -> Result<Option<(BrowserLogin, Option<SubjectAuthState>)>, StoreError> {
        use crate::standing_rules::{browser_login_read, browser_point_login, BrowserLoginRead};
        match browser_login_read(self.browser_session_join_enabled, id) {
            BrowserLoginRead::Joined(id) => self.store.browser_session(id).await,
            BrowserLoginRead::Point(id) => {
                // Expiry and the subject read stay ordered at the original call site.
                self.store.browser_login(id).await.map(browser_point_login)
            }
        }
    }

    // formal: core — Apply the browser login, refresh, retry and release plans around store, clock and provider calls. | standing_rules::browser_refresh_plan
    pub(super) async fn resolve_browser_session(
        &self,
        id: SecretDigest,
        login: BrowserLogin,
        state: Option<SubjectAuthState>,
        browser_proof: Option<&mut Option<relay::BrowserRelayProof>>,
        read_only: bool,
        usage: BearerUse,
    ) -> Result<Option<RequestAuth>, StoreError> {
        use crate::standing_rules::{browser_login_start, BrowserLoginStart};
        let remaining = login
            .expires_at
            .duration_since(SystemTime::now())
            .ok()
            .map(|left| left.as_nanos());
        match browser_login_start(remaining, read_only) {
            BrowserLoginStart::ReadSubject => {}
            BrowserLoginStart::Refuse => return Ok(None),
            BrowserLoginStart::DeleteExpiredLogin => {
                let _ = self.store.delete_browser_login(&id).await;
                return Ok(None);
            }
        }
        let Some(mut state) = self.browser_subject(&login, state).await? else {
            let current = self.read_current_browser_login(&id, &login.subject).await?;
            return Ok(browser_retained_caller(current.map(|login| login.subject)).map(
                |caller| RequestAuth {
                    binding: None,
                    credential_source: layer2_core::resource_access::CredentialSource::Retained,
                    subject: caller.subject,
                    authorization: caller.authorization,
                    profile: Profile::default(),
                    delegated_credential: None,
                    asserted_person: false,
                    approval_origin: layer2_core::sandbox::agent_io::ApprovalOrigin::Person,
                },
            ));
        };
        let refresh = match browser_refresh_plan(
            login.subject.as_str(),
            state.subject.as_str(),
            read_only,
        ) {
            BrowserRefreshPlan::RejectSubject => {
                return Err(StoreError::Malformed(
                    "browser authority crossed its identity boundary".into(),
                ));
            }
            BrowserRefreshPlan::VerifyCurrent => false,
            BrowserRefreshPlan::RefreshThenVerify => true,
        };
        let had_tokens = state.tokens.is_some();
        let incarnation = state.incarnation.clone();
        if refresh {
            refresh::refresh_if_needed(self, &mut state).await?;
        }
        if !crate::rules::browser_refresh_custody_matches(
            &incarnation,
            &state.incarnation,
            had_tokens,
            state.tokens.is_some(),
        ) {
            return Ok(None);
        }
        let deadline = Instant::now() + PROVIDER_VERIFICATION_TIMEOUT;
        let observed = self
            .verify_browser_attempt(&id, &login, &state, deadline, usage)
            .await
            .map_err(|error| match error {
                CustodyError::Store(error) => BrowserVerificationError::Store(error),
                CustodyError::Changed => BrowserVerificationError::Retry(BrowserRetryCause::Rotation),
                CustodyError::PublicationChanged => {
                    BrowserVerificationError::Retry(BrowserRetryCause::Publication)
                }
                CustodyError::ConsumptionChanged => {
                    BrowserVerificationError::Retry(BrowserRetryCause::Consumption)
                }
            });
        let result = match browser_verification_plan(observed) {
            BrowserVerificationPlan::Verified(result) => result,
            BrowserVerificationPlan::StoreError(error) => return Err(error),
            BrowserVerificationPlan::Retry { cause, counter } => {
                // This is a restart of authentication. The handler has not been dispatched.
                let retried = timeout_at(
                    deadline,
                    self.retry_browser_authority(&id, &state, deadline, cause, counter),
                )
                .await;
                use crate::standing_rules::{browser_retry_completion, BrowserRetryCompletion};
                let (observed, remaining) = match retried {
                    Ok(Ok(Some(result))) => (
                        Ok(Some(result)),
                        deadline
                            .checked_duration_since(Instant::now())
                            .map(|left| left.as_nanos()),
                    ),
                    Ok(Err(CustodyError::Store(error))) => (Err(error), None),
                    _ => (Ok(None), None),
                };
                match browser_retry_completion(observed, remaining) {
                    BrowserRetryCompletion::Recovered(result) => {
                        metrics::counter!(counter, "outcome" => "recovered").increment(1);
                        Some(result)
                    }
                    BrowserRetryCompletion::StoreError(error) => return Err(error),
                    BrowserRetryCompletion::RequireSignIn => {
                        metrics::counter!(counter, "outcome" => "sign_in_required").increment(1);
                        None
                    }
                }
            }
        };
        match browser_session_release(result) {
            BrowserSessionRelease::Refuse => Ok(None),
            BrowserSessionRelease::Request(request) => Ok(Some(request)),
            BrowserSessionRelease::WithReceipt { request, receipt } => {
                identity_lifetime::retain(&receipt.evidence);
                if let Some(slot) = crate::standing_rules::browser_relay_slot(
                    browser_proof,
                    request.delegated_credential.as_deref(),
                ) {
                    *slot = Some(relay::BrowserRelayProof::capture(id, receipt));
                }
                Ok(Some(request))
            }
        }
    }

    // formal: core — Apply the selected read to the subject originally named by the login. | standing_rules::browser_subject_read
    async fn browser_subject(
        &self,
        login: &BrowserLogin,
        joined: Option<SubjectAuthState>,
    ) -> Result<Option<SubjectAuthState>, StoreError> {
        use crate::standing_rules::{browser_subject_read, BrowserSubjectRead};
        match browser_subject_read(self.browser_session_join_enabled, &login.subject, joined) {
            BrowserSubjectRead::UseJoined(subject) => Ok(subject),
            BrowserSubjectRead::Lookup(subject) => self.store.subject(subject).await,
        }
    }

    async fn retry_browser_authority(
        &self,
        id: &SecretDigest,
        previous: &SubjectAuthState,
        deadline: Instant,
        cause: BrowserRetryCause,
        counter: &'static str,
    ) -> Result<Option<(RequestAuth, Option<BrowserVerification>)>, CustodyError> {
        let Some((login, Some(state))) = self.store.browser_session(id).await? else {
            return Ok(None);
        };
        if !live_login_matches(&login, id, &previous.subject) {
            return Ok(None);
        }
        let custody = previous
            .usable_tokens(SystemTime::now())
            .map(|tokens| {
                cookie_authorization::require_matching_custody(previous, tokens, &state, true)
            });
        use crate::standing_rules::{browser_retry_path, BrowserRetryPath};
        let eligible = match browser_retry_path(cause, custody) {
            BrowserRetryPath::RefuseUnchangedConsumption => {
                return Err(CustodyError::Store(
                    CustodyError::ConsumptionChanged.into_store(),
                ));
            }
            BrowserRetryPath::Publication { unchanged } => retry::may_reverify_publication(
                previous.token_generation,
                state.token_generation,
                unchanged,
                crate::account_access_rules::matches_lookup_subject(&previous.subject, &state.subject)
                    && state.usable_tokens(SystemTime::now()).is_some(),
            ),
            BrowserRetryPath::Successor => usable_successor(previous, &state),
        };
        if !eligible {
            return Ok(None);
        }
        metrics::counter!(counter, "outcome" => "retry").increment(1);
        // A token may expire between the generation check and verification.
        self.verify_browser_attempt(id, &login, &state, deadline, BearerUse::Request)
            .await
            .map(crate::standing_rules::browser_retry_receipt)
    }

    async fn verify_browser_attempt(
        &self,
        id: &SecretDigest,
        login: &BrowserLogin,
        state: &SubjectAuthState,
        deadline: Instant,
        usage: BearerUse,
    ) -> Result<Option<(RequestAuth, Option<BrowserVerification>)>, CustodyError> {
        let budget = deadline.saturating_duration_since(Instant::now());
        if !crate::rules::browser_expiry_is_live(Some(budget.as_nanos())) {
            return Err(CustodyError::Changed);
        }
        let mut receipt = None;
        let resolved = cookie_authorization::request_for_browser_cookie_with_receipt(
            self,
            &login.subject,
            state,
            budget,
            usage,
            &mut receipt,
        )
        .await?;
        // Check the live login and selected token in the same final store read.
        // A local provider receipt cannot see durable rotation on another replica.
        if crate::standing_rules::browser_final_read(resolved.as_ref(), receipt.as_ref()) {
            let Some((current_login, current_subject)) = self.store.browser_session(id).await?
            else {
                return Ok(None);
            };
            if !live_login_matches(&current_login, id, &login.subject) {
                return Ok(None);
            }
            let Some(current_subject) = current_subject else {
                return Ok(None);
            };
            let custody = cookie_authorization::require_matching_custody(
                state,
                state.tokens.as_ref().ok_or(CustodyError::Changed)?,
                &current_subject,
                true,
            );
            if custody.is_err() {
                return if usable_successor(state, &current_subject) {
                    Err(CustodyError::Changed)
                } else {
                    Ok(None)
                };
            }
        } else if self
            .read_current_browser_login(id, &login.subject)
            .await?
            .is_none()
        {
            return Ok(None);
        }
        if let Some(receipt) = &receipt {
            cookie_authorization::check_evidence_lifetime(self, &receipt.evidence)?;
        }
        Ok(resolved.map(|request| (request, receipt)))
    }

    // formal: core — Re-read the original login address and retain only the same unexpired login. | rules::browser_login_identity_matches
    async fn read_current_browser_login(
        &self,
        id: &SecretDigest,
        subject: &SubjectId,
    ) -> Result<Option<BrowserLogin>, StoreError> {
        let current = self.store.browser_login(id).await?;
        Ok(current.filter(|current| live_login_matches(current, id, subject)))
    }
}

// formal: core — Match the original digest and subject before using the checked clock expiry. | rules::browser_login_identity_matches
pub(super) fn live_login_matches(
    login: &BrowserLogin,
    id: &SecretDigest,
    subject: &SubjectId,
) -> bool {
    crate::rules::browser_login_identity_matches(
        login.id.as_bytes(),
        id.as_bytes(),
        login.subject.as_str(),
        subject.as_str(),
    ) && expiry_is_live(login.expires_at, SystemTime::now())
}

// formal: core — Convert the observed time difference to nanoseconds before applying expiry. | rules::browser_expiry_is_live
fn expiry_is_live(expires_at: SystemTime, now: SystemTime) -> bool {
    crate::rules::browser_expiry_is_live(
        expires_at
            .duration_since(now)
            .ok()
            .map(|remaining| remaining.as_nanos()),
    )
}

// formal: core — Check the original custody fence before reading the clock and testing the observed credential. | standing_rules::browser_successor_allowed
fn usable_successor(previous: &SubjectAuthState, current: &SubjectAuthState) -> bool {
    crate::standing_rules::browser_successor_allowed(
        previous.subject.as_str(),
        current.subject.as_str(),
        &previous.incarnation,
        &current.incarnation,
        previous.token_generation,
        current.token_generation,
    ) && current.usable_tokens(SystemTime::now()).is_some()
}

#[cfg(test)]
#[path = "browser_session_tests.rs"]
mod tests;
