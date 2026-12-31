//! Short-lived ingress attestation, authenticated by the Manager relay.
use super::*;
use crate::auth::RequestAuth;
use crate::rules::{
    browser_expiry_is_live, relay_peer_claim_horizon, relay_peer_digest_matches,
    relay_peer_remaining, relay_peer_target_matches, relay_peer_version_allowed,
};
use crate::standing_rules::relay_peer_authority_matches;
use layer2_core::{Authorization, SubjectId};
use serde::{Deserialize, Serialize};
use std::time::Duration;
use tokio::time::Instant;

/// The relay must authenticate the sender, audience and exact request before
/// supplying these claims to the browser authentication middleware.
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PeerBrowserClaim {
    version: u8,
    subject: SubjectId,
    authorization: Authorization,
    login: [u8; 32],
    key: cookie_authorization::VerificationKey,
    target: [u8; 32],
    expires_at: SystemTime,
}

/// A peer claim that this Manager has checked against current durable custody.
#[derive(Clone)]
pub struct PeerBrowserReceipt {
    claim: Arc<PeerBrowserClaim>,
    deadline: Instant,
    credential: SecretDigest,
}

impl BrowserRelayProof {
    // Recheck the original login and identity before projecting the live permission and claim.
    // formal: core — Require the exact read target and use the minimum live deadline for the issued claim. | rules::relay_peer_claim_horizon
    pub async fn peer_claim(
        &self,
        auth: &AuthState,
        method: &Method,
        uri: &Uri,
    ) -> Result<PeerBrowserClaim, StatusCode> {
        if !relay_peer_target_matches(
            self.target
                .as_ref()
                .map(|(bound, digest)| (bound.as_str(), digest.as_bytes())),
            method.as_str(),
            Self::target_digest(uri).as_bytes(),
        ) {
            return Err(StatusCode::UNAUTHORIZED);
        }
        let subject = &self.verification.subject;
        let login_expiry = login_expiry(auth, &self.login, subject).await?;
        let now = SystemTime::now();
        let expiry = identity_lifetime::relay_expiry(&self.verification, now)
            .filter(|_| identity_lifetime::current(auth, &self.verification))
            .ok_or(StatusCode::UNAUTHORIZED)?;
        let remaining = |deadline: SystemTime| {
            deadline
                .duration_since(now)
                .ok()
                .map(|duration| duration.as_nanos())
        };
        let expires_at = now
            + Duration::from_nanos(
                relay_peer_claim_horizon(
                    remaining(expiry),
                    remaining(login_expiry),
                    remaining(self.key.expires_at),
                )
                .ok_or(StatusCode::UNAUTHORIZED)?,
            );
        let super::super::permissions::PermissionEvidence::Active(permissions) =
            &self.verification.permissions
        else {
            return Err(StatusCode::UNAUTHORIZED);
        };
        Ok(PeerBrowserClaim {
            version: 1,
            subject: subject.clone(),
            authorization: crate::permissions::capabilities_from_permissions(
                permissions.iter().cloned(),
            ),
            login: *self.login.as_bytes(),
            key: self.key.clone(),
            target: *BrowserRelayProof::target_digest(uri).as_bytes(),
            expires_at,
        })
    }
}

impl PeerBrowserClaim {
    // The request method, version, provider mode, cookie and original subject are rechecked in order.
    // formal: core — Resolve the authenticated claim only within its live bounded deadline. | rules::relay_peer_remaining
    pub(in crate::auth) async fn resolve(
        self,
        auth: &AuthState,
        headers: &HeaderMap,
        method: &Method,
        uri: &Uri,
    ) -> Result<(RequestAuth, PeerBrowserReceipt), StatusCode> {
        if !relay_peer_version_allowed(self.version, matches!(auth.mode, AuthMode::Provider { .. }))
            || !self.matches(method, uri)
        {
            return Err(StatusCode::UNAUTHORIZED);
        }
        let cookie = session_routes::request_cookie(headers, super::super::AUTH_COOKIE)
            .map(|value| SecretDigest::identify(super::super::AUTH_COOKIE_DOMAIN, value));
        if !relay_peer_digest_matches(&self.login, cookie.as_ref().map(SecretDigest::as_bytes)) {
            return Err(StatusCode::UNAUTHORIZED);
        }
        let remaining = relay_peer_remaining(
            self.expires_at
                .duration_since(SystemTime::now())
                .ok()
                .map(|remaining| remaining.as_nanos()),
        )
        .map(Duration::from_nanos)
        .ok_or(StatusCode::UNAUTHORIZED)?;
        let deadline = Instant::now()
            .checked_add(remaining)
            .ok_or(StatusCode::UNAUTHORIZED)?;
        let state = self.subject_custody(auth).await?;
        login_expiry(auth, &SecretDigest::from_bytes(self.login), &self.subject).await?;
        let tokens = state.tokens.as_ref().ok_or(StatusCode::UNAUTHORIZED)?;
        let credential = tokens.access_token.expose();
        let resolved = RequestAuth {
            binding: None,
            credential_source: CredentialSource::Retained,
            subject: self.subject.clone(),
            authorization: self.authorization.clone(),
            profile: state.profile,
            delegated_credential: Some(credential.to_owned()),
            asserted_person: false,
            approval_origin: layer2_core::sandbox::agent_io::ApprovalOrigin::Person,
        };
        let receipt = PeerBrowserReceipt {
            claim: Arc::new(self),
            deadline,
            credential: SecretDigest::identify("peer-browser-credential", credential),
        };
        receipt.require_time()?;
        Ok((resolved, receipt))
    }

    // formal: core — Compare the request with the fixed peer GET method and retained target digest. | rules::relay_target_matches
    fn matches(&self, method: &Method, uri: &Uri) -> bool {
        relay_target_matches(
            Some((Method::GET.as_str(), &self.target)),
            method.as_str(),
            BrowserRelayProof::target_digest(uri).as_bytes(),
        )
    }

    // formal: core — Recheck the original peer subject and verification key in the custody store. | rules::relay_verification_key_matches
    async fn subject_custody(&self, auth: &AuthState) -> Result<SubjectAuthState, StatusCode> {
        subject_custody(auth, &self.subject, &self.key).await
    }
}

impl PeerBrowserReceipt {
    pub fn matches(&self, method: &Method, uri: &Uri) -> bool {
        self.claim.matches(method, uri)
    }

    // The original credential digest is checked only after subject, authority and both clocks.
    // formal: core — Bind the live peer receipt to the current retained caller and exact presented credential. | standing_rules::relay_peer_authority_matches
    pub(super) fn matches_caller(&self, context: &CallerContext, credential: Option<&str>) -> bool {
        if self.require_time().is_err() {
            return false;
        }
        let published: Vec<_> = self.claim.authorization.iter().collect();
        let expected: Vec<_> = context.caller.authorization.iter().collect();
        if !relay_peer_authority_matches(
            &context.credential_source,
            self.claim.subject.as_str(),
            context.caller.subject.as_str(),
            &published,
            &expected,
        ) {
            return false;
        }
        let observed =
            credential.map(|value| SecretDigest::identify("peer-browser-credential", value));
        crate::rules::relay_peer_digest_matches(
            self.credential.as_bytes(),
            observed.as_ref().map(SecretDigest::as_bytes),
        )
    }

    // formal: core — Recheck both clocks around the original subject and browser login reads. | rules::browser_expiry_is_live
    pub(super) async fn current(&self, auth: &AuthState) -> Result<(), StatusCode> {
        self.require_time()?;
        self.claim.subject_custody(auth).await?;
        login_expiry(
            auth,
            &SecretDigest::from_bytes(self.claim.login),
            &self.claim.subject,
        )
        .await?;
        self.require_time()
    }

    // formal: core — Apply strict expiry to the monotonic clock first, then the original wall clock. | rules::browser_expiry_is_live
    pub(in crate::auth) fn require_time(&self) -> Result<(), StatusCode> {
        if !browser_expiry_is_live(
            self.deadline
                .checked_duration_since(Instant::now())
                .map(|left| left.as_nanos()),
        ) || !browser_expiry_is_live(
            self.claim
                .expires_at
                .duration_since(SystemTime::now())
                .ok()
                .map(|left| left.as_nanos()),
        ) {
            return Err(StatusCode::UNAUTHORIZED);
        }
        Ok(())
    }

    pub(in crate::auth) fn deadline(&self) -> Instant {
        self.deadline
    }
}
