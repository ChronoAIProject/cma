//! Database-operator inspection and exact retry after repair.
use super::*;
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
    let uri = std::env::var("CHRONO_MONGODB_URI").map_err(|_| UNAVAILABLE)?;
    let name = std::env::var("CHRONO_MONGODB_DATABASE").map_err(|_| UNAVAILABLE)?;
    let mode = std::env::var("CHRONO_MONGODB_AUTHORITY_MODE").ok();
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
    let without_authority = || {
        if retry.is_some() {
            serde_json::json!({"requeued": false})
        } else {
            receipt.clone()
        }
    };
    if !marker.get_bool("parked").map_err(|_| UNAVAILABLE)? {
        return Ok(without_authority());
    }
    let Ok(command) = super::super::records::read(&row) else {
        return Ok(without_authority());
    };
    if command.status.is_terminal()
        || super::super::targeted_control::validate_retained_cancel(&row, &command).is_err()
    {
        return Ok(without_authority());
    }
    let Some(agent_row) = agents
        .find_one(doc! {"_id": command.receipt.envelope.agent_id.as_str()})
        .session(&mut *session)
        .await
        .map_err(|_| UNAVAILABLE)?
    else {
        return Ok(without_authority());
    };
    let Ok(agent) = read_agent(&agent_row) else {
        return Ok(without_authority());
    };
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
    let update = if let Some(original) = stop_response_recheck(&row) {
        doc! {"$set": {
            format!("{FIELD}.{STOP_RESPONSE_RECHECK}"): original.code(),
            format!("{FIELD}.parked"): false,
            format!("{FIELD}.retry_after"): Bson::Null,
        }}
    } else {
        doc! {"$unset": {FIELD: ""}}
    };
    let result = commands
        .update_one(exact(&row).map_err(|_| UNAVAILABLE)?, update)
        .session(session)
        .await
        .map_err(|_| UNAVAILABLE)?;
    Ok(serde_json::json!({"requeued": result.modified_count == 1}))
}

#[cfg(test)]
pub(in crate::store) async fn assert_stale_predecessor_park_is_fenced(
    store: &MongoSandboxStore,
    predecessor: &Document,
) {
    use crate::store::sandbox_mongo::start_transaction;

    let mut session = store.client.start_session().await.unwrap();
    start_transaction(&mut session).await.unwrap();
    assert!(matches!(
        block(
            store,
            predecessor,
            Reason::MissingEvidence,
            None,
            None,
            &mut session
        )
        .await,
        Err(ApplyError::Domain(CommandLedgerError::Conflict))
    ));
    session.abort_transaction().await.unwrap();
}

#[cfg(test)]
pub(in crate::store) async fn assert_park_refuses_release(
    client: &Client,
    database: &Database,
    id: &str,
    marker: &Document,
) {
    let inspected = run(client, database, id, None).await.unwrap();
    assert_eq!(inspected["park_id"], marker.get_str("id").unwrap());
    assert_eq!(inspected["reason"], marker.get_str("reason").unwrap());
    assert_eq!(inspected["parked"], marker.get_bool("parked").unwrap());
    assert!(inspected.get("retry_token").is_none());
    let retry = run(client, database, id, Some(&"0".repeat(64)))
        .await
        .unwrap();
    assert_eq!(retry["requeued"], false);
}

#[cfg(test)]
pub(in crate::store) async fn assert_park_retains_cancel_requirement(
    store: &MongoSandboxStore,
    client: &Client,
    database: &Database,
    pending: &layer2_core::sandbox::agent_io::AdmittedAgentCommand,
) {
    use cma_core_store::agent_command_store::AgentCommandStore;
    use cma_core_store::agent_command_worker_store::AgentCommandWorkerStore;

    let id = &pending.receipt.envelope.command_id;
    let filter = doc! {"_id": id.as_str()};
    let read = async || {
        store
            .agent_commands
            .find_one(filter.clone())
            .await
            .unwrap()
            .unwrap()
    };
    let patch = async |update| {
        store
            .agent_commands
            .update_one(filter.clone(), update)
            .await
            .unwrap()
    };
    let checked = read().await;
    let marker = checked.get_document(FIELD).unwrap();
    assert!(marker.get_bool(STOP_RESPONSE_FAILURE_CHECKED).unwrap());
    let authority = checked.get_document("turn_cancel").unwrap();
    let inspection = run(client, database, id.as_str(), None).await.unwrap();
    let token = inspection["retry_token"].as_str().unwrap();
    let mut unchecked = marker.clone();
    unchecked.remove(STOP_RESPONSE_FAILURE_CHECKED);
    let mut carried = marker.clone();
    carried.insert(STOP_RESPONSE_RECHECK, marker.get_str("reason").unwrap());
    carried.insert("reason", Reason::InvalidEvidence.code());
    let reject_missing = async || {
        assert_eq!(
            store.get_command(id).await,
            Err(CommandLedgerError::Corrupt)
        );
        assert_eq!(
            store.get_command_for_read(id).await,
            Err(CommandLedgerError::Corrupt)
        );
        assert_eq!(
            store.reconcile_command(id).await,
            Err(CommandLedgerError::Corrupt)
        );
        assert_eq!(
            store
                .read_control_receipt(&pending.scope(), &pending.key_sha256)
                .await,
            Err(CommandLedgerError::Corrupt)
        );
    };
    for park in [marker, &unchecked, &carried] {
        patch(doc! {"$set": {FIELD: park}, "$unset": {"turn_cancel": ""}}).await;
        let bad = read().await;
        reject_missing().await;
        assert_park_refuses_release(client, database, id.as_str(), park).await;
        let retry = run(client, database, id.as_str(), Some(token))
            .await
            .unwrap();
        assert_eq!(retry["requeued"], false);
        assert_eq!(read().await, bad);
    }
    patch(doc! {"$set": {FIELD: marker, "turn_cancel": authority}}).await;
    let retry = run(client, database, id.as_str(), Some(token))
        .await
        .unwrap();
    assert_eq!(retry["requeued"], true);
    patch(doc! {"$unset": {"turn_cancel": ""}}).await;
    reject_missing().await;
    patch(doc! {"$set": {"turn_cancel": authority}}).await;
    assert_eq!(store.reconcile_command(id).await.unwrap(), *pending);
    assert_eq!(store.get_command(id).await.unwrap().unwrap(), *pending);
}

#[cfg(test)]
pub(in crate::store) async fn publish_fixture_review_park(
    store: &MongoSandboxStore,
    id: &layer2_core::ids::AgentCommandId,
) {
    use crate::store::sandbox_mongo::{commit_transaction, start_transaction, CommitOutcome};

    let mut session = store.client.start_session().await.unwrap();
    start_transaction(&mut session).await.unwrap();
    let row = store
        .agent_commands
        .find_one(doc! {"_id": id.as_str(), "status": "in_progress"})
        .session(&mut session)
        .await
        .unwrap()
        .unwrap();
    assert!(!requires_review(&row));
    // Commit the real marker while the fixture keeps its source log readable.
    block(
        store,
        &row,
        Reason::InvalidEvidence,
        None,
        None,
        &mut session,
    )
    .await
    .unwrap();
    assert!(matches!(
        commit_transaction(&mut session).await,
        CommitOutcome::Committed
    ));
}
