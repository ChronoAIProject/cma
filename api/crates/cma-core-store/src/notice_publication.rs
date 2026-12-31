//! The owner transaction lends its session and publication records to an optional sink.

use futures_util::future::BoxFuture;
use layer2_core::{
    sandbox::{Agent, AgentLogEntry, AgentStatus, Sandbox},
    AgentId, SubjectId,
};
use mongodb::ClientSession;

/// The identity and status from the fenced Agent pre-image.
pub struct AgentNoticeBefore {
    pub id: AgentId,
    pub owner: SubjectId,
    pub status: AgentStatus,
}

/// The actual rows used by the transaction's existing guarded writes.
pub enum NoticePublication<'a> {
    SandboxPause {
        before: &'a Sandbox,
        after: &'a Sandbox,
        operation: &'a str,
        retained_origin: Option<&'a str>,
    },
    RuntimeUpdate {
        before: &'a Sandbox,
        after: &'a Sandbox,
        operation: &'a str,
        rollback: bool,
    },
    AgentLogs {
        before: AgentNoticeBefore,
        after: &'a Agent,
        new_entries: &'a [AgentLogEntry],
    },
}

/// A driver error participates in the producer's abort and retry path.
pub trait NoticePublicationSink: Send + Sync {
    fn stage<'a>(
        &'a self,
        session: &'a mut ClientSession,
        publication: NoticePublication<'a>,
    ) -> BoxFuture<'a, mongodb::error::Result<()>>;
}
