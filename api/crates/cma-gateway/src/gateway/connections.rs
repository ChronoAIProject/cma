//! Generic gateway-owned connection creation. Platform credentials never enter CMA.
use crate::rules::{
    connection_receipts::{
        another_connection_page, connection_census, connection_ready, connection_receipt,
        connection_validation, ConnectionIssue, SetupUrl, TargetUrl,
    },
    provider_inventory::insert_inventory_id,
    target_text::connection_reference,
    transport::{connection_response, ConnectionResponse},
};
use layer2_core::{bots::BotError, resource_access::ResourceOwner};
use reqwest::{Client, Method, Response, Url};
use serde::Deserialize;
use serde_json::{json, Value};

#[derive(Clone)]
pub struct ChannelConnections {
    http: Client,
    base: Url,
    public: Url,
    public_api: Url,
    public_api_aliases: Vec<Url>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Connection {
    pub connection_ref: String,
    pub status: String,
    #[serde(default)]
    pub setup_url: Option<String>,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub url: Option<String>,
}

#[derive(Clone, Copy)]
enum Target<'a> {
    Collection {
        after: Option<&'a str>,
    },
    Record(&'a str),
    /// The owner's complete record census.
    Census,
}

/// The Gateway's complete count of records the owner holds, in any state.
#[derive(Deserialize)]
struct Census {
    connections: u64,
    channels: u64,
    complete: bool,
}

#[derive(Deserialize)]
struct Listing {
    items: Vec<Connection>,
    #[serde(default)]
    next_after: Option<String>,
}

impl ChannelConnections {
    pub fn new(http: Client, base: &str, public: &str) -> Result<Self, String> {
        Ok(Self {
            http,
            base: Url::parse(base).map_err(|_| "invalid gateway origin")?,
            public: Url::parse(public).map_err(|_| "invalid gateway public origin")?,
            public_api: Url::parse(public).map_err(|_| "invalid gateway public origin")?,
            public_api_aliases: vec![],
        })
    }

    pub fn with_public_api(mut self, base: &str) -> Result<Self, String> {
        self.public_api = Url::parse(base).map_err(|_| "invalid gateway public API base")?;
        Ok(self)
    }

    pub fn with_public_api_aliases(mut self, aliases: &[String]) -> Result<Self, String> {
        self.public_api_aliases = aliases
            .iter()
            .map(|base| Url::parse(base).map_err(|_| "invalid gateway public API alias".to_owned()))
            .collect::<Result<_, _>>()?;
        Ok(self)
    }

    async fn send(
        &self,
        token: &str,
        owner: &ResourceOwner,
        method: Method,
        target: Target<'_>,
        body: Option<Value>,
        agent_credential: Option<&str>,
    ) -> Result<Response, BotError> {
        let mut url = self.base.clone();
        let mut path = url.path_segments_mut().map_err(|_| BotError::Unavailable)?;
        let resource = match target {
            Target::Census => "channel-connection-census",
            Target::Collection { .. } | Target::Record(_) => "channel-connections",
        };
        path.pop_if_empty().extend(["v1", resource]);
        if let Target::Record(id) = target {
            reference(id)?;
            path.push(id);
        }
        drop(path);
        if let Target::Collection { after: Some(after) } = target {
            reference(after)?;
            url.query_pairs_mut().append_pair("after", after);
        }
        let mut request = self.http.request(method, url).bearer_auth(token);
        if let ResourceOwner::Organization { subject } = owner {
            request = request.header("X-CMAEG-Owner", subject.as_str());
        }
        if let Some(credential) = agent_credential {
            request = request.header(
                "X-CMAEG-Agent-Authorization",
                format!("Bearer {credential}"),
            );
        }
        if let Some(body) = body {
            request = request.json(&body);
        }
        request.send().await.map_err(|_| BotError::Unavailable)
    }

    // Proof open — Verify the reqwest status and header observations and preserve the Serde decoder result after the proved response decision.
    async fn request(
        &self,
        token: &str,
        owner: &ResourceOwner,
        method: Method,
        target: Target<'_>,
        body: Option<Value>,
        agent_credential: Option<&str>,
    ) -> Result<Value, BotError> {
        let response = self
            .send(token, owner, method, target, body, agent_credential)
            .await?;
        let status = response.status();
        let protocol = status.is_success() && super::channel_deletion::gateway_protocol(&response);
        match connection_response(status.as_u16(), protocol) {
            ConnectionResponse::Forbidden => Err(BotError::Forbidden),
            ConnectionResponse::Missing => Err(BotError::NotFound),
            ConnectionResponse::Unsupported => Err(BotError::Unavailable),
            ConnectionResponse::Empty => Ok(Value::Null),
            ConnectionResponse::Conflict => Err(BotError::Conflict),
            ConnectionResponse::Decode => cma_auth::provider::provider_http::read_json(response)
                .await
                .map_err(|_| BotError::Unavailable),
        }
    }

    /// The owner's connection and channel records in any state. Only a
    /// complete census counts; an older Gateway without it is unavailable.
    pub async fn census(&self, token: &str, owner: &ResourceOwner) -> Result<(u64, u64), BotError> {
        let census: Census = serde_json::from_value(
            self.request(token, owner, Method::GET, Target::Census, None, None)
                .await?,
        )
        .map_err(|_| BotError::Unavailable)?;
        connection_census(census.complete, census.connections, census.channels)
            .ok_or(BotError::Unavailable)
    }

    pub async fn list(
        &self,
        token: &str,
        owner: &ResourceOwner,
    ) -> Result<Vec<Connection>, BotError> {
        let mut seen = std::collections::HashSet::new();
        let mut cursors = std::collections::HashSet::new();
        let mut after = None;
        let mut ready = Vec::new();
        let mut fetched = 0;
        while another_connection_page(fetched) {
            fetched += 1;
            let page: Listing = serde_json::from_value(
                self.request(
                    token,
                    owner,
                    Method::GET,
                    Target::Collection {
                        after: after.as_deref(),
                    },
                    None,
                    None,
                )
                .await?,
            )
            .map_err(|_| BotError::Unavailable)?;
            if !crate::rules::transport::connection_inventory_fits(seen.len(), page.items.len()) {
                return Err(BotError::Unavailable);
            }
            for item in page.items {
                self.validate(&item)?;
                if !insert_inventory_id(&mut seen, item.connection_ref.clone()) {
                    return Err(BotError::Unavailable);
                }
                if connection_ready(&item.status) {
                    ready.push(item);
                }
            }
            let Some(next) = page.next_after else {
                return Ok(ready);
            };
            reference(&next)?;
            if !insert_inventory_id(&mut cursors, next.clone()) {
                return Err(BotError::Unavailable);
            }
            // A gateway page may contain only opaque lock records and expose
            // zero connections. Its cursor still advances the complete scan.
            after = Some(next);
        }
        Err(BotError::Unavailable)
    }

    pub async fn create(
        &self,
        token: &str,
        owner: &ResourceOwner,
        record_id: &str,
        event_ref: &str,
        agent_credential: &str,
        suggested_name: Option<&str>,
    ) -> Result<Connection, BotError> {
        let id = uuid::Uuid::parse_str(record_id).map_err(|_| BotError::Conflict)?;
        if id.get_version_num() != 4 {
            return Err(BotError::Conflict);
        }
        let value = self.request(token, owner, Method::POST, Target::Collection { after: None },
            Some(json!({"record_id": record_id, "event_ref": event_ref, "suggested_name": suggested_name})),
            Some(agent_credential)).await?;
        let connection = serde_json::from_value(value).map_err(|_| BotError::Unavailable)?;
        self.validate(&connection)?;
        connection_receipt(record_id, &connection.connection_ref, BotError::Forbidden)?;
        Ok(connection)
    }

    pub async fn get(
        &self,
        token: &str,
        owner: &ResourceOwner,
        id: &str,
    ) -> Result<Connection, BotError> {
        let connection: Connection = serde_json::from_value(
            self.request(token, owner, Method::GET, Target::Record(id), None, None)
                .await?,
        )
        .map_err(|_| BotError::Unavailable)?;
        self.validate(&connection)?;
        connection_receipt(id, &connection.connection_ref, BotError::Forbidden)?;
        Ok(connection)
    }

    pub async fn cancel(
        &self,
        token: &str,
        owner: &ResourceOwner,
        id: &str,
    ) -> Result<(), BotError> {
        let response = self.delete_connection(token, owner, id).await?;
        super::channel_deletion::interactive_delete(&response)
    }

    // formal: no decision — Forward connection identity and ownership to the delete transport.
    pub async fn delete_connection(
        &self,
        token: &str,
        owner: &ResourceOwner,
        id: &str,
    ) -> Result<Response, BotError> {
        self.send(token, owner, Method::DELETE, Target::Record(id), None, None)
            .await
    }

    // formal: core — Select the first invalid connection field and retain its public refusal. | reqwest Url parsing | Supply the actual optional parse results, original URL fields and all configured prefixes to the whole receipt rule. | rules::connection_receipts::connection_validation
    fn validate(&self, connection: &Connection) -> Result<(), BotError> {
        let setup_url = connection
            .setup_url
            .as_deref()
            .map(|value| (value, Url::parse(value)));
        let prefixes: Vec<_> = setup_url
            .iter()
            .filter(|(_, result)| result.is_ok())
            .flat_map(|_| {
                [&self.public_api, &self.public]
                    .into_iter()
                    .chain(&self.public_api_aliases)
            })
            .map(|base| format!("{}/connect/start/", base.as_str().trim_end_matches('/')))
            .collect();
        let setup = setup_url.as_ref().map(|(original, parsed)| {
            parsed.as_ref().map_err(|_| ()).map(|url| SetupUrl {
                original,
                canonical: url.as_str(),
                prefixes: &prefixes,
                username: url.username(),
                has_password: url.password().is_some(),
                has_query: url.query().is_some(),
                has_fragment: url.fragment().is_some(),
            })
        });
        let target_url = connection.url.as_deref().map(Url::parse);
        let target = target_url.as_ref().map(|parsed| {
            parsed.as_ref().map_err(|_| ()).map(|url| TargetUrl {
                scheme: url.scheme(),
                username: url.username(),
                has_password: url.password().is_some(),
            })
        });
        connection_validation(
            &connection.connection_ref,
            &connection.status,
            connection.label.as_deref(),
            setup,
            target,
        )
        .map_err(|reason| match reason {
            ConnectionIssue::Reference
            | ConnectionIssue::Text
            | ConnectionIssue::SetupParse
            | ConnectionIssue::TargetParse => BotError::Unavailable,
            ConnectionIssue::SetupPolicy | ConnectionIssue::TargetPolicy => BotError::Forbidden,
        })
    }
}

// formal: core — Supply the fixed BotError constructor to the verified reference result. | rules::target_text::connection_reference
pub fn reference(value: &str) -> Result<(), BotError> {
    connection_reference(value, BotError::Unavailable)
}

#[cfg(test)]
mod tests;
