use std::sync::Mutex;

use cma_core_store::sandbox_storage::agent_records::{
    agent_document, agent_replacement_fields, AgentRowRepairs,
};
use cma_core_store::sandbox_storage::agent_save::rules::{
    agent_save_route, agent_save_terms, cleanup_parent, stored_list, AgentChange, AgentSaveRoute,
    CleanupParent,
};
use cma_core_store::sandbox_storage::agent_save::OwnerScope;
use cma_core_store::sandbox_transactions::ApplyError;
use cma_core_store::CoreStore;
use futures_util::future::BoxFuture;
use layer2_core::ids::{AgentCommandId, SkillId};
use layer2_core::profiles::{SkillRef, SkillSource};
use layer2_core::sandbox::{
    store::SandboxStoreError,
    turn_timeout::{TurnTimeout, TurnTimeoutBinding, TurnTimeoutCause},
    Agent, AgentCleanupDebt, AgentSkillInstallStatus, AgentSkillInstallation,
};
use mongodb::{
    bson::{doc, Bson, Document},
    error::Error,
    Client,
};

use super::retained_decisions::agent;
use super::scripted_server::{accepted, failure, found, matched, server, Commands};

const REPAIRS: AgentRowRepairs = AgentRowRepairs {
    bind_first_message: |_, _| Ok(()),
    settle_purged_first_message: |_, _| {},
};

/// The ownership of the application. It opens plain sessions and fences one row of its own.
struct Owners {
    client: Client,
    opened: Mutex<Vec<String>>,
}

fn owned(owners: &Owners) -> OwnerScope<'_, Owners> {
    OwnerScope {
        store: owners,
        scoped: true,
        member: Some("fixture-member".into()),
        open: |owners, member| {
            Box::pin(async move {
                let member = member.unwrap_or("nobody").to_owned();
                owners.opened.lock().unwrap().push(member);
                let session = owners.client.start_session().await;
                Ok((session.map_err(ApplyError::Driver)?.into(), None))
            })
        },
        fence: |owners, id, session| {
            Box::pin(async move {
                let rows = owners.client.database("fixture").collection("owners");
                let rows: mongodb::Collection<Document> = rows;
                let update = doc! { "$inc": { "fence": 1 } };
                let fence = rows.update_one(doc! { "_id": id.as_str() }, update);
                fence.session(session).await.map_err(ApplyError::Driver)?;
                Ok(())
            })
        },
    }
}

fn unowned(owners: &Owners) -> OwnerScope<'_, Owners> {
    OwnerScope {
        scoped: false,
        member: None,
        ..owned(owners)
    }
}

/// The stored Agent at revision 5, and the one to save at revision 6.
fn versions() -> (Agent, Agent) {
    let mut stored = agent();
    stored.conversation.runtime_generation = None;
    let mut next = stored.clone();
    next.revision = 6;
    next.updated_at = "2026-09-05T00:31:00Z".into();
    (stored, next)
}

fn debt() -> AgentCleanupDebt {
    AgentCleanupDebt::worktree("fixture-worktree".into(), "a".repeat(64))
}

/// A server with one stored Agent. The answer may replace the reply to a command.
async fn store(
    stored: Option<Agent>,
    answer: impl Fn(&str, &str) -> Option<Document> + Send + Sync + 'static,
) -> (CoreStore, Owners, Commands) {
    let row = stored.map(|agent| agent_document(&agent).unwrap());
    let (client, commands) = server(move |name, command| {
        let target = command.get_str(name).unwrap_or_default();
        answer(name, target).unwrap_or_else(|| match (name, target) {
            ("find", "agents") => found(row.clone()),
            ("find" | "aggregate", _) => found([]),
            ("update", _) => matched(1),
            _ => accepted(),
        })
    })
    .await;
    let store = CoreStore::new(client.database("agent_save_fixture"));
    let opened = Mutex::default();
    (store, Owners { client, opened }, commands)
}

/// Every read, write and end of a transaction, in order.
fn traffic(commands: &Commands) -> Vec<String> {
    let commands = commands.lock().unwrap();
    let steps = commands.iter().filter_map(|command| {
        let (name, target) = command.iter().next().unwrap();
        match name.as_str() {
            "find" | "update" => Some(format!("{name} {}", target.as_str().unwrap())),
            "commitTransaction" => Some("commit".into()),
            "abortTransaction" => Some("abort".into()),
            _ => None,
        }
    });
    steps.collect()
}

/// The filter and the change of the one write to the Agents.
fn agent_write(commands: &Commands) -> (Document, Document) {
    let commands = commands.lock().unwrap();
    let mut writes = commands
        .iter()
        .filter(|command| command.get_str("update").is_ok_and(|rows| rows == "agents"));
    let write = writes.next().expect("one write").clone();
    let update = write.get_array("updates").unwrap()[0]
        .as_document()
        .unwrap();
    let part = |name| update.get_document(name).unwrap().clone();
    (part("q"), part("u"))
}

fn text(result: Result<(), SandboxStoreError>) -> String {
    match result {
        Err(SandboxStoreError::Unavailable(text)) => text,
        other => panic!("expected an unavailable store, got {other:?}"),
    }
}

/// The application calls the save in boxed futures that move between threads.
#[test]
fn a_save_can_move_between_threads() {
    fn saved<'a>(
        store: &'a CoreStore,
        owners: &'a Owners,
        agent: &'a Agent,
    ) -> BoxFuture<'a, Result<(), SandboxStoreError>> {
        Box::pin(store.save_agent(5, agent, REPAIRS, owned(owners)))
    }
    let _ = saved;
}

#[test]
fn only_an_unowned_save_without_new_work_is_plain() {
    for bits in 0..8 {
        let [same_timeout, adds_debt, owner_scoped] = [1, 2, 4].map(|bit| bits & bit != 0);
        let expected = match (same_timeout, adds_debt || owner_scoped) {
            (false, _) => AgentSaveRoute::Conflict,
            (true, false) => AgentSaveRoute::Plain,
            (true, true) => AgentSaveRoute::Fenced { parent: adds_debt },
        };
        let route = agent_save_route(AgentChange {
            same_timeout,
            adds_debt,
            owner_scoped,
        });
        assert_eq!(route, expected, "{bits:03b}");
    }
}

#[test]
fn only_a_refusing_sandbox_ends_a_save() {
    for (accepted, parent) in [
        (None, CleanupParent::Admits),
        (Some(true), CleanupParent::Admits),
        (Some(false), CleanupParent::Refuses),
    ] {
        assert_eq!(cleanup_parent(accepted), parent);
    }
}

#[test]
fn a_save_compares_every_value_that_another_writer_owns() {
    let terms = agent_save_terms();
    let mut fields = Vec::from(terms.absent);
    fields.extend(terms.kept);
    for (column, record) in terms.lineage {
        assert_eq!(record, format!("record.{column}"));
        fields.push(column);
    }
    fields.sort();
    assert_eq!(
        fields,
        [
            "channel_history_seal",
            "channel_reuse_cleanup_execution",
            "owner",
            "record.conversation.settings",
            "record.profile",
            "record.title",
            "record.work.live_skills",
            "record.work.resolved_skills",
            "record.work.worktree_recoveries",
            "sandbox_id",
            "workspace_id",
            "worktree_id",
        ]
    );
}

#[test]
fn an_empty_list_has_no_stored_field() {
    assert_eq!(stored_list(true, "list"), None);
    assert_eq!(stored_list(false, "list"), Some("list"));
}

#[tokio::test]
async fn an_ordinary_save_is_one_update_of_the_observed_row() {
    let (mut stored, mut next) = versions();
    for agent in [&mut stored, &mut next] {
        agent.title = Some("fixture title".into());
        agent.work.live_skills = vec![AgentSkillInstallation {
            reference: SkillRef {
                source: SkillSource::Ornn,
                id: SkillId("skill_fixture".into()),
                version: Some("1".into()),
            },
            origin: None,
            preparation_retries: 0,
            previous: None,
            status: AgentSkillInstallStatus::Pending,
            material: None,
            error: None,
        }];
    }
    let (store, owners, commands) = store(Some(stored), |_, _| None).await;
    let saved = store.save_agent(5, &next, REPAIRS, unowned(&owners)).await;
    assert_eq!(saved, Ok(()));
    assert_eq!(traffic(&commands), ["find agents", "update agents"]);
    assert!(owners.opened.lock().unwrap().is_empty());
    let (filter, change) = agent_write(&commands);
    let bson = |value: Result<Bson, mongodb::bson::error::Error>| value.unwrap();
    let absent = doc! { "$exists": false };
    assert_eq!(
        filter,
        doc! {
            "_id": "agt_fixture", "document_schema_version": 1_i64,
            "revision": 5_i64, "last_seq": 0_i64,
            "channel_reuse_cleanup_execution": absent.clone(), "channel_history_seal": absent,
            "owner": "owner", "record.owner": "owner",
            "sandbox_id": "sbx_lifecycle", "record.sandbox_id": "sbx_lifecycle",
            "workspace_id": "wks_fixture", "record.workspace_id": "wks_fixture",
            "worktree_id": "wkt_fixture", "record.worktree_id": "wkt_fixture",
            "record.title": "fixture title",
            "record.work.worktree_recoveries": Bson::Null,
            "record.profile": bson(mongodb::bson::serialize_to_bson(&next.profile)),
            "record.conversation.settings": Bson::Null,
            "record.work.resolved_skills": Bson::Null,
            "record.work.live_skills": bson(mongodb::bson::serialize_to_bson(&next.work.live_skills)),
        }
    );
    let fields = agent_replacement_fields(&next).unwrap();
    assert_eq!(change, doc! { "$set": fields });
}

#[tokio::test]
async fn a_save_that_does_not_follow_the_stored_agent_writes_nothing() {
    let (stored, next) = versions();
    // Another revision than the next one is refused before the read.
    let (missing, owners, commands) = store(None, |_, _| None).await;
    for expected in [4, 6, u64::MAX] {
        let saved = missing
            .save_agent(expected, &next, REPAIRS, owned(&owners))
            .await;
        assert_eq!(saved, Err(SandboxStoreError::Conflict));
    }
    let mut last = next.clone();
    last.revision = i64::MAX as u64 + 2;
    let saved = missing.save_agent(last.revision - 1, &last, REPAIRS, owned(&owners));
    assert_eq!(saved.await, Err(SandboxStoreError::Conflict));
    assert!(traffic(&commands).is_empty());
    // So is a missing Agent, and one whose turn got another timeout.
    let saved = missing.save_agent(5, &next, REPAIRS, owned(&owners)).await;
    assert_eq!(saved, Err(SandboxStoreError::Conflict));
    assert_eq!(traffic(&commands), ["find agents"]);
    let mut timed = next;
    timed.conversation.turn_timeout = Some(timeout());
    let (store, owners, commands) = store(Some(stored), |_, _| None).await;
    let saved = store.save_agent(5, &timed, REPAIRS, owned(&owners)).await;
    assert_eq!(saved, Err(SandboxStoreError::Conflict));
    assert_eq!(traffic(&commands), ["find agents"]);
}

fn timeout() -> TurnTimeout {
    let prompt = layer3_adapter::PromptIdentity::new("conversation-timeout", 2, 3);
    let binding = TurnTimeoutBinding {
        agent_id: agent().id,
        creation_key: "create-fixture".into(),
        creation_fingerprint: "c".repeat(64),
        command_id: AgentCommandId("cmd_timeout".into()),
        turn_sequence: 3,
        operation_sequence: 4,
        runtime_generation: 2,
        runtime_boot: "b".repeat(32),
        conversation_id: "conversation-timeout".into(),
        prompt_id: prompt.as_str().into(),
    };
    let action = "712993f5-ce84-4605-91f9-1f61a9b644ab".into();
    TurnTimeout::admit(binding, action, TurnTimeoutCause::ServiceDeadline, 1, 2).unwrap()
}

#[tokio::test]
async fn a_save_under_an_owner_is_fenced_before_the_write() {
    let (stored, next) = versions();
    let (store, owners, commands) = store(Some(stored), |_, _| None).await;
    let saved = store.save_agent(5, &next, REPAIRS, owned(&owners)).await;
    assert_eq!(saved, Ok(()));
    let steps = ["find agents", "update owners", "update agents", "commit"];
    assert_eq!(traffic(&commands), steps);
    assert_eq!(*owners.opened.lock().unwrap(), ["fixture-member"]);
    // Every write belongs to the one transaction.
    let commands = commands.lock().unwrap();
    let writes = commands.iter().filter(|c| c.contains_key("update"));
    for write in writes {
        assert!(!write.get_bool("autocommit").unwrap(), "{write}");
    }
}

#[tokio::test]
async fn new_cleanup_work_also_fences_the_sandbox() {
    let (stored, mut next) = versions();
    next.work.cleanup_debt = vec![debt()];
    let (open, owners, commands) = store(Some(stored.clone()), |_, _| None).await;
    let saved = open.save_agent(5, &next, REPAIRS, unowned(&owners)).await;
    assert_eq!(saved, Ok(()));
    let fenced = ["find agents", "update owners", "update sandboxes"];
    assert_eq!(traffic(&commands)[..3], fenced);
    assert_eq!(traffic(&commands)[3..], ["update agents", "commit"]);
    // A Sandbox that takes no new work refuses the save, and nothing is written.
    let refuse = |name: &str, target: &str| match (name, target) {
        ("update", "sandboxes") => Some(matched(0)),
        ("find", "sandboxes") => Some(found([doc! { "_id": "sbx_lifecycle" }])),
        _ => None,
    };
    let (closed, owners, commands) = store(Some(stored), refuse).await;
    let saved = closed.save_agent(5, &next, REPAIRS, owned(&owners)).await;
    assert_eq!(saved, Err(SandboxStoreError::Conflict));
    assert_eq!(traffic(&commands)[..3], fenced);
    assert_eq!(traffic(&commands)[3..], ["find sandboxes", "abort"]);
}

#[tokio::test]
async fn a_lost_round_is_repeated_at_most_five_times() {
    let (stored, next) = versions();
    for target in ["owners", "agents"] {
        let lost = move |name: &str, at: &str| {
            (name == "update" && at == target).then(|| failure(112, true))
        };
        let (store, owners, commands) = store(Some(stored.clone()), lost).await;
        let saved = store.save_agent(5, &next, REPAIRS, owned(&owners)).await;
        assert_eq!(saved, Err(SandboxStoreError::Conflict));
        let aborts = traffic(&commands).into_iter().filter(|s| s == "abort");
        assert_eq!(
            (aborts.count(), owners.opened.lock().unwrap().len()),
            (5, 5)
        );
    }
    // A commit that another writer beat stored nothing, so its round is repeated too.
    let lost = |name: &str, _: &str| (name == "commitTransaction").then(|| failure(112, true));
    let (store, owners, _) = store(Some(stored), lost).await;
    let saved = store.save_agent(5, &next, REPAIRS, owned(&owners)).await;
    assert_eq!(saved, Err(SandboxStoreError::Conflict));
    assert_eq!(owners.opened.lock().unwrap().len(), 5);
}

#[tokio::test]
async fn a_session_that_does_not_open_ends_or_repeats_its_round() {
    let (stored, next) = versions();
    let (store, owners, commands) = store(Some(stored), |_, _| None).await;
    let mut refused = owned(&owners);
    refused.open = |owners, _| {
        owners.opened.lock().unwrap().push("refused".into());
        let late = SandboxStoreError::Unavailable("fixture deadline".into());
        Box::pin(async move { Err(ApplyError::Domain(late)) })
    };
    let saved = store.save_agent(5, &next, REPAIRS, refused).await;
    assert_eq!(text(saved), "fixture deadline");
    let mut failed = owned(&owners);
    failed.open = |owners, _| {
        owners.opened.lock().unwrap().push("failed".into());
        Box::pin(async move { Err(ApplyError::Driver(Error::custom("fixture"))) })
    };
    text(store.save_agent(5, &next, REPAIRS, failed).await);
    assert_eq!(*owners.opened.lock().unwrap(), ["refused", "failed"]);
    assert_eq!(traffic(&commands), ["find agents", "find agents"]);
}

#[tokio::test]
async fn a_failed_round_keeps_its_error() {
    let (stored, next) = versions();
    for (code, duplicate) in [(11000, true), (8, false)] {
        for scoped in [true, false] {
            let fail = move |name: &str, target: &str| {
                (name == "update" && target == "agents").then(|| failure(code, false))
            };
            let (store, owners, commands) = store(Some(stored.clone()), fail).await;
            let owner = OwnerScope {
                scoped,
                ..owned(&owners)
            };
            let saved = store.save_agent(5, &next, REPAIRS, owner).await;
            if duplicate {
                assert_eq!(saved, Err(SandboxStoreError::Duplicate));
            } else {
                assert!(text(saved).contains("fixture"));
            }
            // A failed round is aborted. A plain update has no transaction.
            let last = if scoped { "abort" } else { "update agents" };
            assert_eq!(traffic(&commands).last().unwrap(), last);
        }
    }
}

#[tokio::test]
async fn a_commit_without_a_reply_is_reported_and_never_repeated() {
    let (stored, next) = versions();
    for label in [None, Some("UnknownTransactionCommitResult")] {
        let lost = move |name: &str, _: &str| {
            let labels: Vec<_> = label.into_iter().collect();
            (name == "commitTransaction").then(
                || doc! {"ok": 0, "code": 8, "codeName": "Fixture", "errmsg": "fixture", "errorLabels": labels},
            )
        };
        let (store, owners, commands) = store(Some(stored.clone()), lost).await;
        let saved = store.save_agent(5, &next, REPAIRS, owned(&owners)).await;
        assert!(text(saved).contains("fixture"));
        let steps = traffic(&commands);
        let writes = steps.iter().filter(|step| *step == "update agents");
        assert_eq!(
            (writes.count(), owners.opened.lock().unwrap().len()),
            (1, 1)
        );
    }
}

#[tokio::test]
async fn a_save_that_replaced_nothing_names_the_reason() {
    let (stored, next) = versions();
    let unknown = doc! { "document_schema_version": 9_i64 };
    let version = doc! { "document_schema_version": 1_i64 };
    for (row, conflict) in [
        (Some(version), Some(true)),
        (None, Some(false)),
        (Some(unknown), None),
    ] {
        let reads = Mutex::new(0);
        let stored = agent_document(&stored).unwrap();
        let answer = move |name: &str, target: &str| match (name, target) {
            ("update", "agents") => Some(matched(0)),
            ("find", "agents") => {
                let mut reads = reads.lock().unwrap();
                *reads += 1;
                let first = *reads == 1;
                Some(found(if first {
                    Some(stored.clone())
                } else {
                    row.clone()
                }))
            }
            _ => None,
        };
        let (store, owners, commands) = store(None, answer).await;
        let saved = store.save_agent(5, &next, REPAIRS, owned(&owners)).await;
        match conflict {
            Some(true) => assert_eq!(saved, Err(SandboxStoreError::Conflict)),
            Some(false) => assert_eq!(saved, Err(SandboxStoreError::NotFound)),
            None => assert!(
                matches!(saved, Err(SandboxStoreError::Corrupt(_))),
                "{saved:?}"
            ),
        }
        assert_eq!(
            traffic(&commands)[2..],
            ["update agents", "commit", "find agents"]
        );
    }
}
