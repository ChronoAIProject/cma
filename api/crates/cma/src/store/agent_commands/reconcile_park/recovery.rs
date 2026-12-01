//! Database-operator inspection and exact retry after repair.
use super::*;
use crate::config::effective::operator;
use crate::store::{
    agents::read_agent,
    durability::majority_collection,
    sandbox_mongo::{commit_transaction, start_transaction, CommitOutcome, AGENTS, AGENT_COMMANDS},
    transaction_terminal::GuardedTerminal as _,
};
use mongodb::{Client, Database};

const UNAVAILABLE: &str = "command reconciliation park recovery unavailable";

pub(crate) async fn command(args: &[String]) -> Option<Result<serde_json::Value, &'static str>> {
    let (id, retry) = match (args.first()?.as_str(), args) {
        ("--show-command-reconciliation-park", [_, id]) => (id, None),
        ("--retry-command-reconciliation", [_, id, token]) => (id, Some(token.as_str())),
        ("--show-command-reconciliation-park", _) => {
            return Some(Err("usage: cma --show-command-reconciliation-park COMMAND"))
        }
        ("--retry-command-reconciliation", _) => {
            return Some(Err(
                "usage: cma --retry-command-reconciliation COMMAND TOKEN",
            ))
        }
        _ => return None,
    };
    if id.is_empty()
        || id.len() > 256
        || id.chars().any(char::is_control)
        || retry.is_some_and(|token| {
            token.len() != 64 || !token.bytes().all(|byte| byte.is_ascii_hexdigit())
        })
    {
        return Some(Err("invalid command reconciliation identity"));
    }
    Some(
        tokio::time::timeout(std::time::Duration::from_secs(10), connect(id, retry))
            .await
            .unwrap_or(Err(UNAVAILABLE)),
    )
}

async fn connect(id: &str, retry: Option<&str>) -> Result<serde_json::Value, &'static str> {
    let uri = operator::read(&operator::CHRONO_MONGODB_URI).map_err(|_| UNAVAILABLE)?;
    let name = operator::read(&operator::CHRONO_MONGODB_DATABASE).map_err(|_| UNAVAILABLE)?;
    let mode = operator::read(&operator::CHRONO_MONGODB_AUTHORITY_MODE).ok();
    let authority = cma_service_auth::mongodb_authority::MongoAuthorityMode::parse(mode.as_deref())
        .map_err(|_| UNAVAILABLE)?;
    let client = Client::with_uri_str(uri).await.map_err(|_| UNAVAILABLE)?;
    let database = client.database(&name);
    crate::store::isolation::verify_with_authority(&database, authority)
        .await
        .map_err(|_| UNAVAILABLE)?;
    run(&client, &database, id, retry).await
}

pub(in crate::store) async fn run(
    client: &Client,
    database: &Database,
    id: &str,
    retry: Option<&str>,
) -> Result<serde_json::Value, &'static str> {
    let commands = majority_collection(database, AGENT_COMMANDS);
    let agents = majority_collection(database, AGENTS);
    let mut session = client.start_session().await.map_err(|_| UNAVAILABLE)?;
    start_transaction(&mut session)
        .await
        .map_err(|_| UNAVAILABLE)?;
    let result = inspect(&commands, &agents, id, retry, &mut session).await;
    if result.is_err() || retry.is_none() {
        session.abort_guarded().await.map_err(|_| UNAVAILABLE)?;
        return result;
    }
    match commit_transaction(&mut session).await {
        CommitOutcome::Committed => result,
        _ => Err(UNAVAILABLE),
    }
}

async fn inspect(
    commands: &Collection<Document>,
    agents: &Collection<Document>,
    id: &str,
    retry: Option<&str>,
    session: &mut ClientSession,
) -> Result<serde_json::Value, &'static str> {
    let filter = doc! {"_id": id, "$expr": active()};
    let Some(row) = commands
        .find_one(filter)
        .session(&mut *session)
        .await
        .map_err(|_| UNAVAILABLE)?
    else {
        return Ok(if retry.is_some() {
            serde_json::json!({"requeued": false})
        } else {
            serde_json::Value::Null
        });
    };
    let marker = row.get_document(FIELD).map_err(|_| UNAVAILABLE)?;
    let mut receipt = serde_json::json!({
        "park_id": marker.get_str("id").map_err(|_| UNAVAILABLE)?,
        "reason": marker.get_str("reason").map_err(|_| UNAVAILABLE)?,
        "parked": marker.get_bool("parked").map_err(|_| UNAVAILABLE)?,
    });
    let park = marker.get_bool("parked").map_err(|_| UNAVAILABLE)?;
    if !park {
        return Ok(if retry.is_some() {
            serde_json::json!({"requeued": false})
        } else {
            receipt
        });
    }
    let command = super::super::records::read(&row).map_err(|_| UNAVAILABLE)?;
    let agent_row = agents
        .find_one(doc! {"_id": command.receipt.envelope.agent_id.as_str()})
        .session(&mut *session)
        .await
        .map_err(|_| UNAVAILABLE)?
        .ok_or("command reconciliation Agent missing")?;
    let agent = read_agent(&agent_row).map_err(|_| UNAVAILABLE)?;
    let identity = serde_json::to_vec(&(
        marker.get_str("id").map_err(|_| UNAVAILABLE)?,
        &command.receipt.envelope.command_id,
        command.revision,
        &command.work.dispatch,
        &agent.id,
        agent.revision,
        agent.conversation.runtime_generation,
    ))
    .map_err(|_| UNAVAILABLE)?;
    let token = format!("{:x}", Sha256::digest(identity));
    let Some(retry) = retry else {
        receipt["retry_token"] = token.into();
        return Ok(receipt);
    };
    if token != retry {
        return Ok(serde_json::json!({"requeued": false}));
    }
    // A concurrent Agent generation change, command settlement, or second retry
    // must conflict with this snapshot before it can consume the token.
    fence_dependency(agents, &agent_row, &mut *session)
        .await
        .map_err(|_| UNAVAILABLE)?;
    let result = commands
        .update_one(
            exact(&row).map_err(|_| UNAVAILABLE)?,
            doc! {"$unset": {FIELD: ""}},
        )
        .session(session)
        .await
        .map_err(|_| UNAVAILABLE)?;
    Ok(serde_json::json!({"requeued": result.modified_count == 1}))
}
