//! Replay immutable channel and connection unbind targets under debt custody.

use super::{client::GatewayClient, connections::ChannelConnections, GatewayBots};
use crate::{
    auth::persistence::SecretValue,
    store::outbox_debts::{AttemptError, UnbindTarget},
};
use layer2_core::{bots::BotError, resource_access::ResourceOwner, DerivedOpKey, SubjectId};
use reqwest::{header, Response, StatusCode};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum UnbindFailure {
    Retry(AttemptError),
    Permanent(AttemptError),
    CustodyLost,
    VersionConflict,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub(crate) enum ConnectionCustody {
    Exclusive,
    Shared,
}

/// The claim owner supplies this from verified original binding custody. A
/// Gateway 404 is intentionally ambiguous about the existence of foreign data.
pub(crate) struct QualifiedUnbind<'a> {
    pub target: &'a UnbindTarget,
    pub connection: ConnectionCustody,
    /// An independently verified revision of the same owner and binding after
    /// the Gateway refused the recorded version. Unknown delivery keeps it absent.
    pub requalified: Option<&'a UnbindTarget>,
}

pub(crate) struct UnbindAuthority<'a> {
    pub debt_owner: &'a SubjectId,
    pub resource_owner: &'a ResourceOwner,
    pub grant: &'a SecretValue,
    pub qualified_targets: &'a [QualifiedUnbind<'a>],
}

impl GatewayBots {
    pub(crate) async fn unbind_targets(
        &self,
        authority: UnbindAuthority<'_>,
        targets: &[UnbindTarget],
        effect_key: &DerivedOpKey,
        is_current: &(dyn Fn() -> bool + Send + Sync),
    ) -> Result<String, UnbindFailure> {
        unbind_targets(
            &self.gateway,
            &self.connections,
            authority,
            targets,
            effect_key,
            is_current,
        )
        .await
    }
}

pub(super) async fn unbind_targets(
    gateway: &GatewayClient,
    connections: &ChannelConnections,
    authority: UnbindAuthority<'_>,
    targets: &[UnbindTarget],
    effect_key: &DerivedOpKey,
    is_current: &(dyn Fn() -> bool + Send + Sync),
) -> Result<String, UnbindFailure> {
    use UnbindFailure::{CustodyLost, Permanent, Retry};

    let UnbindAuthority {
        debt_owner,
        resource_owner,
        grant,
        qualified_targets,
    } = authority;
    let owner = match resource_owner {
        ResourceOwner::Person { subject } | ResourceOwner::Organization { subject } => subject,
    };
    if debt_owner != owner || debt_owner.as_str().is_empty() {
        return Err(Permanent(AttemptError::AuthorityMismatch));
    }
    if targets.is_empty() {
        return Err(Permanent(AttemptError::InvalidPayload));
    }

    let mut qualified = BTreeMap::new();
    for proof in qualified_targets {
        let version = match proof.requalified {
            Some(current)
                if current.channel_id == proof.target.channel_id
                    && current.connection_ref == proof.target.connection_ref
                    && current.binding_id == proof.target.binding_id
                    && current.version > proof.target.version =>
            {
                current.version
            }
            Some(_) => return Err(Permanent(AttemptError::AuthorityMismatch)),
            None => proof.target.version,
        };
        let qualified_target = (version, proof.connection);
        if qualified
            .insert(proof.target, qualified_target)
            .is_some_and(|existing| existing != qualified_target)
        {
            return Err(Permanent(AttemptError::AuthorityMismatch));
        }
    }
    let mut channels = BTreeMap::new();
    let mut bindings = BTreeSet::new();
    let mut references = BTreeMap::new();
    for target in targets {
        let (version, connection) = qualified
            .get(target)
            .copied()
            .ok_or(Retry(AttemptError::ProofUnavailable))?;
        if !valid_channel(&target.channel_id, target.version)
            || super::connections::reference(&target.connection_ref).is_err()
            || !valid_id(&target.binding_id, 4096)
        {
            return Err(Permanent(AttemptError::InvalidPayload));
        }
        if channels
            .insert(target.channel_id.as_str(), version)
            .is_some_and(|v| v != version)
        {
            return Err(Permanent(AttemptError::InvalidPayload));
        }
        bindings.insert(target);
        references
            .entry(target.connection_ref.as_str())
            .and_modify(|custody| {
                if connection == ConnectionCustody::Shared {
                    *custody = ConnectionCustody::Shared;
                }
            })
            .or_insert(connection);
    }

    for (&channel, &version) in &channels {
        if !is_current() {
            return Err(CustodyLost);
        }
        let reply = gateway
            .delete_channel(grant.expose(), resource_owner, channel, version)
            .await
            .map_err(transport)?;
        exact_delete(reply, true).await?;
    }
    for (id, custody) in &references {
        if *custody == ConnectionCustody::Shared {
            continue;
        }
        if !is_current() {
            return Err(CustodyLost);
        }
        let reply = connections
            .delete_connection(grant.expose(), resource_owner, id)
            .await
            .map_err(transport)?;
        exact_delete(reply, false).await?;
    }
    if !is_current() {
        return Err(CustodyLost);
    }
    let evidence = serde_json::to_vec(&(
        effect_key.as_str(),
        resource_owner,
        bindings,
        channels,
        references,
    ))
    .map_err(|_| Permanent(AttemptError::InvalidPayload))?;
    Ok(format!("{:x}", Sha256::digest(evidence)))
}

pub(super) fn valid_channel(channel: &str, version: u64) -> bool {
    valid_id(channel, 512) && version > 0
}

fn valid_id(value: &str, maximum: usize) -> bool {
    !value.is_empty()
        && value.len() <= maximum
        && value.trim() == value
        && !matches!(value, "." | "..")
        && !value.chars().any(char::is_control)
}

fn gateway_protocol(response: &Response) -> bool {
    response
        .headers()
        .get("cmaeg-protocol-version")
        .is_some_and(|value| value == "1")
}

pub(super) fn interactive_delete(response: &Response) -> Result<(), BotError> {
    match response.status() {
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => Err(BotError::Forbidden),
        StatusCode::OK | StatusCode::NO_CONTENT | StatusCode::NOT_FOUND
            if gateway_protocol(response) =>
        {
            Ok(())
        }
        StatusCode::CONFLICT => Err(BotError::Conflict),
        _ => Err(BotError::Unavailable),
    }
}

fn transport(error: BotError) -> UnbindFailure {
    match error {
        BotError::Conflict | BotError::Forbidden => {
            UnbindFailure::Permanent(AttemptError::AuthorityMismatch)
        }
        _ => UnbindFailure::Retry(AttemptError::Unavailable),
    }
}

async fn exact_delete(response: Response, channel: bool) -> Result<(), UnbindFailure> {
    use UnbindFailure::{Permanent, Retry};

    if !gateway_protocol(&response) {
        return Err(Retry(AttemptError::ProofUnavailable));
    }
    match response.status().as_u16() {
        200 | 204 => Ok(()),
        202 => Err(Retry(AttemptError::ProofUnavailable)),
        408 | 429 | 500..=599 => Err(Retry(AttemptError::Unavailable)),
        401 => Err(Retry(AttemptError::ReauthorizationRequired)),
        409 if channel => match problem_code(response).await?.as_deref() {
            Some("conflict") => Err(UnbindFailure::VersionConflict),
            Some("provider_rejected") => Err(Permanent(AttemptError::AuthorityMismatch)),
            _ => Err(Retry(AttemptError::ProofUnavailable)),
        },
        404 => {
            if problem_code(response).await?.as_deref() == Some("channel_not_found") {
                Ok(())
            } else {
                Err(Retry(AttemptError::ProofUnavailable))
            }
        }
        _ => Err(Permanent(AttemptError::AuthorityMismatch)),
    }
}

async fn problem_code(mut response: Response) -> Result<Option<String>, UnbindFailure> {
    const MAX_PROBLEM_BYTES: usize = 4096;

    #[derive(Deserialize)]
    struct Problem {
        status: u16,
        code: String,
    }

    if response
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split(';').next())
        != Some("application/problem+json")
    {
        return Ok(None);
    }
    let status = response.status().as_u16();
    let mut body = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| UnbindFailure::Retry(AttemptError::Unavailable))?
    {
        if chunk.len() > MAX_PROBLEM_BYTES - body.len() {
            return Ok(None);
        }
        body.extend_from_slice(&chunk);
    }
    Ok(serde_json::from_slice::<Problem>(&body)
        .ok()
        .filter(|problem| problem.status == status)
        .map(|problem| problem.code))
}

#[cfg(test)]
impl GatewayBots {
    /// An Outbox fixture delivers unbind effects only. Any other Bot effect
    /// would need an owner token, which this fixture refuses to supply.
    pub(crate) fn unbind_fixture(gateway_base: &str) -> std::sync::Arc<Self> {
        struct NoBotTokens;

        #[async_trait::async_trait]
        impl super::OwnerTokens for NoBotTokens {
            async fn bot_owner_token(&self, _: &SubjectId) -> Result<SecretValue, BotError> {
                Err(BotError::Forbidden)
            }
        }

        let http = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(5))
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .build()
            .unwrap();
        let identity = "https://identity.invalid";
        std::sync::Arc::new(Self {
            auth: std::sync::Arc::new(NoBotTokens),
            gateway: GatewayClient::new(
                http.clone(),
                &crate::config::GatewayConfig {
                    binding_preparation_enabled: false,
                    conversation_reset_enabled: false,
                    base_url: gateway_base.into(),
                    public_url: gateway_base.into(),
                    public_api_url: gateway_base.into(),
                    public_api_aliases: vec![],
                },
                identity.into(),
            )
            .unwrap(),
            nyxid: super::nyxid::NyxidClient {
                http: http.clone(),
                base: identity.into(),
            },
            connections: ChannelConnections::new(http.clone(), gateway_base, gateway_base).unwrap(),
            issuer: crate::auth::keys::KeyIssuer::new(http, identity, "fixture"),
            public: gateway_base.into(),
        })
    }
}
