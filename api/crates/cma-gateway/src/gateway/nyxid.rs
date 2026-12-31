//! Owner-only channel metadata and bounded route mutations.
use super::EffectAdmission;
use crate::rules::{
    provider_inventory::{
        complete_provider_inventory, provider_identifier_result, route_readback, RouteReadback,
    },
    provider_observation::{
        active_route, matches_bot, route_deletion_plan, route_key_update, ActiveRoute,
        RouteKeyUpdate,
    },
    removal_inventory::{removal_decision, InventoryOwner, RemovalDecision, RemovalInventory},
};
use cma_auth::auth::provider_http::read_json;
use layer2_core::bots::{Bot, BotError, BotRemoval, BotRemovalOutcome};
use layer2_core::resource_access::ResourceOwner;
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
    // formal: core — Use the verified route plan and send each exact admitted ID. | route_deletion_rule
    pub async fn delete_routes(
        &self,
        token: &str,
        bot: &Bot,
        keys: &[String],
        admission: Option<&EffectAdmission>,
    ) -> Result<BotRemovalOutcome, BotError> {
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
            let outcome = self
                .delete(
                    token,
                    bot,
                    BotRemoval::Route {
                        id: route.id.clone(),
                        key: route.agent_api_key_id.clone(),
                    },
                )
                .await?;
            if let BotRemovalOutcome::Pending(_) = outcome {
                return Ok(outcome);
            }
        }
        Ok(BotRemovalOutcome::Complete)
    }

    // formal: core — Read the exact retained owner and resource inventory after the provider response. | removal_result_rule
    pub async fn confirm_removal(
        &self,
        token: &str,
        bot: &Bot,
        target: &BotRemoval,
        remaining_route_keys: Option<&[String]>,
    ) -> Result<bool, BotError> {
        let id = match target {
            BotRemoval::Key { id } => return self.key_removal_confirmed(token, bot, id).await,
            BotRemoval::Route { id, .. } => id,
        };
        identifier(id)?;
        let routes = self.routes_for_bot(token, bot).await?;
        Ok(route_removal_confirmed(bot, id, &routes)
            && remaining_route_keys.is_none_or(|keys| {
                route_deletion_plan(&routes, &bot.request.external_bot_id, keys)
                    .is_some_and(|remaining| remaining.is_empty())
            }))
    }

    // formal: core — Dispatch the retained inventory request for the recorded resource. | removal_result_rule
    pub async fn retry_removal(
        &self,
        token: &str,
        bot: &Bot,
        target: &BotRemoval,
        admission: Option<&EffectAdmission>,
    ) -> Result<BotRemovalOutcome, BotError> {
        let (id, key) = match target {
            BotRemoval::Key { id } => {
                return self.retry_key_removal(token, bot, id, admission).await
            }
            BotRemoval::Route { id, key } => (id, key),
        };
        let prepared: Result<bool, BotError> = async {
            identifier(id)?;
            let routes = self.routes_for_bot(token, bot).await?;
            if route_removal_confirmed(bot, id, &routes) {
                return Ok(false);
            }
            let route = routes
                .iter()
                .find(|route| route.id == *id)
                .ok_or(BotError::Unavailable)?;
            route.require(bot, std::slice::from_ref(key))?;
            if let Some(admission) = admission {
                admission.check(bot)?;
            }
            Ok(true)
        }
        .await;
        match prepared {
            Ok(false) => Ok(BotRemovalOutcome::Complete),
            Ok(true) => self.delete(token, bot, target.clone()).await,
            Err(_) => Ok(BotRemovalOutcome::Pending(target.clone())),
        }
    }

    // formal: core — Send to the exact provider object and classify the returned status. | removal_result_rule
    pub(super) async fn delete(
        &self,
        token: &str,
        bot: &Bot,
        target: BotRemoval,
    ) -> Result<BotRemovalOutcome, BotError> {
        let (id, path) = match &target {
            BotRemoval::Key { id } => (id, format!("/api/v1/api-keys/{id}")),
            BotRemoval::Route { id, .. } => (id, format!("/api/v1/channel-conversations/{id}")),
        };
        let response = self
            .http
            .delete(format!("{}{}", self.base, path))
            .bearer_auth(token)
            .send()
            .await
            .map_err(|_| BotError::Unavailable)?;
        let owner = bot.resource_owner();
        match removal_decision(
            Some(response.status().as_u16()),
            inventory_owner(&owner),
            id,
            None,
        ) {
            RemovalDecision::Complete => Ok(BotRemovalOutcome::Complete),
            RemovalDecision::Pending => Ok(BotRemovalOutcome::Pending(target)),
            RemovalDecision::Unanswered => Err(BotError::Unavailable),
        }
    }
}
// formal: no decision — Carry the owner type and subject into the inventory input.
pub(super) fn inventory_owner(owner: &ResourceOwner) -> InventoryOwner<'_> {
    match owner {
        ResourceOwner::Person { subject } => InventoryOwner::Person(subject.as_str()),
        ResourceOwner::Organization { subject } => InventoryOwner::Organization(subject.as_str()),
    }
}

// formal: core — Project the complete route inventory to the exact owner and IDs. | removal_result_rule
fn route_removal_confirmed(bot: &Bot, id: &str, routes: &[Route]) -> bool {
    let owner = bot.resource_owner();
    let ids: Vec<_> = routes.iter().map(|route| route.id.as_str()).collect();
    matches!(
        removal_decision(
            None,
            inventory_owner(&owner),
            id,
            Some(RemovalInventory {
                owner: inventory_owner(&owner),
                total: ids.len() as u64,
                ids: &ids,
            }),
        ),
        RemovalDecision::Complete
    )
}

impl Route {
    // Proof open — The legacy Bot model and its error type adapt the checked route observation.
    pub fn require(&self, bot: &Bot, keys: &[String]) -> Result<(), BotError> {
        match route_readback(self, &bot.request.external_bot_id, keys) {
            RouteReadback::Accepted => Ok(()),
            RouteReadback::InvalidId => Err(BotError::Unavailable),
            RouteReadback::CustodyMismatch => Err(BotError::Invalid(
                "route ownership or routing conflicts with this bot".into(),
            )),
        }
    }
}

// Proof open — Supply the legacy BotError variant to the verified result constructor.
pub(super) fn identifier(value: &str) -> Result<(), BotError> {
    provider_identifier_result(value, BotError::Unavailable)
}

// Proof open — Verify the iterator-to-slice correspondence and the legacy error mapping.
pub(super) fn complete<'a>(total: u64, ids: impl Iterator<Item = &'a str>) -> Result<(), BotError> {
    if complete_provider_inventory(total, &ids.collect::<Vec<_>>()) {
        Ok(())
    } else {
        Err(BotError::Unavailable)
    }
}
