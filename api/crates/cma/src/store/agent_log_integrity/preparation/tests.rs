use super::*;
use crate::runtime_request_audit::tests::LogCapture;
use crate::store::agent_log_integrity::metadata::parse_integrity;
use crate::store::sandbox_maintenance::mongo_integration_tests::{
    active_sandbox, database, ready_agent,
};
use layer2_core::sandbox::store::{AgentLogStore, AgentStore, SandboxStore};
use layer2_core::sandbox::AgentLogKind;
use std::future::pending;
use tokio::time::sleep;
use tracing::instrument::WithSubscriber as _;

async fn seed_agent(store: &MongoSandboxStore, id: &AgentId) {
    let sandbox = active_sandbox(&format!("sbx_{}", id.as_str()));
    store.create_sandbox(sandbox.clone()).await.unwrap();
    let mut agent = ready_agent(&sandbox, id.as_str());
    agent.conversation.last_seq = 0;
    agent.conversation.conversation_id = None;
    agent.conversation.runtime_generation = None;
    store.create_agent(agent.clone()).await.unwrap();
    store
        .append_agent_log(
            id,
            agent.created_at.clone(),
            AgentLogKind::Created {
                workspace_id: agent.workspace_id.clone(),
                worktree_id: agent.creation_worktree_id().clone(),
            },
        )
        .await
        .unwrap();
    let cleared = store
        .agents
        .update_one(
            doc! { "_id": id.as_str() },
            doc! { "$unset": { INTEGRITY_FIELD: "" } },
        )
        .await
        .unwrap();
    assert_eq!(cleared.matched_count, 1);
}

fn skip_audit() -> (LogCapture, impl tracing::Subscriber + Send + Sync) {
    let output = LogCapture::default();
    let subscriber = tracing_subscriber::fmt()
        .json()
        .without_time()
        .with_writer(output.clone())
        .finish();
    (output, subscriber)
}

fn skip_events(log: &str) -> Vec<serde_json::Value> {
    log.lines()
        .map(|line| serde_json::from_str(line).expect("structured startup event"))
        .filter(|event: &serde_json::Value| event["fields"]["outcome"] == "skipped")
        .collect()
}

fn assert_skip_audit(output: &LogCapture, missing: &AgentId) {
    let log = output.text();
    let events = skip_events(&log);
    assert_eq!(events.len(), 1);
    let event = &events[0];
    assert_eq!(event["target"], "cma_startup");
    assert_eq!(event["level"], "WARN");
    assert_eq!(event["fields"]["phase"], "agent_log_admission");
    assert_eq!(event["fields"]["reason"], "agent_missing");
    let expected = format!("{:x}", Sha256::digest(missing.as_str()));
    assert_eq!(
        event["fields"]["agent_hash"].as_str(),
        Some(expected.as_str())
    );
    assert!(
        !log.contains(missing.as_str()),
        "raw Agent ID appeared in startup logs"
    );
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn missing_middle_agent_skips_only_that_member() {
    let (client, name, store) = database().await;
    let [first, missing, last] =
        ["agt_prep_a", "agt_prep_b", "agt_prep_c"].map(|id| AgentId(id.into()));
    seed_agent(&store, &first).await;
    seed_agent(&store, &last).await;
    let (output, subscriber) = skip_audit();
    let result = store
        .clone()
        .prepare_bounded_admission(&[first.clone(), missing.clone(), last.clone()])
        .with_subscriber(subscriber)
        .await;
    let mut proofs = Vec::new();
    for id in [&first, &last] {
        let row = store
            .agents
            .find_one(doc! { "_id": id.as_str() })
            .await
            .unwrap()
            .unwrap();
        proofs.push(parse_integrity(&row).unwrap());
    }
    let absent = store
        .agents
        .find_one(doc! { "_id": missing.as_str() })
        .await
        .unwrap()
        .is_none();
    client.database(&name).drop().await.unwrap();

    let prepared = result.expect("optional missing cohort member must not block startup");
    assert_eq!(prepared.bounded_admission_agents, [first, last].into());
    assert!(absent);
    for proof in proofs {
        let proof = proof.expect("valid member requires integrity metadata");
        assert_eq!(proof.head_seq, 1);
        assert!(proof.semantic.valid);
    }
    assert_skip_audit(&output, &missing);
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn single_missing_agent_is_admitted_after_reappearing_and_reopening() {
    let (client, name, mut store) = database().await;
    let missing = AgentId("agt_prep_missing".into());
    let cohort = std::slice::from_ref(&missing);
    store.bounded_admission_agents.insert(missing.clone());
    assert_eq!(
        prepare(&store, &missing).await,
        Err(PreparationError::AgentMissing)
    );
    let (output, subscriber) = skip_audit();
    let prepared = store
        .prepare_bounded_admission(cohort)
        .with_subscriber(subscriber)
        .await
        .expect("optional missing cohort member must not block startup");
    assert!(prepared.bounded_admission_agents.is_empty());
    assert_skip_audit(&output, &missing);

    seed_agent(&prepared, &missing).await;
    drop(prepared);
    let reopened = MongoSandboxStore::open(&client, &name).await.unwrap();
    assert!(reopened.bounded_admission_agents.is_empty());
    let (output, subscriber) = skip_audit();
    let prepared = reopened
        .prepare_bounded_admission(cohort)
        .with_subscriber(subscriber)
        .await
        .expect("a restored cohort member must prepare on restart");
    let row = prepared
        .agents
        .find_one(doc! { "_id": missing.as_str() })
        .await
        .unwrap()
        .unwrap();
    client.database(&name).drop().await.unwrap();

    assert_eq!(prepared.bounded_admission_agents, [missing].into());
    let proof = parse_integrity(&row)
        .unwrap()
        .expect("readmitted member requires integrity metadata");
    assert_eq!(proof.head_seq, 1);
    assert!(proof.semantic.valid);
    assert!(skip_events(&output.text()).is_empty());
}

#[tokio::test]
async fn only_the_startup_missing_result_is_skipped() {
    let ids = agents(4);
    let mut calls = Vec::new();
    let (output, subscriber) = skip_audit();
    let result = prepare_cohort(
        std::collections::BTreeSet::new(),
        &ids,
        Instant::now,
        async |admitted, id| {
            calls.push(id.clone());
            let result = if id == &ids[1] {
                Err(PreparationError::AgentMissing)
            } else if id == &ids[2] {
                Err(PreparationError::Failed("preparation lookup unavailable"))
            } else {
                Ok(())
            };
            admit_prepared_agent(admitted, id, result)
        },
    )
    .with_subscriber(subscriber)
    .await;
    assert_eq!(result.unwrap_err(), "preparation lookup unavailable");
    assert_eq!(calls, ids[..3]);
    assert_skip_audit(&output, &ids[1]);
}

fn agents(count: usize) -> Vec<AgentId> {
    (0..count)
        .map(|index| AgentId(format!("agt_{index}")))
        .collect()
}

struct MarkCancelled<'a>(&'a mut bool);

impl Drop for MarkCancelled<'_> {
    fn drop(&mut self) {
        *self.0 = true;
    }
}

#[tokio::test(start_paused = true)]
async fn prepares_all_sixteen_agents_serially() {
    let ids = agents(16);
    let started = Instant::now();
    let prepared = prepare_cohort(Vec::new(), &ids, Instant::now, async |prepared, id| {
        sleep(Duration::from_secs(3)).await;
        prepared.push(id.clone());
        Ok(())
    })
    .await
    .unwrap();
    assert_eq!(prepared, ids);
    assert_eq!(started.elapsed(), Duration::from_secs(48));
}

#[tokio::test(start_paused = true)]
async fn preparation_error_prevents_returning_a_prepared_cohort() {
    let ids = agents(3);
    let mut calls = Vec::new();
    let result = prepare_cohort(Vec::new(), &ids, Instant::now, async |prepared, id| {
        calls.push(id.clone());
        if id == &ids[1] {
            return Err("preparation semantic checkpoint unavailable".into());
        }
        prepared.push(id.clone());
        Ok(())
    })
    .await;
    assert_eq!(
        result.unwrap_err(),
        "preparation semantic checkpoint unavailable"
    );
    assert_eq!(calls, ids[..2]);
}

#[tokio::test(start_paused = true)]
async fn per_agent_deadline_cancels_current_work_and_stops_the_cohort() {
    let ids = agents(2);
    let started = Instant::now();
    let mut calls = Vec::new();
    let mut cancelled = false;
    let result = prepare_cohort((), &ids, Instant::now, async |_, id| {
        calls.push(id.clone());
        let _guard = MarkCancelled(&mut cancelled);
        pending().await
    })
    .await;
    assert_eq!(result.unwrap_err(), "Agent log preparation timed out");
    assert_eq!(started.elapsed(), Duration::from_secs(10));
    assert_eq!(calls, ids[..1]);
    assert!(cancelled);
}

#[tokio::test(start_paused = true)]
async fn cohort_deadline_cancels_current_work_before_its_own_deadline() {
    let ids = agents(16);
    let started = Instant::now();
    let mut calls = Vec::new();
    let mut completed = Vec::new();
    let mut cancelled = false;
    let result = prepare_cohort((), &ids, Instant::now, async |_, id| {
        calls.push(id.clone());
        if id == &ids[6] {
            let _guard = MarkCancelled(&mut cancelled);
            return pending().await;
        }
        sleep(Duration::from_secs(9)).await;
        completed.push(id.clone());
        Ok(())
    })
    .await;
    assert_eq!(
        result.unwrap_err(),
        "Agent log cohort preparation exceeded 60 seconds"
    );
    assert_eq!(started.elapsed(), Duration::from_secs(60));
    assert_eq!(calls, ids[..7]);
    assert_eq!(completed, ids[..6]);
    assert!(cancelled);
}

#[tokio::test(start_paused = true)]
async fn refuses_a_cohort_larger_than_sixteen_before_starting_work() {
    let result = prepare_cohort(
        (),
        &agents(17),
        || panic!("oversize cohort must not start the clock"),
        async |_, _| panic!("oversize cohort must not start preparation"),
    )
    .await;
    assert_eq!(
        result.unwrap_err(),
        "Agent log admission cohort exceeds preparation budget"
    );
}
