//! Owner-only channel metadata and bounded route mutations.
use super::EffectAdmission;
use crate::rules::{
    provider_observation::{
        active_route, matches_bot, matches_route, route_deletion_plan, route_key_update,
        ActiveRoute, RouteKeyUpdate,
    },
    transport::inventory_complete,
};
use cma_auth::auth::{keys::valid_provider_key_id, provider_http::read_json};
use layer2_core::bots::{Bot, BotError};
use reqwest::{Client, Method};
use serde::de::DeserializeOwned;
use serde_json::{json, Value};
use wire::{ChannelBotWire, RouteWire, Routes};

mod wire;

pub use crate::rules::provider_observation::{has_active_route, ChannelBot, Route};

pub struct NyxidClient {
    pub http: Client,
    pub base: String,
}
impl NyxidClient {
    pub async fn json<T: DeserializeOwned>(
        &self,
        token: &str,
        method: Method,
        path: &str,
        body: Option<Value>,
    ) -> Result<T, BotError> {
        let request = self
            .http
            .request(method, format!("{}{}", self.base, path))
            .bearer_auth(token);
        let request = if let Some(body) = body {
            request.json(&body)
        } else {
            request
        };
        read_json(request.send().await.map_err(|_| BotError::Unavailable)?)
            .await
            .map_err(|_| BotError::Unavailable)
    }
    // Proof open — Prove the identifier preprocessing and exact GET path before reqwest and Serde supply the decoded Bot to the typed ownership check.
    pub async fn bot(&self, token: &str, bot: &Bot) -> Result<ChannelBot, BotError> {
        identifier(&bot.request.external_bot_id)?;
        let result: ChannelBotWire = self
            .json(
                token,
                Method::GET,
                &format!("/api/v1/channel-bots/{}", bot.request.external_bot_id),
                None,
            )
            .await?;
        let result = result.into_observation();
        if !matches_bot(&result, &bot.request.external_bot_id, bot.owner.as_str()) {
            return Err(BotError::Forbidden);
        }
        Ok(result)
    }
    // Proof open — Prove that the unscoped request supplies the correct path and preserves the decoded inventory result and refusals.
    pub async fn routes(&self, token: &str) -> Result<Vec<Route>, BotError> {
        self.routes_at(token, "/api/v1/channel-conversations").await
    }
    pub async fn routes_for_bot(&self, token: &str, bot: &Bot) -> Result<Vec<Route>, BotError> {
        let path = match bot.resource_owner() {
            layer2_core::resource_access::ResourceOwner::Organization { subject } => {
                identifier(subject.as_str())?;
                format!("/api/v1/channel-conversations?org_id={subject}")
            }
            _ => "/api/v1/channel-conversations".into(),
        };
        self.routes_at(token, &path).await
    }
    // Proof open — Prove the path and inventory field projection through reqwest and Serde and the order of identifier, uniqueness and count checks.
    async fn routes_at(&self, token: &str, path: &str) -> Result<Vec<Route>, BotError> {
        let result: Routes = self.json(token, Method::GET, path, None).await?;
        complete(
            result.total,
            result.conversations.iter().map(|r| r.id.as_str()),
        )?;
        Ok(result
            .conversations
            .into_iter()
            .map(RouteWire::into_observation)
            .collect())
    }
    // Proof open — The active-route veto is proved. The reqwest and Serde wrapper
    // still needs the inventory, lease, request payload and response correspondence.
    pub async fn create_route(
        &self,
        token: &str,
        bot: &Bot,
        key: &str,
        admission: Option<&EffectAdmission>,
    ) -> Result<String, BotError> {
        // No route owned by another integration may be silently overridden.
        if has_active_route(
            &self.routes_for_bot(token, bot).await?,
            &bot.request.external_bot_id,
        ) {
            return Err(BotError::Invalid(
                "the selected external bot already has an active route".into(),
            ));
        }
        if let Some(admission) = admission {
            admission.check(bot)?;
        }
        let mut body = json!({
            "channel_bot_id":bot.request.external_bot_id,"agent_api_key_id":key,"default_agent":true,"platform_conversation_id":"*"
        });
        if let layer2_core::resource_access::ResourceOwner::Organization { subject } =
            bot.resource_owner()
        {
            body["target_org_id"] = subject.as_str().into();
        }
        let route: RouteWire = self
            .json(
                token,
                Method::POST,
                "/api/v1/channel-conversations",
                Some(body),
            )
            .await?;
        let route = route.into_observation();
        route.require(bot, &[key.to_owned()])?;
        Ok(route.id)
    }
    // Proof open — The selected route's custody decision is proved. The reqwest and Serde
    // wrapper still needs exact inventory, lease, payload and decoded result correspondence.
    pub async fn set_route_key(
        &self,
        token: &str,
        bot: &Bot,
        route: &str,
        key: &str,
        owned: &[String],
        admission: Option<&EffectAdmission>,
    ) -> Result<(), BotError> {
        identifier(route)?;
        let routes = self.routes_for_bot(token, bot).await?;
        // Inventory decoding already validated the selected row's identifier.
        match route_key_update(&routes, route, &bot.request.external_bot_id, owned) {
            RouteKeyUpdate::Missing => return Err(BotError::Unavailable),
            RouteKeyUpdate::Conflict => {
                return Err(BotError::Invalid(
                    "route ownership or routing conflicts with this bot".into(),
                ));
            }
            RouteKeyUpdate::Allowed => {}
        }
        if let Some(admission) = admission {
            admission.check(bot)?;
        }
        let updated: RouteWire = self
            .json(
                token,
                Method::PUT,
                &format!("/api/v1/channel-conversations/{route}"),
                Some(json!({"agent_api_key_id":key})),
            )
            .await?;
        updated.into_observation().require(bot, &[key.to_owned()])
    }
    pub async fn active_route_key(
        &self,
        token: &str,
        bot: &Bot,
        owned: &[String],
    ) -> Result<Option<String>, BotError> {
        let expected = bot
            .resources
            .route_id
            .as_deref()
            .ok_or(BotError::Unavailable)?;
        identifier(expected)?;
        // The complete inventory read has already validated every route ID.
        let mut routes = self.routes_for_bot(token, bot).await?;
        match active_route(&routes, expected, &bot.request.external_bot_id, owned) {
            ActiveRoute::Retained(index) => Ok(Some(routes.swap_remove(index).agent_api_key_id)),
            ActiveRoute::Absent => Ok(None),
            ActiveRoute::Foreign => Err(BotError::Forbidden),
            ActiveRoute::Invalid => Err(BotError::Invalid(
                "route ownership or routing conflicts with this bot".into(),
            )),
            ActiveRoute::Inactive => Err(BotError::Unavailable),
        }
    }
    // Proof open — The verified plan precedes all DELETEs. Verify inventory and lease observations and the exact async request sequence.
    pub async fn delete_routes(
        &self,
        token: &str,
        bot: &Bot,
        keys: &[String],
        admission: Option<&EffectAdmission>,
    ) -> Result<(), BotError> {
        let routes = self.routes_for_bot(token, bot).await?;
        let selected = route_deletion_plan(&routes, &bot.request.external_bot_id, keys)
            .ok_or_else(|| {
                BotError::Invalid("route ownership or routing conflicts with this bot".into())
            })?;
        for index in selected {
            if let Some(admission) = admission {
                admission.check(bot)?;
            }
            let route = &routes[index];
            self.delete(
                token,
                &format!("/api/v1/channel-conversations/{}", route.id),
            )
            .await?;
        }
        Ok(())
    }
    pub async fn delete(&self, token: &str, path: &str) -> Result<(), BotError> {
        let response = self
            .http
            .delete(format!("{}{}", self.base, path))
            .bearer_auth(token)
            .send()
            .await
            .map_err(|_| BotError::Unavailable)?;
        if response.status().is_success() || response.status() == 404 {
            Ok(())
        } else {
            Err(BotError::Unavailable)
        }
    }
}
impl Route {
    // Proof open — Prove the identifier refusal that precedes the typed Bot and held-key check, and its mapping to the legacy Bot error.
    pub fn require(&self, bot: &Bot, keys: &[String]) -> Result<(), BotError> {
        identifier(&self.id)?;
        if !matches_route(self, &bot.request.external_bot_id, keys) {
            return Err(BotError::Invalid(
                "route ownership or routing conflicts with this bot".into(),
            ));
        }
        Ok(())
    }
}
pub(super) fn identifier(value: &str) -> Result<(), BotError> {
    if valid_provider_key_id(value) && value != "." && value != ".." {
        Ok(())
    } else {
        Err(BotError::Unavailable)
    }
}
// Proof open — Prove the checked order of identifier validity and uniqueness through the iterator and BTreeSet before the verified count check.
pub(super) fn complete<'a>(total: u64, ids: impl Iterator<Item = &'a str>) -> Result<(), BotError> {
    let mut seen = std::collections::BTreeSet::new();
    for id in ids {
        identifier(id)?;
        if !seen.insert(id) {
            return Err(BotError::Unavailable);
        }
    }
    if !inventory_complete(total, seen.len()) {
        Err(BotError::Unavailable)
    } else {
        Ok(())
    }
}
