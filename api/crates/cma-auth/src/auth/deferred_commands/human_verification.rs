use std::time::SystemTime;

use layer2_core::sandbox::agent_io::CommandAuthorizationError;
use layer2_core::Capability;
use tokio::time::{timeout_at, Instant};

use crate::command_credential_rules::{
    human_command_attempt, human_provider_custody_read, human_request_custody_matches,
    human_request_with_receipt, retained_human_subject, HumanCommandAttempt, HumanCommandDecision,
    RetainedSubjectRead,
};

use super::{cookie_authorization, AuthState, RequestAuth, SubjectAuthState};

enum HumanVerifyError {
    Rotated(Box<SubjectAuthState>),
    Revoked,
    Unavailable,
}

impl AuthState {
    /// Verify retained human custody against live provider evidence with one
    /// bounded retry when a concurrent refresh rotates tokens within the same
    /// sign-in incarnation. Confirmed revocation, sign-out, incarnation
    /// replacement, or non-successor changes fail closed as `Revoked`.
    // formal: core — Apply the original deadline and first-rotation retry decision before publishing the retained authority. | command_credential_rules::human_command_attempt
    pub(super) async fn verify_human_state(
        &self,
        state: &mut SubjectAuthState,
    ) -> Result<RequestAuth, CommandAuthorizationError> {
        if state.tokens.as_ref().is_none_or(|tokens| {
            !super::super::bearer::permits_personal_authority(tokens.access_token.expose())
        }) {
            return Err(CommandAuthorizationError::Revoked);
        }
        let deadline = Instant::now() + cookie_authorization::PROVIDER_VERIFICATION_TIMEOUT;
        let mut candidate: Option<SubjectAuthState> = None;
        for attempt in 0..2 {
            let current = candidate.as_ref().unwrap_or(state);
            let observed = match timeout_at(
                deadline,
                Box::pin(self.verify_human_attempt(current, deadline)),
            )
            .await
            {
                Ok(Ok(output)) => HumanCommandAttempt::Verified {
                    output,
                    remaining_nanos: deadline
                        .checked_duration_since(Instant::now())
                        .map(|span| span.as_nanos()),
                },
                Ok(Err(HumanVerifyError::Rotated(successor))) => {
                    HumanCommandAttempt::Rotated(successor)
                }
                Ok(Err(HumanVerifyError::Revoked)) => HumanCommandAttempt::Revoked,
                Ok(Err(HumanVerifyError::Unavailable)) | Err(_) => HumanCommandAttempt::Unavailable,
            };
            match human_command_attempt(attempt, observed) {
                HumanCommandDecision::Return(request) => {
                    if let Some(rotated) = candidate {
                        *state = rotated;
                    }
                    return Ok(request);
                }
                HumanCommandDecision::Retry(successor) => {
                    candidate = Some(*successor);
                }
                HumanCommandDecision::Revoked => {
                    return Err(CommandAuthorizationError::Revoked);
                }
                HumanCommandDecision::Unavailable => {
                    return Err(CommandAuthorizationError::Unavailable);
                }
            }
        }
        Err(CommandAuthorizationError::Unavailable)
    }

    // The provider budget uses rules::browser_expiry_is_live. The retained read and final
    // request identity use retained_human_subject and human_request_custody_matches.
    // formal: core — Read custody only after the selected provider result and require the verified request with its receipt. | command_credential_rules::human_provider_custody_read | command_credential_rules::human_request_with_receipt
    async fn verify_human_attempt(
        &self,
        state: &SubjectAuthState,
        deadline: Instant,
    ) -> Result<RequestAuth, HumanVerifyError> {
        let Some(tokens) = state.tokens.as_ref() else {
            return Err(HumanVerifyError::Revoked);
        };
        if !super::super::bearer::permits_personal_authority(tokens.access_token.expose()) {
            return Err(HumanVerifyError::Revoked);
        }
        if state.usable_tokens(SystemTime::now()).is_none() {
            return Err(self.classify_human_custody_change(state).await);
        }
        let budget = deadline.saturating_duration_since(Instant::now());
        if !crate::rules::browser_expiry_is_live(Some(budget.as_nanos())) {
            return Err(HumanVerifyError::Unavailable);
        }
        let mut receipt = None;
        let verification = cookie_authorization::request_for_browser_cookie_with_receipt(
            self,
            &state.subject,
            state,
            budget,
            super::super::bearer_authorization::BearerUse::Request,
            &mut receipt,
        )
        .await;
        let Some(verification) = human_provider_custody_read(verification) else {
            return Err(HumanVerifyError::Unavailable);
        };

        // Local refresh can invalidate the old evidence before it publishes.
        // Only a durable successor can recover a publication failure.
        let current = match retained_human_subject(self.store.subject(&state.subject).await) {
            RetainedSubjectRead::Present(current) => current,
            RetainedSubjectRead::Revoked => return Err(HumanVerifyError::Revoked),
            RetainedSubjectRead::Unavailable => return Err(HumanVerifyError::Unavailable),
        };
        if cookie_authorization::require_matching_custody(state, tokens, &current, true).is_err() {
            return Err(classify_successor(state, current));
        }
        let resolved = verification.map_err(|_| HumanVerifyError::Unavailable)?;
        if let Some(receipt) = &receipt {
            cookie_authorization::check_evidence_lifetime(self, &receipt.evidence)
                .map_err(|_| HumanVerifyError::Unavailable)?;
        }
        let Some((request, receipt)) = human_request_with_receipt(resolved, receipt) else {
            return Err(HumanVerifyError::Revoked);
        };
        if !human_request_custody_matches(
            request.subject.as_str(),
            state.subject.as_str(),
            request.delegated_credential.as_deref(),
            tokens.access_token.expose(),
        ) || !request.authorization.allows(Capability::UseOwnSandboxes)
        {
            return Err(HumanVerifyError::Revoked);
        }
        super::super::identity_lifetime::retain(&receipt.evidence);
        Ok(request)
    }

    // formal: core — Apply the retained subject read before invoking the successor classifier. | command_credential_rules::retained_human_subject
    async fn classify_human_custody_change(&self, previous: &SubjectAuthState) -> HumanVerifyError {
        match retained_human_subject(self.store.subject(&previous.subject).await) {
            RetainedSubjectRead::Present(current) => classify_successor(previous, current),
            RetainedSubjectRead::Revoked => HumanVerifyError::Revoked,
            RetainedSubjectRead::Unavailable => HumanVerifyError::Unavailable,
        }
    }
}

// formal: core — Validate the stored record before selecting the original usable successor or its refusal. | command_credential_rules::retained_human_subject
fn classify_successor(previous: &SubjectAuthState, current: SubjectAuthState) -> HumanVerifyError {
    let validated = current
        .validate()
        .map(|()| usable_personal_successor(previous, &current).then_some(current));
    match retained_human_subject(validated) {
        RetainedSubjectRead::Present(current) => HumanVerifyError::Rotated(Box::new(current)),
        RetainedSubjectRead::Revoked => HumanVerifyError::Revoked,
        RetainedSubjectRead::Unavailable => HumanVerifyError::Unavailable,
    }
}

// formal: core — Check the exact durable browser successor before observing its live personal token. | standing_rules::browser_successor_allowed
fn usable_personal_successor(previous: &SubjectAuthState, current: &SubjectAuthState) -> bool {
    crate::standing_rules::browser_successor_allowed(
        previous.subject.as_str(),
        current.subject.as_str(),
        &previous.incarnation,
        &current.incarnation,
        previous.token_generation,
        current.token_generation,
    ) && current
            .usable_tokens(SystemTime::now())
            .is_some_and(|tokens| {
                super::super::bearer::permits_personal_authority(tokens.access_token.expose())
            })
}
