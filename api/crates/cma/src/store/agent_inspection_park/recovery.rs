//! The database operator may requeue one observed park after a receiver repair.
//! A numbered park names its operation lease; a retained park names its conversation.
use cma_core_store::CoreStore;

const UNAVAILABLE: &str = "Agent inspection park recovery unavailable";

pub(crate) async fn command(
    arguments: &[String],
) -> Option<Result<serde_json::Value, &'static str>> {
    let operation = arguments.first()?.as_str();
    let (agent, retry) = match (operation, arguments) {
        ("--show-agent-inspection-park", [_, agent]) => (agent, None),
        ("--retry-agent-inspection", [_, agent, park]) => (agent, Some(park.as_str())),
        ("--show-agent-inspection-park", _) => {
            return Some(Err("usage: cma --show-agent-inspection-park AGENT"))
        }
        ("--retry-agent-inspection", _) => {
            return Some(Err("usage: cma --retry-agent-inspection AGENT PARK_ID"))
        }
        _ => return None,
    };
    Some(run(agent, retry).await)
}

async fn run(agent: &str, retry: Option<&str>) -> Result<serde_json::Value, &'static str> {
    if agent.is_empty()
        || agent.len() > 256
        || agent.chars().any(char::is_control)
        || retry.is_some_and(|park| uuid::Uuid::parse_str(park).is_err())
    {
        return Err("invalid Agent or inspection park identity");
    }
    let uri = std::env::var("CHRONO_MONGODB_URI").map_err(|_| UNAVAILABLE)?;
    let name = std::env::var("CHRONO_MONGODB_DATABASE").map_err(|_| UNAVAILABLE)?;
    let mode = std::env::var("CHRONO_MONGODB_AUTHORITY_MODE").ok();
    let authority = cma_service_auth::mongodb_authority::MongoAuthorityMode::parse(mode.as_deref())
        .map_err(|_| UNAVAILABLE)?;
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        let client = mongodb::Client::with_uri_str(uri)
            .await
            .map_err(|_| UNAVAILABLE)?;
        let database = client.database(&name);
        crate::store::isolation::verify_with_authority(&database, authority)
            .await
            .map_err(|_| UNAVAILABLE)?;
        let store = CoreStore::new(database);
        match retry {
            Some(park_id) => {
                let requeued = store
                    .requeue_inspection_park(agent, park_id)
                    .await
                    .map_err(|_| UNAVAILABLE)?;
                Ok(serde_json::json!({"requeued": requeued}))
            }
            None => {
                let park = store
                    .inspection_park_review(agent)
                    .await
                    .map_err(|_| UNAVAILABLE)?;
                serde_json::to_value(park).map_err(|_| UNAVAILABLE)
            }
        }
    })
    .await
    .map_err(|_| UNAVAILABLE)?
}
