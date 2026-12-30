use super::{profile, wire::*, EffectAdmission};
use crate::rules::channel_authority::{
    channel_endpoint_pair, channel_owner_wire, observed_channel_route, owned_channel, ChannelOwner,
    ChannelReadback, ChannelRelay, ChannelRoute,
};
use crate::rules::connection_receipts::{
    channel_advance_allowed, connection_callback_allowed, endpoint_segment_allowed, ChannelAdvance,
};
use crate::rules::provider_readback::agent_hash_tag_end;
use crate::rules::{
    level,
    provider_keys::{select_route_credential, RouteCredential},
    ChannelIdentity,
};
use cma_auth::provider::provider_http::read_json;
use layer2_core::{bots::*, resource_access::ResourceOwner};
use reqwest::{Client, Method, Response, Url};
use serde::Serialize;
use serde_json::json;

pub struct GatewayEndpoints<'a> {
    pub base_url: &'a str,
    pub public_url: &'a str,
    pub public_api_url: &'a str,
    pub public_api_aliases: &'a [String],
}

pub struct GatewayClient {
    http: Client,
    base: Url,
    public: Url,
    public_api: Url,
    public_api_aliases: Vec<Url>,
    issuer: String,
}
impl GatewayClient {
    // Proof open — Prove which origin and alias is parsed and the first refusal from the reqwest URL parser.
    pub fn new(http: Client, config: GatewayEndpoints<'_>, issuer: String) -> Result<Self, String> {
        Ok(Self {
            http,
            base: Url::parse(config.base_url).map_err(|_| "invalid gateway origin")?,
            public: Url::parse(config.public_url).map_err(|_| "invalid gateway public origin")?,
            public_api: Url::parse(config.public_api_url)
                .map_err(|_| "invalid gateway public API base")?,
            public_api_aliases: config
                .public_api_aliases
                .iter()
                .map(|base| {
                    Url::parse(base).map_err(|_| "invalid gateway public API alias".to_owned())
                })
                .collect::<Result<_, _>>()?,
            issuer,
        })
    }
    pub fn valid_callback(&self, channel: &str, value: &str) -> bool {
        [&self.public_api, &self.public]
            .into_iter()
            .chain(self.public_api_aliases.iter())
            .any(|base| {
                let expected = endpoint(base, "callbacks", Some(channel), None).ok();
                connection_callback_allowed(expected.as_ref().map(Url::as_str), value)
            })
    }

    // Proof open — Prove the exact base, collection and identifier passed to the URL builder.
    fn url(&self, collection: &str, id: Option<&str>) -> Result<Url, BotError> {
        endpoint(&self.base, collection, id, None)
    }
    // formal: blocked — Send the prepared request and read the protocol header. | reqwest and Serde | channel_owner_wire selects the exact optional owner header and gateway_protocol_header checks the response marker. | observed_binding::channel_observation_requires_exact_binding_owner_record_version_and_level
    async fn request<T: Serialize + ?Sized>(
        &self,
        token: &str,
        owner: &ResourceOwner,
        method: Method,
        url: Url,
        body: Option<&T>,
    ) -> Result<Response, BotError> {
        let mut request = self.http.request(method, url).bearer_auth(token);
        if let Some((name, subject)) = channel_owner_wire(owner_for_channel(owner)).header {
            request = request.header(name, subject);
        }
        let request = if let Some(body) = body {
            request.json(body)
        } else {
            request
        };
        let response = request.send().await.map_err(|_| BotError::Unavailable)?;
        if !super::channel_deletion::gateway_protocol(&response) {
            return Err(BotError::Unavailable);
        }
        Ok(response)
    }
    fn policy(
        &self,
        bot: &Bot,
        key: &str,
        routes: Vec<String>,
        username: Option<String>,
        enabled: bool,
    ) -> Result<Policy, BotError> {
        Ok(Policy {
            schema_version: 1,
            name: bot.request.name.clone(),
            profile: profile::snapshot(bot)?,
            provider: ProviderRequest {
                slug: bot.provider.clone(),
            },
            connection_ref: bot.request.connection_ref.clone(),
            connection_admission: bot
                .request
                .connection_ref
                .as_ref()
                .map(|_| admission(bot, enabled)),
            sources: if bot.request.connection_ref.is_some() {
                vec![]
            } else {
                vec![SourceRequest {
                    kind: "nyxid_relay",
                    issuer: self.issuer.clone(),
                    key_id: key.into(),
                    route_ids: routes,
                    platform: "telegram",
                    bot_username: username,
                    admission: if enabled {
                        bot.request.admission.clone()
                    } else {
                        BotAdmission::Scoped {
                            senders: IdentityAdmission::Deny,
                            chats: IdentityAdmission::Deny,
                            groups: GroupAdmission::Deny,
                        }
                    },
                }]
            },
            partition: json!({"version":1,"key":"conversation_and_sender"}),
            reply: reply(&bot.request.reply),
        })
    }
    pub async fn create_with_admission(
        &self,
        token: &str,
        bot: &Bot,
        secrets: &BotSecrets,
        username: Option<String>,
        admission: Option<&EffectAdmission>,
    ) -> Result<BotChannelObservation, BotError> {
        let key = route_key(bot, &bot.resources.credentials)?;
        let body = Create {
            policy: self.policy(bot, key, vec![], username, true)?,
            record_id: &bot.record_id,
            credentials: credentials(secrets),
        };
        if let Some(admission) = admission {
            admission.check(bot)?;
        }
        let response = self
            .request(
                token,
                &bot.resource_owner(),
                Method::POST,
                self.url("channels", None)?,
                Some(&body),
            )
            .await?;
        if response.status() != 201 {
            return Err(BotError::Unavailable);
        }
        let channel: Channel = read_json(response)
            .await
            .map_err(|_| BotError::Unavailable)?;
        if channel
            .definition
            .creation
            .as_ref()
            .is_none_or(|c| !c.ready)
            || !channel.provider.refused.is_empty()
        {
            return Err(BotError::Invalid(
                "gateway provider refused the requested profile".into(),
            ));
        }
        self.observation(bot, channel)
    }
    // Proof open — Prove the HTTP 404 classification and refusal order for reqwest failures and Serde response decoding.
    async fn read(&self, token: &str, bot: &Bot) -> Result<Option<Channel>, BotError> {
        let response = self
            .request::<()>(
                token,
                &bot.resource_owner(),
                Method::GET,
                self.url("channel-records", Some(&bot.record_id))?,
                None,
            )
            .await?;
        if response.status() == 404 {
            return Ok(None);
        }
        read_json(response)
            .await
            .map(Some)
            .map_err(|_| BotError::Unavailable)
    }
    // Proof open — Prove that record absence and present observations are projected exactly through the async read.
    pub async fn channel(
        &self,
        token: &str,
        bot: &Bot,
    ) -> Result<Option<BotChannelObservation>, BotError> {
        self.read(token, bot)
            .await?
            .map(|c| self.observation(bot, c))
            .transpose()
    }
    #[allow(clippy::too_many_arguments)]
    pub async fn configure_with_admission(
        &self,
        token: &str,
        bot: &Bot,
        current: &BotChannelObservation,
        keys: &BotCredentialSet,
        secrets: Option<&BotSecrets>,
        enabled: bool,
        admission: Option<&EffectAdmission>,
    ) -> Result<BotChannelObservation, BotError> {
        let channel = self.read(token, bot).await?.ok_or(BotError::Unavailable)?;
        let username = channel
            .definition
            .sources
            .first()
            .and_then(|s| s.bot_username.clone());
        let observed = self.observation(bot, channel)?;
        if observed.channel != current.channel {
            return Err(BotError::Unavailable);
        }
        let key = route_key(bot, keys)?;
        let body = Update {
            policy: self.policy(
                bot,
                key,
                bot.resources.route_id.iter().cloned().collect(),
                username,
                enabled,
            )?,
            expected_version: current.channel.version,
            credentials: secrets.map(credentials),
        };
        if let Some(admission) = admission {
            admission.check(bot)?;
        }
        let response = self
            .request(
                token,
                &bot.resource_owner(),
                Method::PUT,
                self.url("channels", Some(&current.channel.channel_id))?,
                Some(&body),
            )
            .await?;
        let channel: Channel = read_json(response)
            .await
            .map_err(|_| BotError::Unavailable)?;
        if !channel.provider.refused.is_empty() {
            return Err(BotError::Invalid(
                "gateway provider refused the requested profile".into(),
            ));
        }
        let updated = self.observation(bot, channel)?;
        if !channel_advance_allowed(ChannelAdvance {
            old_version: current.channel.version,
            observed_version: updated.channel.version,
            expected_agent_hash: keys.agent_key_hash.as_deref(),
            observed_agent_hash: &updated.agent_key_hash,
            expected_key_id: keys.route_key_id.as_deref(),
            observed_key_id: &updated.route_key_id,
            expected_route: bot.resources.route_id.as_deref(),
            observed_routes: &updated.route_ids,
        }) {
            return Err(BotError::Unavailable);
        }
        Ok(updated)
    }
    pub async fn delete_channel(
        &self,
        token: &str,
        owner: &ResourceOwner,
        channel_id: &str,
        version: u64,
    ) -> Result<Response, BotError> {
        if !super::channel_deletion::valid_channel(channel_id, version) {
            return Err(BotError::Conflict);
        }
        let mut url = self.url("channels", Some(channel_id))?;
        url.query_pairs_mut()
            .append_pair("expected_version", &version.to_string());
        self.request::<()>(token, owner, Method::DELETE, url, None)
            .await
    }
    pub async fn test(&self, token: &str, bot: &Bot) -> Result<BotTestResult, BotError> {
        let channel = bot.resources.channel.as_ref().ok_or(BotError::Conflict)?;
        let url = endpoint(
            &self.base,
            "channels",
            Some(&channel.channel_id),
            Some("test"),
        )?;
        let response = self
            .request::<()>(token, &bot.resource_owner(), Method::POST, url, None)
            .await?;
        let result: Test = read_json(response)
            .await
            .map_err(|_| BotError::Unavailable)?;
        if !level(&result.level) {
            return Err(BotError::Unavailable);
        }
        Ok(BotTestResult {
            accepted_after_ms: result.accepted_after_ms,
            first_text: result.first_text,
            level: result.level,
            tested_at: layer2_core::now_rfc3339(),
        })
    }
    // formal: blocked — Compare the encoded profile and build the two URLs for each configured origin. | serde_json and reqwest::Url | owned_channel, observed_channel_route, channel_endpoint_pair and agent_hash_tag_end choose the exact owner, retained route and matching endpoint bytes. | observed_binding::channel_observation_requires_exact_binding_owner_record_version_and_level
    fn observation(&self, bot: &Bot, channel: Channel) -> Result<BotChannelObservation, BotError> {
        let def = channel.definition;
        if !owned_channel(
            owner_for_channel(&bot.resource_owner()),
            &bot.record_id,
            bot.owner.as_str(),
            &bot.provider,
            bot.request.connection_ref.as_deref(),
            ChannelReadback {
                definition: ChannelIdentity {
                    record_id: &def.record_id,
                    owner: &def.owner.subject,
                    owner_kind: &def.owner.kind,
                    provider: &channel.provider.slug,
                    connection_ref: def.connection_ref.as_deref(),
                },
                record_id: &channel.record_id,
                channel_id: &channel.channel_id,
                version: channel.version,
                relay_count: def.sources.len(),
                level: &channel.provider.level,
            },
        ) || def.profile != profile::snapshot(bot)?
        {
            return Err(BotError::Unavailable);
        }
        let connection = bot.request.connection_ref.as_deref();
        let route = match def.sources.into_iter().next() {
            Some(source) => observed_channel_route(
                connection,
                &self.issuer,
                Some(ChannelRelay {
                    kind: &source.kind,
                    issuer: &source.issuer,
                    platform: &source.platform,
                    route: (source.key_id, source.route_ids),
                }),
            ),
            None => observed_channel_route(connection, &self.issuer, None),
        };
        let (route_key_id, route_ids) = match route {
            ChannelRoute::Connection => (String::new(), vec![]),
            ChannelRoute::Relay(route) => route,
            ChannelRoute::Refused => return Err(BotError::Unavailable),
        };
        let allowed = [&self.public_api, &self.public]
            .into_iter()
            .chain(self.public_api_aliases.iter())
            .any(|base| {
                let callback = endpoint(base, "callbacks", Some(&channel.channel_id), None).ok();
                let event =
                    endpoint(base, "channels", Some(&channel.channel_id), Some("events")).ok();
                channel_endpoint_pair(
                    callback.as_ref().map(Url::as_str),
                    event.as_ref().map(Url::as_str),
                    &channel.endpoints.nyxid_callback_url,
                    &channel.endpoints.custom_event_url,
                )
            });
        if !allowed {
            return Err(BotError::Unavailable);
        }
        let hash = def.secrets.agent_key_hash;
        let tag_end = agent_hash_tag_end(&hash).ok_or(BotError::Unavailable)?;
        Ok(BotChannelObservation {
            channel: BotChannel {
                channel_id: channel.channel_id,
                record_id: channel.record_id,
                version: channel.version,
                binding_id: channel.provider.binding_id,
                level: channel.provider.level,
                callback_url: channel.endpoints.nyxid_callback_url,
                event_url: channel.endpoints.custom_event_url,
            },
            agent_key_hash: hash[tag_end..].to_owned(),
            route_key_id,
            route_ids,
        })
    }
}
// formal: no decision — Borrow the typed owner and its organization subject.
fn owner_for_channel(owner: &ResourceOwner) -> ChannelOwner<'_> {
    match owner {
        ResourceOwner::Person { .. } => ChannelOwner::Person,
        ResourceOwner::Organization { subject } => ChannelOwner::Organization(subject.as_str()),
    }
}

fn credentials(secrets: &BotSecrets) -> Credentials<'_> {
    Credentials {
        agent_key: secrets.agent.expose(),
        channel_key: secrets.route.as_ref().map(|value| value.expose()),
    }
}
// Proof open — Project the legacy Bot connection and retained credential fields into the exact route credential decision.
fn route_key<'a>(bot: &Bot, keys: &'a BotCredentialSet) -> Result<&'a str, BotError> {
    match select_route_credential(
        bot.request.connection_ref.is_some(),
        keys.route_key_id.as_deref(),
        keys.route_key_hash.is_some(),
    ) {
        RouteCredential::Connection => Ok(""),
        RouteCredential::Retained(key) => Ok(key),
        RouteCredential::Conflict => Err(BotError::Conflict),
        RouteCredential::Missing => Err(BotError::Unavailable),
    }
}
// Proof open — Prove the exact encoded v1 segments and dot-segment refusal around reqwest URL construction.
fn endpoint(
    base: &Url,
    collection: &str,
    id: Option<&str>,
    suffix: Option<&str>,
) -> Result<Url, BotError> {
    let mut url = base.clone();
    {
        let mut path = url.path_segments_mut().map_err(|_| BotError::Unavailable)?;
        path.pop_if_empty().push("v1").push(collection);
        if let Some(id) = id {
            if !endpoint_segment_allowed(id) {
                return Err(BotError::Unavailable);
            }
            path.push(id);
        }
        if let Some(suffix) = suffix {
            path.push(suffix);
        }
    }
    Ok(url)
}

fn admission(bot: &Bot, enabled: bool) -> BotAdmission {
    if enabled {
        bot.request.admission.clone()
    } else {
        BotAdmission::Scoped {
            senders: IdentityAdmission::Deny,
            chats: IdentityAdmission::Deny,
            groups: GroupAdmission::Deny,
        }
    }
}
