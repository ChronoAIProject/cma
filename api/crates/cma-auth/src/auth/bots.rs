//! Resolve current, refreshable human authority for owner-admitted Bot work.
use super::{cookie_authorization, persistence::SecretValue, refresh, AuthState};
use layer2_core::{bots::BotError, Capability, SubjectId};
use std::time::{Duration, SystemTime};

impl AuthState {
    pub async fn bot_authority_token(
        &self,
        bot: &layer2_core::bots::Bot,
    ) -> Result<SecretValue, BotError> {
        use layer2_core::resource_access::{
            OrganizationAuthority, OrganizationRole, ResourceOwner,
        };
        let token = match (bot.authorization_grant_id(), bot.credential_incarnation()) {
            (Some(grant), Some(incarnation)) => {
                self.linked_bot_token(grant, bot.credential_subject(), incarnation)
                    .await?
            }
            (None, None) => self.bot_owner_token(bot.credential_subject()).await?,
            _ => return Err(BotError::Forbidden),
        };
        if let ResourceOwner::Organization { subject } = bot.resource_owner() {
            let caller = layer2_core::Caller::new(
                bot.credential_subject().clone(),
                layer2_core::Authorization::none(),
            );
            let context = self
                .organization_context(&caller, token.expose(), &subject)
                .await
                .map_err(|_| BotError::Forbidden)?;
            if !context.memberships.iter().any(|membership| {
                membership.organization == subject
                    && membership.role == OrganizationRole::Admin
                    && membership.is_current(&context.credential, SystemTime::now())
            }) {
                return Err(BotError::Forbidden);
            }
        }
        Ok(token)
    }
    /// The browser and personal-token paths still require the actual retained login.
    pub async fn authorize_bot_request(
        &self,
        request: &super::RequestAuth,
    ) -> Result<bool, layer2_core::StoreError> {
        // Proxy commands may use an owner's retained token for execution, but
        // that custody does not turn the proxy grant into personal Bot consent.
        if matches!(
            request.credential_source,
            layer2_core::resource_access::CredentialSource::IdentityProxy { .. }
        ) {
            return Ok(false);
        }
        let Some(credential) = request.delegated_credential.as_deref() else {
            return Ok(false);
        };
        if !personal(credential) {
            return Ok(false);
        }
        let Some(state) = self.store.subject(&request.subject).await? else {
            return Ok(false);
        };
        state.validate()?;
        Ok(state.subject == request.subject
            && state.tokens.as_ref().is_some_and(|tokens| {
                tokens.access_token.expose() == credential
                    && tokens.expires_at > SystemTime::now()
                    && tokens
                        .refresh_token
                        .as_ref()
                        .is_some_and(|t| !t.expose().is_empty())
            }))
    }
    /// Only a directly introspected personal key may act for its owner here.
    /// Keep the caller's permissions. Only inline creation receives an outbound
    /// credential, and it must be the owner's renewable sign-in.
    // formal: core — Resolve the retained login only when required and apply the observed key expiry. | account_access_rules::bot_key_route
    pub(super) async fn authorize_bot_route(
        &self,
        request: &mut super::RequestAuth,
        method: &str,
        route: Option<&str>,
    ) -> Result<bool, layer2_core::StoreError> {
        use crate::account_access_rules::{bot_key_route, BotKeyRoute};
        use layer2_core::sandbox::agent_io::ApprovalOrigin;
        if !matches!(request.approval_origin, ApprovalOrigin::AgentKey { .. }) {
            return self.authorize_bot_request(request).await;
        }
        let Some((_, expires_at)) = request.account_key() else {
            return Ok(false);
        };
        let route = bot_key_route(
            method,
            route.unwrap_or_default(),
            request.authorization.allows(Capability::ManageOwnBots),
        );
        if route == BotKeyRoute::Refuse {
            return Ok(false);
        }

        request.delegated_credential = None;
        if route != BotKeyRoute::ReadLocally {
            let login = match self.bot_owner_token(&request.subject).await {
                Ok(login) => login,
                Err(BotError::Forbidden) => return Ok(false),
                Err(_) => {
                    return Err(layer2_core::StoreError::Unavailable(
                        "Bot owner authority unavailable".into(),
                    ))
                }
            };
            if route == BotKeyRoute::AttachLogin {
                request.delegated_credential = Some(login.expose().to_owned());
            }
        }
        Ok(crate::account_access_rules::observed_expiry_live(
            expires_at,
        ))
    }

    pub async fn bot_owner_token(&self, owner: &SubjectId) -> Result<SecretValue, BotError> {
        self.bot_owner_token_fenced(owner, None).await
    }

    pub(crate) async fn bot_owner_token_fenced(
        &self,
        owner: &SubjectId,
        expected_incarnation: Option<&str>,
    ) -> Result<SecretValue, BotError> {
        self.renewable_actor_token(owner, expected_incarnation, Some(Capability::ManageOwnBots))
            .await
    }

    pub(in crate::auth) async fn actor_token_fenced(
        &self,
        owner: &SubjectId,
        expected_incarnation: Option<&str>,
    ) -> Result<SecretValue, BotError> {
        self.renewable_actor_token(owner, expected_incarnation, None)
            .await
    }

    pub(super) async fn renewable_actor_token(
        &self,
        owner: &SubjectId,
        expected_incarnation: Option<&str>,
        required: Option<Capability>,
    ) -> Result<SecretValue, BotError> {
        tokio::time::timeout(Duration::from_secs(15), async {
            let mut state = self
                .store
                .subject(owner)
                .await
                .map_err(|_| BotError::Unavailable)?
                .ok_or(BotError::Forbidden)?;
            state.validate().map_err(|_| BotError::Unavailable)?;
            if state.subject != *owner
                || expected_incarnation.is_some_and(|expected| expected != state.incarnation)
            {
                return Err(BotError::Forbidden);
            }
            let incarnation = state.incarnation.clone();
            refresh::refresh_if_needed(self, &mut state)
                .await
                .map_err(|_| BotError::Unavailable)?;
            if state.incarnation != incarnation {
                return Err(BotError::Forbidden);
            }
            let tokens = state.tokens.as_ref().ok_or(BotError::Forbidden)?;
            if tokens
                .refresh_token
                .as_ref()
                .is_none_or(|t| t.expose().is_empty())
                || tokens.expires_at <= SystemTime::now() + Duration::from_secs(60)
                || !personal(tokens.access_token.expose())
            {
                return Err(BotError::Forbidden);
            }
            let request = cookie_authorization::request_for_cookie(self, owner, state.clone())
                .await
                .map_err(|_| BotError::Unavailable)?;
            if required.is_some_and(|capability| !request.authorization.allows(capability))
                || request.delegated_credential.as_deref() != Some(tokens.access_token.expose())
            {
                return Err(BotError::Forbidden);
            }
            cookie_authorization::require_current_custody(self, &state)
                .await
                .map_err(|_| BotError::Forbidden)?;
            Ok(tokens.access_token.clone())
        })
        .await
        .map_err(|_| BotError::Unavailable)?
    }
}

fn personal(token: &str) -> bool {
    !token.starts_with("nyx_")
        && !token.starts_with("nyxid_")
        && super::bearer::permits_personal_authority(token)
}

#[async_trait::async_trait]
impl layer2_core::bots::BotScopeAuthority for AuthState {
    // formal: core — Run provider verification under its timeout and convert the observed outcome. | account_access_rules::bot_scope_outcome
    async fn check_bot_scope(
        &self,
        owner: &SubjectId,
        login: &str,
        key_id: &str,
        services: &[layer2_core::ServiceId],
        requested: &[String],
    ) -> Result<(), BotError> {
        use crate::account_access_rules::{bot_scope_outcome, BotScopeOutcome};
        use layer2_core::sandbox::agent_access::AgentAccessError;
        // Bot admission already verified the renewable login and ManageOwnBots.
        // Reuse the access approval scope check without creating a command revision.
        let provider = tokio::time::timeout(
            Duration::from_secs(15),
            self.check_approval_scope(owner, login, key_id, services, requested),
        )
        .await
        .ok()
        .map(|result| result.map_err(|error| matches!(error, AgentAccessError::Unavailable)));
        match bot_scope_outcome(provider) {
            BotScopeOutcome::Allow => Ok(()),
            BotScopeOutcome::Forbidden => Err(BotError::Forbidden),
            BotScopeOutcome::Unavailable => Err(BotError::Unavailable),
        }
    }
}
