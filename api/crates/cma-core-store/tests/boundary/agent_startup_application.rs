//! What the application of a test lends to a startup. Every step leaves its name in the store.
use super::agent_startup_projection::{AgentRows, StartedStore, AT};
use cma_core_store::{
    agent_commands::ApplyError as CommandApplyError,
    agent_log_segments::{
        startup_failure::{
            application::{
                AgentProof, ClaimedRows, ParentHold, ReadParents, StartingLog, StartupEnd,
            },
            attempt::{ReadSessions, WriteSessions},
            claim::{StartupCommandWitness, StartupHierarchy},
            lineage::LineageSteps,
            notice::publication::{NoticeSteps, SignInRows},
            projection::FailureReads,
            reservation::HoldSteps,
            settlement::FailureSteps,
        },
        TransactionLogError,
    },
    agent_log_storage::summary::LogSummary,
    guarded::GuardedWriteError,
    sandbox_storage::{event_append::EventAppendError, sandbox_records::SandboxRowSchema},
    transaction_terminal::{AdmittedTransaction, GuardedSession},
};
use futures_util::future::BoxFuture;
use layer2_core::{
    sandbox::{
        agent_io::{
            AdmissionReceipt, CommandFailure, CommandFailureCode, TriggerFirstMessageBinding,
        },
        store::SandboxStoreError,
        Agent, AgentLogEntry, Sandbox, SandboxEvent, SandboxEventKind,
    },
    SandboxId,
};
use mongodb::{bson::Document, ClientSession};
use tokio::time::Instant;

type Answer<'a, T, E> = BoxFuture<'a, Result<T, E>>;

/// A Sandbox is only written here, so its row is never decoded.
const SANDBOX_ROWS: SandboxRowSchema = SandboxRowSchema {
    version: |_| 1,
    read: |_| Err("unread".into()),
    take: |_| Err("unread".into()),
    hydrate: |_, _| Ok(()),
    add_generation: |_, _| Ok(()),
    generation_matches: |_, _| Ok(true),
    quarantined: |_| false,
    detached_home: |_, _| Ok(()),
};

pub(super) fn read_binding<'a>(
    store: &'a StartedStore,
    _: &'a Agent,
    _: &'a mut ClientSession,
) -> Answer<'a, Option<TriggerFirstMessageBinding>, SandboxStoreError> {
    Box::pin(async move {
        store.base.effect("binding");
        Ok(store.binding.clone())
    })
}

fn complete_log<'a>(
    store: &'a StartedStore,
    agent: &'a Agent,
    _: &'a mut ClientSession,
) -> Answer<'a, (LogSummary, Vec<AgentLogEntry>), TransactionLogError> {
    Box::pin(async move {
        assert_eq!(agent.conversation.last_seq, store.entries.len() as u64);
        store.base.effect("scan");
        let summary = LogSummary {
            entry_count: store.entries.len() as u64,
            encoded_bytes: 100,
            ..LogSummary::default()
        };
        Ok((summary, store.entries.clone()))
    })
}

pub(super) fn append_event<'a>(
    store: &'a StartedStore,
    _: &'a mut ClientSession,
    sandbox: &'a SandboxId,
    at: String,
    kind: SandboxEventKind,
) -> Answer<'a, SandboxEvent, EventAppendError> {
    Box::pin(async move {
        store.base.effect("event");
        Ok(SandboxEvent {
            sandbox_id: sandbox.clone(),
            seq: 5,
            appended_at: at,
            kind,
        })
    })
}

pub(super) fn record_saved<'a>(
    store: &'a StartedStore,
    _: &'a mut ClientSession,
    sandbox: &'a Sandbox,
    expected_revision: u64,
) -> Answer<'a, (), EventAppendError> {
    Box::pin(async move {
        assert_eq!(sandbox.revision, expected_revision + 1);
        store.base.effect("usage");
        Ok(())
    })
}

fn read_command<'a>(
    store: &'a StartedStore,
    _: &'a Document,
    _: &'a Agent,
    _: &'a mut ClientSession,
) -> Answer<'a, StartupCommandWitness, GuardedWriteError> {
    Box::pin(async move {
        Ok(StartupCommandWitness {
            receipt: store.command.as_ref().map(|(receipt, _)| receipt.clone()),
            hold: None,
            pending: store.pending,
        })
    })
}

fn fail_command<'a>(
    store: &'a StartedStore,
    _: &'a mut ClientSession,
    fence: u64,
    command: &'a AdmissionReceipt,
    hold: Option<&'a str>,
    failure: &'a CommandFailure,
) -> Answer<'a, (), CommandApplyError> {
    Box::pin(async move {
        let (receipt, _) = store.command.as_ref().expect("a claimed command");
        assert_eq!((fence, command, hold), (1, receipt, None));
        assert_eq!(failure.code, CommandFailureCode::AgentUnavailable);
        assert_eq!(failure.at, AT);
        store.base.effect("settle");
        Ok(())
    })
}

fn command_failed<'a>(
    store: &'a StartedStore,
    _: &'a mut ClientSession,
    startup: &'a Document,
    fence: u64,
    command: &'a AdmissionReceipt,
    hold: Option<&'a str>,
    failure: &'a CommandFailure,
) -> Answer<'a, bool, CommandApplyError> {
    Box::pin(async move {
        let (receipt, failed) = store.command.as_ref().expect("a claimed command");
        assert_eq!(startup.get_str("op_id").unwrap(), "start-test");
        assert_eq!((fence, command, hold), (1, receipt, None));
        assert_eq!(failure.at, AT);
        store.base.effect("command");
        Ok(*failed)
    })
}

/// Take the parents of the next read.
async fn next_parents(
    store: &StartedStore,
    read: &'static str,
) -> Result<Option<StartupHierarchy>, GuardedWriteError> {
    store.base.effect(read);
    Ok(store.parents.lock().unwrap().pop())
}

fn parent_hold(read: ReadParents<StartedStore>) -> ParentHold<StartedStore> {
    ParentHold {
        read,
        fence_receiver: |store, _, _, _, _| {
            Box::pin(async move {
                store.base.effect("fence");
                Ok(store.held.0)
            })
        },
        pin: |store, _, _| {
            Box::pin(async move {
                store.base.effect("pin");
                Ok(store.held.1)
            })
        },
    }
}

fn open_session<'a>(
    store: &'a StartedStore,
    member: &'a str,
    _: Instant,
    operation: &'static str,
) -> Answer<'a, (GuardedSession, Option<AdmittedTransaction>), SandboxStoreError> {
    Box::pin(async move {
        assert_eq!(member, "holder");
        store.base.effect(operation);
        tokio::time::sleep(store.admission).await;
        let session = store.base.client.start_session().await.unwrap();
        Ok((GuardedSession::new(session, false), None))
    })
}

fn in_publication_scope<'a, T: Send + 'static>(
    store: &'a StartedStore,
    work: BoxFuture<'a, T>,
) -> BoxFuture<'a, T> {
    Box::pin(async move {
        store.base.effect("publication");
        work.await
    })
}

pub(super) fn read_sessions<R: Send + 'static>() -> ReadSessions<StartedStore, AgentRows, R> {
    ReadSessions {
        cleanup: |store| &store.cleanup,
        on_client: StartedStore::on_client,
        logs: StartedStore::logs,
        publication_scope: in_publication_scope,
    }
}

pub(super) fn write_sessions<W, R>() -> WriteSessions<StartedStore, AgentRows, W, R>
where
    W: Send + 'static,
    R: Send + 'static,
{
    WriteSessions {
        open_session,
        publication_scope: in_publication_scope,
        read_back: read_sessions(),
    }
}

pub(super) fn claimed_rows() -> ClaimedRows<StartedStore> {
    ClaimedRows {
        agent: AgentProof {
            check_skills: |_, _| Ok(()),
            read_binding,
        },
        parents: parent_hold(|store, _, _| Box::pin(next_parents(store, "parents"))),
    }
}

pub(super) fn startup_end() -> StartupEnd<StartedStore> {
    StartupEnd {
        read_command,
        complete_log,
        append_event,
        fail_command,
    }
}

pub(super) fn starting_log(store: &StartedStore) -> StartingLog<'_, StartedStore, AgentRows> {
    StartingLog {
        store: store.logs(),
        complete: complete_log,
    }
}

pub(super) fn hold_steps() -> HoldSteps<StartedStore> {
    HoldSteps {
        claimed: claimed_rows(),
        complete_log,
    }
}

pub(super) fn failure_steps() -> FailureSteps<StartedStore> {
    FailureSteps {
        claimed: claimed_rows(),
        end: startup_end(),
        command_failed,
    }
}

pub(super) fn failure_reads() -> FailureReads<StartedStore> {
    FailureReads {
        read_binding,
        read_command,
        command_failed,
    }
}

pub(super) fn lineage_steps() -> LineageSteps<StartedStore> {
    LineageSteps {
        open_session,
        check_skills: |_, _| Ok(()),
        parents: parent_hold(|store, _, _| Box::pin(next_parents(store, "found parents"))),
        end: startup_end(),
    }
}

pub(super) fn notice_steps() -> NoticeSteps<StartedStore> {
    NoticeSteps {
        open_session,
        claimed: claimed_rows(),
        read_command,
        complete_log,
        sandbox_rows: SANDBOX_ROWS,
        record_saved,
    }
}

pub(super) fn sign_in_rows(store: &StartedStore) -> SignInRows<'_, StartedStore, AgentRows> {
    SignInRows {
        store: store.logs(),
        schema: SANDBOX_ROWS,
        record_saved,
    }
}
