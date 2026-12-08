//! Read-only direct personal-owner authority preview for independent API
//! bearers, overlapping immutable custody confirmation with reservation reads.

use std::sync::Arc;
use std::time::SystemTime;

use layer2_core::resource_access::{CallerContext, CredentialSource};
use layer2_core::sandbox::agent_io::{
    AgentActor, CommandAuthorizationError, DirectPersonalAuthority,
};
use layer2_core::Capability;

use crate::auth::{
    permissions::PermissionEvidence,
    persistence::{ApiBearerCustody, SecretValue},
    AuthState,
};

impl AuthState {
    pub(super) fn prepare_direct_independent_authority(
        &self,
        context: &CallerContext,
        credential: &str,
    ) -> Option<DirectPersonalAuthority> {
        if !self.defer_personal_sandbox_list_standing
            || !context.validate_principal()
            || !matches!(
                &context.actor,
                AgentActor::Api {
                    delegation_id: None,
                    ..
                }
            )
            || !matches!(
                context.credential_source,
                CredentialSource::Independent { .. }
            )
            || !self.permits_oauth_or_key_commands(credential)
            || self
                .provider_credential_context(&context.caller.subject, credential)
                .as_ref()
                != Some(&context.credential)
        {
            return None;
        }
        let standing =
            layer2_core::resource_access::ResourceAccessService::peek_deferred_opening_standing(
                &self.standing,
                &context.caller.subject,
            );
        let (auth_arc, evidence, prefetched) =
            super::super::identity_lifetime::request_direct_api_bearer(self, credential)?;
        let PermissionEvidence::Active(permissions) = &evidence.permissions else {
            return None;
        };
        if !evidence.independent_commands
            || evidence
                .api_expires_at
                .is_some_and(|expiry| expiry <= SystemTime::now())
        {
            return None;
        }
        let authorization =
            crate::permissions::capabilities_from_permissions(permissions.iter().cloned());
        if evidence.subject != context.caller.subject
            || !authorization.allows(Capability::UseOwnSandboxes)
            || (CredentialSource::Independent {
                expires_at: evidence.api_expires_at,
            }) != context.credential_source
        {
            return None;
        }
        let record = ApiBearerCustody::new(
            context.credential.issuer.clone(),
            context.caller.subject.clone(),
            context.credential.credential_id.clone(),
            SecretValue::new(credential.to_owned()),
            evidence.api_expires_at,
        )
        .ok()?;
        let authority = super::api_bearer::api_authority(&record).ok()?;
        let check_auth = Arc::downgrade(&auth_arc);
        let check_evidence = evidence.clone();
        let expires_at = record.expires_at;
        let is_current = Box::new(move || {
            let Some(auth) = check_auth.upgrade() else {
                return false;
            };
            !expires_at.is_some_and(|expiry| expiry <= SystemTime::now())
                && super::super::identity_lifetime::current(&auth, &check_evidence)
        });
        let confirm_auth = Arc::downgrade(&auth_arc);
        let confirm_evidence = evidence;
        let confirm = Box::pin(async move {
            let (check, standing_ok) = match standing {
                Some(standing) => {
                    let (check, standing_result) =
                        tokio::join!(prefetched.resolve_check(), standing);
                    (check, standing_result.is_ok())
                }
                None => (prefetched.resolve_check().await, true),
            };
            if !standing_ok {
                return Ok(false);
            }
            match check.known_binding_key {
                Ok(true) => return Err(CommandAuthorizationError::Revoked),
                Ok(false) => {}
                Err(()) => return Err(CommandAuthorizationError::Unavailable),
            }
            let Some(auth) = confirm_auth.upgrade() else {
                return Err(CommandAuthorizationError::Revoked);
            };
            if !super::super::identity_lifetime::current(&auth, &confirm_evidence)
                || record
                    .expires_at
                    .is_some_and(|expiry| expiry <= SystemTime::now())
            {
                return Err(CommandAuthorizationError::Revoked);
            }
            match check.custody {
                Ok(Some(existing)) if existing == record => Ok(true),
                Ok(Some(_)) => Err(CommandAuthorizationError::Revoked),
                Ok(None) => {
                    let inserted = auth
                        .store
                        .insert_api_bearer(record.clone())
                        .await
                        .map_err(|_| CommandAuthorizationError::Unavailable)?;
                    if !inserted {
                        auth.require_api_custody(&record).await?;
                    }
                    if !super::super::identity_lifetime::current(&auth, &confirm_evidence) {
                        return Err(CommandAuthorizationError::Revoked);
                    }
                    Ok(true)
                }
                Err(()) => Err(CommandAuthorizationError::Unavailable),
            }
        });
        Some(DirectPersonalAuthority {
            authorization: authority,
            confirm,
            is_current,
        })
    }
}
