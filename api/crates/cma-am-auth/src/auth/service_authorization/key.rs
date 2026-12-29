//! A direct key may inspect grants with the owner's current sign-in. It never
//! receives that credential or a browser session, and cannot renew either.
use super::*;
use crate::auth::{
    cookie_authorization, identity_lifetime, persistence::SubjectAuthState, RequestAuth,
};
use layer2_core::{Caller, Capability};

#[derive(Clone)]
pub struct KeyReader {
    subject: SubjectId,
    key_id: String,
    expires_at: Option<SystemTime>,
}

impl KeyReader {
    pub(in crate::auth) fn attach(request: &mut axum::extract::Request, resolved: &RequestAuth) {
        let Some((id, expires_at)) = resolved.account_key() else {
            return;
        };
        if !matches!(
            (request.method().as_str(), request.uri().path()),
            ("GET", "/auth/service-authorization") | ("POST", "/auth/service-authorization/start")
        ) {
            return;
        }
        request.extensions_mut().insert(Self {
            subject: resolved.subject.clone(),
            key_id: id.into(),
            expires_at,
        });
    }

    pub fn check(&self, caller: &Caller) -> Result<(), RecoveryError> {
        if self.subject != caller.subject
            || !caller.authorization.allows(Capability::UseOwnSandboxes)
            || self
                .expires_at
                .is_some_and(|expiry| expiry <= SystemTime::now())
        {
            return Err(RecoveryError::Forbidden);
        }
        Ok(())
    }

    async fn owner(&self, auth: &AuthState) -> Result<SubjectAuthState, RecoveryError> {
        let owner = auth
            .store
            .subject(&self.subject)
            .await
            .map_err(|_| RecoveryError::Unknown)?
            .filter(|owner| {
                owner.subject == self.subject && owner.usable_tokens(SystemTime::now()).is_some()
            })
            .ok_or(RecoveryError::Forbidden)?;
        let verified =
            cookie_authorization::request_for_browser_cookie(auth, &self.subject, owner.clone())
                .await
                .map_err(|_| RecoveryError::Unknown)?
                .ok_or(RecoveryError::Forbidden)?;
        if auth.owner_session_authority(&verified).is_none()
            || !verified.authorization.allows(Capability::UseOwnSandboxes)
        {
            return Err(RecoveryError::Forbidden);
        }
        Ok(owner)
    }

    async fn read<T, F: Future<Output = Option<T>>>(
        &self,
        auth: &AuthState,
        headers: &HeaderMap,
        caller: &Caller,
        inspect: impl FnOnce(SecretValue) -> F,
    ) -> Result<Option<T>, RecoveryError> {
        self.check(caller)?;
        // Keep the original owner verification live across provider IO. A new
        // grant, different key or changed account must not inherit this read.
        let read = async {
            let owner = self.owner(auth).await?;
            let token = &owner
                .usable_tokens(SystemTime::now())
                .ok_or(RecoveryError::Forbidden)?
                .access_token;
            let result = inspect(token.clone()).await;
            let current = auth
                .resolve_request(headers)
                .await
                .map_err(|_| RecoveryError::Unknown)?
                .ok_or(RecoveryError::Forbidden)?;
            if current.subject != self.subject
                || current.account_key().map(|(id, _)| id) != Some(self.key_id.as_str())
                || !current.authorization.allows(Capability::UseOwnSandboxes)
                || auth
                    .standing
                    .authoritative(&self.subject)
                    .await
                    .map_err(|_| RecoveryError::Unknown)?
            {
                return Err(RecoveryError::Forbidden);
            }
            cookie_authorization::require_current_custody(auth, &owner)
                .await
                .map_err(|_| RecoveryError::Unknown)?;
            self.check(caller)?;
            tracing::info!(actor = "agent_key", key_id_sha256 = %crate::auth::identity::key_digest(&self.key_id), "Read owner service authorization");
            Ok(Some(result))
        };
        identity_lifetime::scope(auth, read, || RecoveryError::Forbidden)
            .await
            .map(Option::flatten)
    }

    pub(super) async fn account(
        &self,
        auth: &AuthState,
        headers: &HeaderMap,
        caller: &Caller,
        provider: &dyn GrantAuthority,
    ) -> Result<Option<VerifiedAccountGrant>, RecoveryError> {
        self.read(auth, headers, caller, |token| async move {
            provider_evidence(
                "account_grant",
                provider.account_with_token(auth, &caller.subject, &token),
            )
            .await
        })
        .await
    }
}
