//! Replay a stored log through the public event route, and look up one row of a turn, for MongoDB tests.
use crate::store::{
    agent_log::read_entry,
    agent_log_reads::integrity::{LogReadIntegrity, PreparedIntegrity},
    sandbox_mongo::MongoSandboxStore,
};
use cma_core_store::agent_log_store::point_at;
use layer2_core::sandbox::{store::SandboxStoreError, Agent, AgentLogEntry};
use mongodb::{bson::doc, options::ReadConcern};
use std::sync::Arc;

type Result<T> = std::result::Result<T, SandboxStoreError>;

fn unavailable(error: mongodb::error::Error) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}

/// Certify indexed turn coordinates in one snapshot. Old history can lack the index fields.
pub(in crate::store) async fn seek_turn(
    store: &MongoSandboxStore,
    agent: &Agent,
    turn: u64,
    after: u64,
) -> Result<Option<AgentLogEntry>> {
    use crate::store::sandbox_mongo::signed;
    use layer2_core::sandbox::AgentLogKind;
    let ordinal =
        signed(after.max(1), "turn cursor").map_err(|_| SandboxStoreError::InvalidPage)?;
    let sequence = turn
        .checked_sub(1)
        .and_then(|first| first.checked_add(after.max(1)))
        .ok_or(SandboxStoreError::InvalidPage)?;
    if sequence > agent.conversation.last_seq {
        return Err(SandboxStoreError::InvalidPage);
    }
    let mut session = store
        .client
        .start_session()
        .snapshot(true)
        .await
        .map_err(unavailable)?;
    let identity = store.agents.find_one(doc! {
        "_id":agent.id.as_str(),"record.created_at":&agent.created_at,"creation_key":&agent.creation_key,
    }).projection(doc! {"_id":1}).read_concern(ReadConcern::snapshot())
        .session(&mut session).await.map_err(unavailable)?;
    if identity.is_none() {
        return Err(SandboxStoreError::NotFound);
    }
    let start = store
        .agent_log
        .find_one(doc! {
            "agent_id":agent.id.as_str(),"turn_id":turn.to_string(),"seq_no":1_i64,
        })
        .read_concern(ReadConcern::snapshot())
        .session(&mut session)
        .await
        .map_err(unavailable)?;
    let Some(start) = start.as_ref().map(read_entry).transpose()? else {
        return Ok(None);
    };
    if start.seq != turn
        || !matches!(start.kind, AgentLogKind::TurnStarted { turn_sequence, .. } if turn_sequence == turn)
    {
        return Err(SandboxStoreError::SequenceConflict);
    }
    let selected = if ordinal == 1 {
        start.clone()
    } else {
        store
            .agent_log
            .find_one(doc! {
                "agent_id":agent.id.as_str(),"turn_id":turn.to_string(),"seq_no":ordinal,
            })
            .read_concern(ReadConcern::snapshot())
            .session(&mut session)
            .await
            .map_err(unavailable)?
            .as_ref()
            .map(read_entry)
            .transpose()?
            .ok_or(SandboxStoreError::InvalidPage)?
    };
    let head = PreparedIntegrity
        .read_head(&store.logs(), &agent.id, &mut session)
        .await?
        .ok_or(SandboxStoreError::NotFound)?;
    if selected.seq != sequence
        || (sequence != turn
            && point_at(store.logs(), &agent.id, turn, &head, &mut session)
                .await?
                .as_ref()
                != Some(&start))
        || point_at(store.logs(), &agent.id, sequence, &head, &mut session)
            .await?
            .as_ref()
            != Some(&selected)
    {
        return Err(SandboxStoreError::SequenceConflict);
    }
    Ok(Some(selected))
}

fn router(store: Arc<MongoSandboxStore>) -> axum::Router {
    use layer2_core::sandbox::{
        AgentContextService, AgentOperationService, AgentReadService, AgentService,
        FixedSandboxCredentialPrerequisite, SandboxPolicy, SandboxService, WorkspaceService,
    };
    let profiles = Arc::new(layer2_core::profiles::InMemoryProfileStore::default());
    let runtimes = Arc::new(crate::sandbox::LiveAgentRegistry::default());
    let agents = AgentService::new(
        store.clone(),
        profiles.clone(),
        runtimes.clone(),
        layer2_core::RuntimeCapabilities::new([layer2_core::RuntimeCapability::Conversation]),
    );
    let context = AgentContextService::new(
        SandboxService::new(
            store.clone(),
            profiles.clone(),
            SandboxPolicy::default(),
            Arc::new(FixedSandboxCredentialPrerequisite::Ready),
        ),
        WorkspaceService::new(store.clone(), profiles.clone()),
        agents,
        profiles,
        Arc::new(layer2_core::PlatformDefaults::default()),
    );
    let state = layer1_public::AgentConversationState::new(
        layer1_public::agent_page::AgentPageOrigin::new("https://cma.example").unwrap(),
        AgentReadService::new(
            store.clone(),
            Arc::new(crate::projections::UnavailableSandboxResources),
        ),
        AgentOperationService::new(store, runtimes),
        context,
    )
    .with_bounded_replay(true);
    layer1_public::agui::router(state)
}

pub(in crate::store) async fn replay_frames(
    store: MongoSandboxStore,
    agent: &Agent,
    after: u64,
    turn: Option<u64>,
) -> Vec<(u64, String)> {
    use axum::{
        body::Body,
        http::{Request, StatusCode},
    };
    use futures_util::StreamExt as _;
    use tower::ServiceExt;
    let cursor = match turn {
        Some(turn) => format!("turn_id={turn}&last_seq_no={}", after - (turn - 1)),
        None => format!("starting_after={after}"),
    };
    let mut request = Request::get(format!(
        "/api/v1/agui/events?thread_id={}&{cursor}&follow={}",
        agent.id,
        turn.is_some(),
    ))
    .body(Body::empty())
    .unwrap();
    request
        .extensions_mut()
        .insert(layer1_public::AuthenticatedSubject(agent.owner.clone()));
    request
        .extensions_mut()
        .insert(layer2_core::Authorization::new([
            layer2_core::Capability::UseOwnSandboxes,
        ]));
    let response = router(Arc::new(store)).oneshot(request).await.unwrap();
    if response.status() != StatusCode::OK {
        let status = response.status();
        let problem = axum::body::to_bytes(response.into_body(), 64 * 1024)
            .await
            .unwrap();
        panic!(
            "replay returned {status}: {}",
            String::from_utf8_lossy(&problem)
        );
    }
    let mut body = response.into_body().into_data_stream();
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        let mut frames = Vec::new();
        let mut unit = String::new();
        while let Some(frame) = body.next().await {
            let frame = frame.unwrap();
            let wire = std::str::from_utf8(&frame).unwrap();
            assert!(!wire.contains("history_unavailable"), "{wire}");
            if wire.starts_with(':') {
                continue;
            }
            unit.push_str(wire);
            if let Some(id) = wire.lines().find_map(|line| line.strip_prefix("id: ")) {
                let seq = id.parse().unwrap();
                frames.push((seq, std::mem::take(&mut unit)));
                if turn.is_some() && seq == agent.conversation.last_seq {
                    break;
                }
            }
        }
        assert!(unit.is_empty(), "replay ended within a durable event");
        frames
    })
    .await
    .expect("public replay did not reach the captured head")
}
