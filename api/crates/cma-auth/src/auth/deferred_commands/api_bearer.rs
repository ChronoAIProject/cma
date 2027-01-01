//! An API credential is held independently; never borrowed from a browser login.

use super::*;
use crate::auth::{
    bearer_authorization,
    identity::VerifiedSubject,
    identity_lifetime::request_bearer_evidence,
    permissions::PermissionEvidence,
    persistence::{ApiBearerCustody, SecretDigest, SecretValue},
    verification_error::ProviderVerificationError,
};
use layer2_core::resource_access::{CallerContext, CredentialSource};

impl AuthState {
    fn prefetchable_api_bearer_id(
        &self,
        resolved: &RequestAuth,
        method: &axum::http::Method,
        matched_path: Option<&str>,
    ) -> Option<SecretDigest> {
        if *method != axum::http::Method::POST
            || !matches!(
                matched_path,
                Some(
                    "/api/v1/agents/{id}/input"
                        | "/api/v1/agents/{id}/steer"
                        | "/api/v1/agents/{id}/interrupt"
                        | "/api/v1/agents/{id}/approvals/{request_id}"
                        | "/api/v1/responses"
                        | "/api/v2/responses"
                        | "/api/v2/agents/{agent_id}/responses"
                        | "/api/v2/agents/{agent_id}/responses/{response_id}/queued-input"
                        | "/api/v2/agents/{agent_id}/responses/{response_id}/send-now"
                        | "/api/v2/agents/{agent_id}/responses/{response_id}/interrupt"
                        | "/api/v2/agents/{agent_id}/responses/{response_id}/controls"
                        | "/api/v2/agents/{agent_id}/responses/{response_id}/queued-cancellation"
                        | "/api/v1/agui/run"
                )
            )
        {
            return None;
        }
        let (CredentialSource::Independent { .. }, Some(token)) = (
            resolved.credential_source,
            resolved.delegated_credential.as_deref(),
        ) else {
            return None;
        };
        if !self.permits_oauth_or_key_commands(token) {
            return None;
        }
        let credential = self.provider_credential_context(&resolved.subject, token)?;
        ApiBearerCustody::identity(
            &credential.issuer,
            &resolved.subject,
            &credential.credential_id,
        )
        .ok()
    }

    /// Pure read-only prefetch of an immutable API bearer custody row so
    /// ingress middleware can overlap it with standing and audit binding.
    pub(in crate::auth) async fn prefetch_api_bearer_custody(
        &self,
        resolved: &RequestAuth,
        method: &axum::http::Method,
        matched_path: Option<&str>,
    ) -> Option<ApiBearerCustody> {
        let id = self.prefetchable_api_bearer_id(resolved, method, matched_path)?;
        self.store.api_bearer(&id).await.ok().flatten()
    }

    /// Spawn a pure read-only prefetch of an immutable API bearer custody row
    /// (and binding-key exclusion for agent keys) so it overlaps with
    /// downstream middleware, body extraction, and direct reservation reads.
    pub(in crate::auth) fn spawn_api_bearer_custody_prefetch(
        &self,
        resolved: &RequestAuth,
        method: &axum::http::Method,
        matched_path: Option<&str>,
    ) -> Option<tokio::task::JoinHandle<super::super::identity_lifetime::PrefetchedApiBearerCheck>>
    {
        let id = self.prefetchable_api_bearer_id(resolved, method, matched_path)?;
        let store = self.store.clone();
        let binding_check = resolved
            .delegated_credential
            .as_deref()
            .filter(|token| crate::auth::agent_keys::is_agent_key(token))
            .and_then(|token| {
                let bindings = self.bindings.clone()?;
                let hash = format!("{:x}", Sha256::digest(token.as_bytes()));
                Some((bindings, hash))
            });
        Some(tokio::spawn(async move {
            match binding_check {
                Some((bindings, hash)) => {
                    let (custody, known_binding_key) =
                        tokio::join!(store.api_bearer(&id), bindings.contains_key_hash(&hash),);
                    super::super::identity_lifetime::PrefetchedApiBearerCheck {
                        custody: custody.map_err(|_| ()),
                        known_binding_key: known_binding_key.map_err(|_| ()),
                    }
                }
                None => super::super::identity_lifetime::PrefetchedApiBearerCheck {
                    custody: store.api_bearer(&id).await.map_err(|_| ()),
                    known_binding_key: Ok(false),
                },
            }
        }))
    }

    pub async fn independent_command_authority(
        &self,
        context: &CallerContext,
        credential: &str,
    ) -> Result<AgentAuthorizationRevision, CommandAuthorizationError> {
        let evidence = request_bearer_evidence(self, credential);
        let record = self
            .checked_api_custody(context, credential, evidence)
            .await?;
        if record
            .expires_at
            .is_some_and(|expiry| expiry <= SystemTime::now())
        {
            return Err(CommandAuthorizationError::Revoked);
        }
        // Reuse the read-only custody lookup overlapped during ingress middleware
        // when it already observed the immutable record for this exact request;
        // otherwise read before inserting so steady-state API requests avoid a
        // duplicate-key write failure and second lookup on every command.
        let existing =
            match super::super::identity_lifetime::request_api_bearer_custody(self, &record.id)
                .await
            {
                Some(existing) => Some(existing),
                None => self
                    .store
                    .api_bearer(&record.id)
                    .await
                    .map_err(|_| CommandAuthorizationError::Unavailable)?,
            };
        match existing {
            Some(existing) if existing == record => {
                if record
                    .expires_at
                    .is_some_and(|expiry| expiry <= SystemTime::now())
                {
                    return Err(CommandAuthorizationError::Revoked);
                }
            }
            Some(_) => return Err(CommandAuthorizationError::Revoked),
            None => {
                let inserted = self
                    .store
                    .insert_api_bearer(record.clone())
                    .await
                    .map_err(|_| CommandAuthorizationError::Unavailable)?;
                if !inserted {
                    self.require_api_custody(&record).await?;
                }
            }
        }
        api_authority(&record)
    }

    pub(super) async fn independent_receipt_authority(
        &self,
        context: &CallerContext,
        credential: &str,
    ) -> Result<AgentAuthorizationRevision, CommandAuthorizationError> {
        // Receipt reads straddle custody and resource I/O. Each release fence
        // must observe any provider revocation since ingress.
        let record = self.checked_api_custody(context, credential, None).await?;
        let retained = self
            .store
            .api_bearer(&record.id)
            .await
            .map_err(|_| CommandAuthorizationError::Unavailable)?;
        // An authenticated caller without a retained custody row can still
        // observe an indeterminate result for an intent that never arrived.
        if retained
            .as_ref()
            .is_some_and(|retained| retained != &record)
        {
            return Err(CommandAuthorizationError::Revoked);
        }
        api_authority(&record)
    }

    async fn checked_api_custody(
        &self,
        context: &CallerContext,
        credential: &str,
        evidence: Option<std::sync::Arc<VerifiedSubject>>,
    ) -> Result<ApiBearerCustody, CommandAuthorizationError> {
        if !matches!(
            context.actor,
            AgentActor::Api {
                delegation_id: None,
                ..
            }
        ) {
            return Err(CommandAuthorizationError::Revoked);
        }
        let request = self
            .verify_independent_bearer(&context.caller.subject, credential, evidence)
            .await?;
        if request.credential_source != context.credential_source {
            return Err(CommandAuthorizationError::Revoked);
        }
        let CredentialSource::Independent { expires_at } = request.credential_source else {
            return Err(CommandAuthorizationError::Revoked);
        };
        ApiBearerCustody::new(
            context.credential.issuer.clone(),
            context.caller.subject.clone(),
            context.credential.credential_id.clone(),
            SecretValue::new(credential.to_owned()),
            expires_at,
        )
        .map_err(|_| CommandAuthorizationError::Revoked)
    }

    pub async fn retained_api_custody(
        &self,
        subject: &layer2_core::SubjectId,
        authority: &AgentAuthorizationRevision,
    ) -> Result<ApiBearerCustody, CommandAuthorizationError> {
        let id = api_custody_id(&authority.authority_id)?;
        let record = self
            .store
            .api_bearer(&id)
            .await
            .map_err(|_| CommandAuthorizationError::Unavailable)?
            .ok_or(CommandAuthorizationError::Revoked)?;
        record
            .validate()
            .map_err(|_| CommandAuthorizationError::Revoked)?;
        if record.subject != *subject
            || &api_authority(&record)? != authority
            || self
                .provider_credential_context(subject, record.access_token.expose())
                .is_none_or(|context| {
                    context.issuer != record.issuer || context.credential_id != record.credential_id
                })
            || record
                .expires_at
                .is_some_and(|expiry| expiry <= SystemTime::now())
        {
            return Err(CommandAuthorizationError::Revoked);
        }
        Ok(record)
    }

    pub async fn verify_api_custody(
        &self,
        record: &ApiBearerCustody,
    ) -> Result<RequestAuth, CommandAuthorizationError> {
        self.require_api_custody(record).await?;
        let request = self.verify_api_custody_loaded(record).await?;
        self.require_api_custody(record).await?;
        Ok(request)
    }

    /// Verify a freshly loaded immutable [`ApiBearerCustody`] row when the
    /// caller already read it from storage and will confirm custody post-IO.
    pub(super) async fn verify_api_custody_loaded(
        &self,
        record: &ApiBearerCustody,
    ) -> Result<RequestAuth, CommandAuthorizationError> {
        if record
            .expires_at
            .is_some_and(|expiry| expiry <= SystemTime::now())
        {
            return Err(CommandAuthorizationError::Revoked);
        }
        let token = record.access_token.expose();
        let request = self
            .verify_independent_bearer(&record.subject, token, request_bearer_evidence(self, token))
            .await?;
        if request.credential_source
            != (CredentialSource::Independent {
                expires_at: record.expires_at,
            })
        {
            return Err(CommandAuthorizationError::Revoked);
        }
        Ok(request)
    }

    pub(in crate::auth) async fn require_api_custody(
        &self,
        record: &ApiBearerCustody,
    ) -> Result<(), CommandAuthorizationError> {
        if record
            .expires_at
            .is_some_and(|expiry| expiry <= SystemTime::now())
        {
            return Err(CommandAuthorizationError::Revoked);
        }
        let current = self
            .store
            .api_bearer(&record.id)
            .await
            .map_err(|_| CommandAuthorizationError::Unavailable)?;
        if current.as_ref() != Some(record)
            || record
                .expires_at
                .is_some_and(|expiry| expiry <= SystemTime::now())
        {
            return Err(CommandAuthorizationError::Revoked);
        }
        Ok(())
    }

    async fn verify_independent_bearer(
        &self,
        subject: &layer2_core::SubjectId,
        credential: &str,
        evidence: Option<std::sync::Arc<VerifiedSubject>>,
    ) -> Result<RequestAuth, CommandAuthorizationError> {
        if !self.permits_oauth_or_key_commands(credential) {
            return Err(CommandAuthorizationError::Revoked);
        }
        self.require_ordinary_api_credential(credential).await?;
        let (verified, used_provider_io) = if let Some(evidence) = evidence {
            (evidence, false)
        } else {
            let metadata = self
                .metadata()
                .await
                .map_err(|_| CommandAuthorizationError::Unavailable)?;
            let evidence = bearer_authorization::verify_subject(self, &metadata, credential)
                .await
                .map_err(ProviderVerificationError::command_error)?;
            (evidence, true)
        };
        let PermissionEvidence::Active(permissions) = &verified.permissions else {
            return Err(CommandAuthorizationError::Revoked);
        };
        if !verified.independent_commands
            || verified
                .api_expires_at
                .is_some_and(|expiry| expiry <= SystemTime::now())
        {
            return Err(CommandAuthorizationError::Revoked);
        }
        let expires_at = verified.api_expires_at;
        let authorization =
            crate::permissions::capabilities_from_permissions(permissions.iter().cloned());
        if verified.subject != *subject || !authorization.allows(Capability::UseOwnSandboxes) {
            return Err(CommandAuthorizationError::Revoked);
        }
        // Binding registration can race provider IO. A key that acquired a
        // restricted binding identity cannot retain earlier ambient authority.
        if used_provider_io {
            self.require_ordinary_api_credential(credential).await?;
        }
        Ok(RequestAuth {
            binding: None,
            credential_source: CredentialSource::Independent { expires_at },
            subject: verified.subject.clone(),
            authorization,
            profile: verified.profile.clone(),
            delegated_credential: Some(credential.to_owned()),
            asserted_person: false,
            approval_origin: crate::auth::identity::approval_origin(
                credential,
                verified.agent_key_id.clone(),
            ),
        })
    }

    async fn require_ordinary_api_credential(
        &self,
        credential: &str,
    ) -> Result<(), CommandAuthorizationError> {
        if crate::auth::agent_keys::is_agent_key(credential)
            && self
                .is_known_binding_key(credential)
                .await
                .map_err(|_| CommandAuthorizationError::Unavailable)?
        {
            return Err(CommandAuthorizationError::Revoked);
        }
        Ok(())
    }
}

pub(super) fn api_authority(
    record: &ApiBearerCustody,
) -> Result<AgentAuthorizationRevision, CommandAuthorizationError> {
    let expiry = record
        .expires_at
        .map(|expiry| {
            expiry
                .duration_since(SystemTime::UNIX_EPOCH)
                .map(|value| value.as_secs().to_string())
                .map_err(|_| CommandAuthorizationError::Revoked)
        })
        .transpose()?
        .unwrap_or_else(|| "none".into());
    let id: String = record
        .id
        .as_bytes()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    Ok(AgentAuthorizationRevision {
        replay_principal: None,
        authority_id: format!("api:{id}:{expiry}"),
        policy_revision: POLICY_REVISION,
        grant_revision: None,
    })
}

pub(super) fn api_custody_id(authority: &str) -> Result<SecretDigest, CommandAuthorizationError> {
    let (hex, _) = authority
        .strip_prefix("api:")
        .and_then(|rest| rest.split_once(':'))
        .ok_or(CommandAuthorizationError::Revoked)?;
    if hex.len() != 64
        || !hex
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
    {
        return Err(CommandAuthorizationError::Revoked);
    }
    let mut bytes = [0; 32];
    for (index, chunk) in hex.as_bytes().chunks_exact(2).enumerate() {
        let chunk = std::str::from_utf8(chunk).map_err(|_| CommandAuthorizationError::Revoked)?;
        bytes[index] =
            u8::from_str_radix(chunk, 16).map_err(|_| CommandAuthorizationError::Revoked)?;
    }
    Ok(SecretDigest::from_bytes(bytes))
}
