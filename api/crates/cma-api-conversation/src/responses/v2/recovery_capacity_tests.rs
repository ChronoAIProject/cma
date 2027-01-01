use super::*;
use crate::responses::v2::controls::fixtures::Runtime;
use crate::{agent_v2, observation_test_support};
use futures_util::future::join_all;
use cma_conversation_service::AgentOperationService;
use cma_conversation_service::agent_observation::{observation_scope, AgentObservationAuthority, AgentObservationToken};
use layer2_core::sandbox::{
    store::{SandboxStore, WorkspaceStore},
    Agent, AgentLogKind, AgentMessageAssembly, AgentReadService,
    AgentRuntimePromptResponse, AgentRuntimeTurnStopReason, AgentRuntimeUpdate,
    AgentUpdateRecorder, DurableAgentUpdateRecorder,
};
use std::sync::atomic::Ordering;

const WIDTH: usize = 100;

struct PersonalAdmission;

#[async_trait]
impl AgentCommandAdmissionAuthority for PersonalAdmission {
    async fn command_admission_authority(
        &self,
        context: &CallerContext,
        credential: &str,
        owner: &AgentOwner,
    ) -> Result<AgentAuthorizationRevision, CommandAuthorizationError> {
        if credential != "fixture-credential"
            || owner
                != &(AgentOwner::Person {
                    subject: context.caller.subject.clone(),
                })
        {
            return Err(CommandAuthorizationError::Revoked);
        }
        Ok(AgentAuthorizationRevision {
            replay_principal: None,
            authority_id: "recovery-fixture".into(),
            policy_revision: 1,
            grant_revision: None,
        })
    }
}

struct Owner {
    agent: Agent,
    history: String,
    response: String,
    response_id: String,
    expected: Vec<Value>,
    expected_history: Vec<Value>,
}

fn routes(commands: &Arc<AgentCommandService>, reads: Arc<AgentReadService>) -> Router {
    agent_v2::router(agent_v2::AgentV2State::new(reads.clone(), commands.clone())).merge(
        crate::responses::v2::router(
            crate::responses::v2::ResponsesV2State::new(
                crate::agent_page::AgentPageOrigin::new("https://example.test").unwrap(),
                commands.clone(),
                reads,
            )
            .with_paged_events(true),
        ),
    )
}

async fn read(router: &Router, path: &str, subject: &str) -> axum::response::Response {
    router
        .clone()
        .oneshot(request(Method::GET, path, subject, None, None))
        .await
        .unwrap()
}

async fn payload(response: axum::response::Response) -> Vec<Value> {
    assert_eq!(response.status(), StatusCode::OK);
    events(
        &axum::body::to_bytes(response.into_body(), 128 * 1024)
            .await
            .unwrap(),
    )
}

async fn seed(
    store: &Arc<InMemorySandboxStore>,
    router: &Router,
    parent: &layer2_core::sandbox::Sandbox,
    workspace: &layer2_core::sandbox::Workspace,
    n: usize,
    complete: bool,
) -> Owner {
    let subject = format!("owner-{n}");
    let mut parent = parent.clone();
    parent.id = layer2_core::SandboxId(format!("sbx_{n}"));
    parent.owner = SubjectId::new(&subject);
    let mut workspace = workspace.clone();
    workspace.id = layer2_core::WorkspaceId(format!("wks_{n}"));
    workspace.owner = parent.owner.clone();
    workspace.sandbox_id = parent.id.clone();
    let mut agent = fixtures::seeded_agent(&format!("agt_{n}"), AgentStatus::Ready, 6, None);
    agent.owner = parent.owner.clone();
    agent.sandbox_id = parent.id.clone();
    agent.workspace_id = workspace.id.clone();
    store.create_sandbox(parent).await.unwrap();
    store.create_workspace(workspace).await.unwrap();
    let agent = fixtures::insert_agent(
        store,
        agent,
        vec![
            AgentLogKind::TurnStarted {
                turn_sequence: 3,
                origin_key: None,
                model: None,
            },
            AgentLogKind::OwnerMessage {
                content: format!("Question from {subject}"),
            },
            AgentLogKind::AgentMessage {
                content: format!("History for {subject}"),
            },
            AgentLogKind::TurnCompleted { turn_sequence: 3 },
        ],
    )
    .await;
    let path = format!("/api/v2/agents/{}/events?follow=false", agent.id);
    let original = payload(read(router, &path, &subject).await).await;
    let history = format!(
        "{path}&after_cursor={}",
        original[0]["cursor"].as_str().unwrap()
    );

    let (response_id, command) = submit(router, &agent, &subject, "create").await;
    if complete {
        let claim = start_turn(store, &agent, &subject, &command).await;
        finish_turn(store, &agent, &subject, &claim).await;
    } else {
        let record = store.get_command(&command).await.unwrap().unwrap();
        store
            .reject_unclaimed_command(
                &command,
                record.revision,
                CommandFailureCode::AuthorityRevoked,
                layer2_core::now_rfc3339(),
            )
            .await
            .unwrap();
    }
    let response = format!("/api/v2/responses/{response_id}/events?starting_after=0");
    let expected = payload(read(router, &response, &subject).await).await;
    let terminal = expected.last().unwrap();
    assert_eq!(
        terminal["type"],
        if complete {
            "response.completed"
        } else {
            "response.failed"
        }
    );
    if complete {
        assert_eq!(
            terminal["response"]["output"]
                .as_array()
                .unwrap()
                .last()
                .unwrap()["content"][0]["text"],
            format!("Reply for {subject}.")
        );
    }
    let expected_history = payload(read(router, &history, &subject).await).await;
    Owner {
        agent,
        history,
        response,
        response_id,
        expected,
        expected_history,
    }
}

use layer2_core::ids::AgentCommandId;

async fn submit(
    router: &Router,
    agent: &Agent,
    subject: &str,
    key: &str,
) -> (String, AgentCommandId) {
    let submitted = router
        .clone()
        .oneshot(request(
            Method::POST,
            "/api/v2/responses",
            subject,
            Some(key),
            Some(json!({"conversation":agent.id,"stream":true,"input":"Hello"})),
        ))
        .await
        .unwrap();
    assert_eq!(submitted.status(), StatusCode::OK);
    let response_id = submitted.headers()["x-cma-response-id"]
        .to_str()
        .unwrap()
        .to_string();
    let command = layer2_core::ids::AgentCommandId(
        submitted.headers()["x-cma-command-id"]
            .to_str()
            .unwrap()
            .into(),
    );
    let mut body = submitted.into_body().into_data_stream();
    let created = events(&body.next().await.unwrap().unwrap());
    assert_eq!(created[0]["sequence_number"], 0);
    assert_eq!(created[0]["response"]["id"], response_id);
    drop(body);
    (response_id, command)
}

async fn start_turn(
    store: &Arc<InMemorySandboxStore>,
    agent: &Agent,
    subject: &str,
    command: &AgentCommandId,
) -> CommandClaim {
    let now = SystemTime::now();
    let claimed = store
        .claim_next_command(CommandClaimRequest {
            agent_id: agent.id.clone(),
            holder: "worker".into(),
            now: layer2_core::rfc3339_at(now),
            expires_at: layer2_core::rfc3339_at(now + Duration::from_secs(60)),
        })
        .await
        .unwrap()
        .unwrap();
    assert_eq!(&claimed.receipt.envelope.command_id, command);
    AgentOperationService::new(store.clone(), Arc::new(Runtime))
        .execute_claimed_command(&context(subject).caller, &claimed)
        .await
        .unwrap();
    let claim = claimed.work.lease.unwrap().claim;
    store
        .release_command_claim(&claim, layer2_core::now_rfc3339())
        .await
        .unwrap();
    claim
}

async fn finish_turn(
    store: &Arc<InMemorySandboxStore>,
    agent: &Agent,
    subject: &str,
    claim: &CommandClaim,
) {
    let recorder = DurableAgentUpdateRecorder::new(store.clone());
    let mut assembly = AgentMessageAssembly::default();
    for update in [
        AgentRuntimeUpdate::Said(
            serde_json::from_value(json!({
                "sessionUpdate":"agent_message_chunk","messageId":"answer",
                "content":{"type":"text","text":format!("Reply for {subject}.")}
            }))
            .unwrap(),
        ),
        AgentRuntimeUpdate::TurnEnded(AgentRuntimePromptResponse::new(
            AgentRuntimeTurnStopReason::EndTurn,
        )),
    ] {
        recorder
            .record_update(
                &agent.id,
                1,
                &mut assembly,
                &update,
                layer2_core::now_rfc3339(),
            )
            .await
            .unwrap();
    }
    assert_eq!(
        store
            .reconcile_command(&claim.command_id)
            .await
            .unwrap()
            .status,
        AgentResponseStatus::Completed
    );
}

fn authority(owner: &Owner, epoch: u64) -> Arc<AgentObservationAuthority> {
    AgentObservationAuthority::new(
        AgentObservationToken {
            agent_id: owner.agent.id.clone(),
            created_at: owner.agent.created_at.clone(),
            epoch,
            instance_id: format!("replica-{epoch}"),
        },
        tokio::time::Instant::now() + Duration::from_secs(60),
    )
}

async fn verify(owner: &Owner, response: axum::response::Response, history: bool) {
    let frames = payload(response).await;
    if history {
        assert_eq!(frames, owner.expected_history);
        assert!(frames
            .iter()
            .all(|f| f["agent_id"] == owner.agent.id.as_str()));
        for (i, frame) in frames.iter().enumerate() {
            assert_eq!(frame["sequence"], (i + 2) as u64);
        }
        assert!(frames[3]
            .to_string()
            .contains(&format!("History for {}", owner.agent.owner.as_str())));
    } else {
        assert_eq!(frames, owner.expected);
        for (i, frame) in frames.iter().enumerate() {
            assert_eq!(frame["sequence_number"], i as u64 + 1);
        }
        assert_eq!(frames.last().unwrap()["response"]["id"], owner.response_id);
    }
}

async fn wave(
    router: &Router,
    owners: &[Owner],
    epoch: u64,
    history: bool,
) -> Vec<axum::response::Response> {
    join_all(owners.iter().map(|owner| {
        observation_scope(
            authority(owner, epoch),
            read(
                router,
                if history {
                    &owner.history
                } else {
                    &owner.response
                },
                owner.agent.owner.as_str(),
            ),
        )
    }))
    .await
}

#[tokio::test]
async fn one_hundred_personal_owners_resume_completed_output_after_observation_handoff() {
    tokio::time::timeout(Duration::from_secs(60), check_handoff(true))
        .await
        .expect("completed replay reached EOF for every owner");
}

#[tokio::test]
async fn one_hundred_personal_owners_resume_failed_output_after_observation_handoff() {
    tokio::time::timeout(Duration::from_secs(60), check_handoff(false))
        .await
        .expect("failed replay reached EOF for every owner");
}

async fn seeded_owners(
    complete: bool,
) -> (
    Router,
    Arc<AgentReadService>,
    Arc<InMemorySandboxStore>,
    Arc<AgentCommandService>,
    Vec<Owner>,
) {
    let (state, store) = fixtures::conversation_fixture().await;
    let access = Arc::new(ResourceAccessService::new(
        store.clone(),
        Arc::new(Authority),
    ));
    let reads = state.reads.with_resource_access(access.clone());
    let commands = AgentCommandService::new(store.clone(), access, Arc::new(PersonalAdmission));
    let original = routes(&commands, reads.clone());
    let parent = store
        .get_sandbox(&layer2_core::SandboxId("sbx_route".into()))
        .await
        .unwrap()
        .unwrap();
    let workspace = store
        .get_workspace(&layer2_core::WorkspaceId("wks_route".into()))
        .await
        .unwrap()
        .unwrap();
    let mut owners = Vec::new();
    for n in 0..WIDTH {
        owners.push(seed(&store, &original, &parent, &workspace, n, complete).await);
    }
    (original, reads, store, commands, owners)
}

async fn check_handoff(complete: bool) {
    let (_, reads, store, commands, owners) = seeded_owners(complete).await;
    let standing = Arc::new(crate::rest::shared_stream_tests::ChangingStanding::default());
    let recovering_reads = reads.with_resource_access(Arc::new(
        ResourceAccessService::new(store.clone(), Arc::new(Authority))
            .with_account_standing(standing.clone()),
    ));
    let (failing, facts) = observation_test_support::attach(&recovering_reads, store.clone());
    facts.unavailable.store(true, Ordering::SeqCst);
    let old = routes(&commands, failing);
    let (draining, _, _) = shared_tests::install(reads.clone(), store.clone(), &owners[0].agent);
    let replacement_access = Arc::new(ResourceAccessService::new(
        store.clone(),
        Arc::new(Authority),
    ));
    let replacement_reads = reads.with_resource_access(replacement_access.clone());
    let replacement_commands = AgentCommandService::new(
        store.clone(),
        replacement_access,
        Arc::new(PersonalAdmission),
    );
    let (fresh, _, _) = shared_tests::install(replacement_reads, store.clone(), &owners[0].agent);
    let replacement = routes(&replacement_commands, fresh);

    for path in [&owners[0].history, &owners[0].response] {
        assert_eq!(
            read(&replacement, path, owners[1].agent.owner.as_str())
                .await
                .status(),
            StatusCode::NOT_FOUND
        );
    }

    // Retain the unconsumed originals while each owner opens the same cursor again.
    let history = wave(&old, &owners, 1, true).await;
    let responses = wave(&old, &owners, 1, false).await;
    for (is_history, mut first) in [(true, history), (false, responses)] {
        assert_eq!(
            first
                .iter()
                .filter(|r| r.status() == StatusCode::OK)
                .count(),
            WIDTH,
            "all owner recovery opens reached headers on the first request (history={is_history})"
        );
        let overlapping = wave(&old, &owners, 1, is_history).await;
        assert_eq!(
            overlapping
                .iter()
                .filter(|r| r.status() == StatusCode::OK)
                .count(),
            WIDTH,
            "overlapping owner reconnects while the original bodies are held"
        );
        join_all(
            owners
                .iter()
                .zip(overlapping)
                .map(|(owner, result)| verify(owner, result, is_history)),
        )
        .await;
        let fresh = wave(&replacement, &owners, 2, is_history).await;
        join_all(
            owners
                .iter()
                .zip(fresh)
                .map(|(owner, result)| verify(owner, result, is_history)),
        )
        .await;
        // Cancel the reconnect before its first byte while 99 originals stay open.
        let last = owners.last().unwrap();
        verify(last, first.pop().unwrap(), is_history).await;
        let cancelled = wave(&old, std::slice::from_ref(last), 1, is_history).await;
        assert_eq!(cancelled[0].status(), StatusCode::OK);
        drop(cancelled);
        first.extend(wave(&old, std::slice::from_ref(last), 1, is_history).await);
        join_all(
            owners
                .iter()
                .zip(first)
                .map(|(owner, result)| verify(owner, result, is_history)),
        )
        .await;
    }
    if complete {
        let owner = &owners[0];
        let stale = owners[1]
            .history
            .replace(owners[1].agent.id.as_str(), owner.agent.id.as_str());
        let refused = observation_scope(
            authority(owner, 1),
            read(&old, &stale, owner.agent.owner.as_str()),
        )
        .await;
        assert_eq!(refused.status(), StatusCode::CONFLICT);
        drop(refused);
        let mut history = wave(&old, &owners[..1], 1, true)
            .await
            .pop()
            .unwrap()
            .into_body()
            .into_data_stream();
        let mut response = wave(&old, &owners[..1], 1, false)
            .await
            .pop()
            .unwrap()
            .into_body()
            .into_data_stream();
        assert_eq!(
            events(&history.next().await.unwrap().unwrap()),
            owner.expected_history[..1]
        );
        assert_eq!(
            events(&response.next().await.unwrap().unwrap()),
            owner.expected[..1]
        );
        *standing.0.lock().unwrap() = Some("owner-0");
        assert!(history.next().await.is_none());
        let refused = response.next().await.unwrap().unwrap();
        assert_eq!(
            events(&refused)[0]["code"],
            "response_observation_unavailable"
        );
        assert!(!std::str::from_utf8(&refused)
            .unwrap()
            .lines()
            .any(|l| l.starts_with("id:")));
        assert!(response.next().await.is_none());
        let observed = routes(&commands, draining);
        in_flight_handoff(&observed, &replacement, &owners).await;
    }
}

async fn in_flight_handoff(old: &Router, replacement: &Router, owners: &[Owner]) {
    for history in [true, false] {
        let leases: Vec<_> = owners.iter().map(|owner| authority(owner, 1)).collect();
        let streams = join_all(owners.iter().zip(&leases).map(|(owner, lease)| async move {
            let path = if history {
                &owner.history
            } else {
                &owner.response
            };
            let response =
                observation_scope(lease.clone(), read(old, path, owner.agent.owner.as_str())).await;
            assert_eq!(response.status(), StatusCode::OK);
            let mut body = response.into_body().into_data_stream();
            let first = events(&body.next().await.unwrap().unwrap());
            let expected = if history {
                &owner.expected_history
            } else {
                &owner.expected
            };
            assert_eq!(first, expected[..1]);
            body
        }))
        .await;
        // Revoke the old observer only after all 100 bodies have delivered a durable cursor.
        for lease in leases {
            lease.revoke();
        }
        let outcomes = join_all(streams.into_iter().map(|mut body| async move {
            let next = body.next().await.map(Result::unwrap);
            (next, body)
        }))
        .await;
        join_all(
            owners
                .iter()
                .zip(outcomes)
                .map(|(owner, (next, mut body))| async move {
                    let expected = if history {
                        &owner.expected_history
                    } else {
                        &owner.expected
                    };
                    if history {
                        assert!(next.is_none(), "expired custody released buffered history");
                    } else {
                        let mut tail = events(&next.unwrap());
                        while let Some(chunk) = body.next().await {
                            tail.extend(events(&chunk.unwrap()));
                        }
                        assert_eq!(tail, expected[1..]);
                    }
                    let resume = if history {
                        format!(
                            "/api/v2/agents/{}/events?follow=false&after_cursor={}",
                            owner.agent.id,
                            expected[0]["cursor"].as_str().unwrap()
                        )
                    } else {
                        format!(
                            "/api/v2/responses/{}/events?starting_after={}",
                            owner.response_id, expected[0]["sequence_number"]
                        )
                    };
                    let response = observation_scope(
                        authority(owner, 2),
                        read(replacement, &resume, owner.agent.owner.as_str()),
                    )
                    .await;
                    assert_eq!(payload(response).await, expected[1..]);
                }),
        )
        .await;
    }
}

#[path = "recovery_active_tests.rs"]
mod active;

#[path = "recovery_contention_tests.rs"]
mod contention;
