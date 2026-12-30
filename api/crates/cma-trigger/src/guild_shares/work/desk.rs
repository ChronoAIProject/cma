//! Where a workspace hands out its work and hears of it. What can be asked
//! there, and what it can answer. How the workspace is reached is known
//! below this layer.
use super::{
    runs::{GuildRun, GuildRunHold, GuildTokens},
    task::GuildTask,
    values::GuildWantedValue,
};
use async_trait::async_trait;
use std::{fmt, time::Duration};

/// Why a workspace does not give the work under this asking. Asking again
/// the same way changes none of them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuildTakeRefusal {
    /// Someone else has the work, or the Agent is not one it is for.
    NotOffered,
    /// The work was given under this asking and has ended since.
    Over,
    /// Those who run the workspaces' service have stopped the workspace.
    WorkspaceStopped,
    /// A limit of the workspace stands in the way.
    Limit,
    /// The workspace is gone, or no longer lets this service work there.
    NotConnected,
    /// Refused for a reason this service does not tell apart.
    Other,
}

impl GuildTakeRefusal {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::NotOffered => "not_offered",
            Self::Over => "over",
            Self::WorkspaceStopped => "workspace_stopped",
            Self::Limit => "limit",
            Self::NotConnected => "not_connected",
            Self::Other => "other",
        }
    }
}

/// What came of asking for work.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GuildTakeAnswer {
    /// The workspace gave the work, now or when it was first asked under
    /// the same key.
    Taken {
        hold: GuildRunHold,
        task: Box<GuildTask>,
    },
    Refused(GuildTakeRefusal),
    /// Nothing is known: not reached, not answered in time, not
    /// understood, or told to wait, at least as long as it said.
    Later(Option<Duration>),
}

/// What came of telling a workspace that work is still held.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuildKeepAnswer {
    /// The workspace counts the work as held, and waits anew.
    Kept,
    /// The workspace no longer counts the work as held, and never will
    /// again.
    Over,
    /// Nothing is known, as for asking.
    Later(Option<Duration>),
}

/// How held work is given up, as the workspace is told it.
#[derive(Clone, PartialEq, Eq)]
pub enum GuildEnding {
    /// The work is done. `answer` is all the workspace is told of it in
    /// words. `values` is what it asked for besides, by name, written as
    /// it leaves: `None` when the turn gave no set that was taken.
    Done {
        answer: String,
        values: Option<String>,
    },
    /// Another attempt may do better.
    GivenBack {
        why: &'static str,
        counts: bool,
    },
    /// It went wrong.
    Failed {
        code: String,
        what: &'static str,
        again: bool,
    },
    /// Nothing can happen until a person acts. `why` says what is missing.
    Waiting {
        why: &'static str,
    },
    /// Nothing can happen until work that came of this work has closed.
    WaitingForWork,
    WaitingForAnswer {
        ask_id: String,
    },
}

impl GuildEnding {
    /// The name the ending is counted under.
    pub const fn kind(&self) -> &'static str {
        match self {
            Self::Done { .. } => "done",
            Self::GivenBack { .. } => "given_back",
            Self::Failed { .. } => "failed",
            Self::Waiting { .. } => "waiting",
            Self::WaitingForWork => "waiting_for_work",
            Self::WaitingForAnswer { .. } => "waiting_for_answer",
        }
    }
}

/// An answer is the Agent's own text and is not shown here.
impl fmt::Debug for GuildEnding {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.kind())
    }
}

/// What came of telling a workspace how held work ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuildEndAnswer {
    /// The workspace has it.
    Accepted,
    /// The workspace no longer counts the work as held: there is nobody to
    /// tell.
    Over,
    /// The key was used to tell something else. A new key is needed.
    KeyUsed,
    /// Refused for good, in a way telling it again would not change.
    Refused,
    /// Not taken as done while work that came of this work is open.
    /// Telling it again would not change that either.
    Unfinished,
    /// Not taken for a value that went with it, or for the lack of one.
    /// Telling it again would not change that either.
    Unvalued,
    /// Nothing is known, as for asking.
    Later(Option<Duration>),
}

/// One page of the work a workspace has open for this service's Agents.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GuildOpenWork {
    /// Work items, each with the workspace's ids of the Agents it is for.
    pub items: Vec<(String, Vec<String>)>,
    /// Where the next page begins, when there is one.
    pub next: Option<String>,
}

/// Only a confirmed id may be used to wait for an answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GuildQuestionReply {
    Posted(String),
    Limit,
    Refused,
    Over,
    Later(Option<Duration>),
}

/// What a workspace asks for with work that is held, as it stands now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GuildWantedAnswer {
    /// The values it asks for, as it lists them. None when it asks for
    /// none.
    Listed(Vec<GuildWantedValue>),
    /// The workspace no longer lets the Agent read the work.
    Over,
    /// Nothing is known.
    Later,
}

/// Where work is asked for and given up. Every call is safe to make again
/// with the key it was first made with: the workspace answers as it did.
#[async_trait]
pub trait GuildWorkDesk: Send + Sync {
    /// Asks for the work `run` records, as the Agent it is listed as.
    async fn take(&self, run: &GuildRun) -> GuildTakeAnswer;
    /// Prepare the exact request for durable replay. The recipient comes
    /// only from the workspace that gave the work.
    // formal: no decision — Return the fixed default desk refusal.
    async fn prepare_question(
        &self,
        _run: &GuildRun,
        _text: &str,
    ) -> Result<String, GuildTakeRefusal> {
        Err(GuildTakeRefusal::Other)
    }
    // formal: no decision — Return the fixed default desk refusal.
    async fn post_question(&self, _run: &GuildRun, _request: &str) -> GuildQuestionReply {
        GuildQuestionReply::Refused
    }
    /// The values the workspace asks for with the work `run` holds, read
    /// as the Agent it is listed as.
    async fn wanted(&self, _run: &GuildRun) -> GuildWantedAnswer {
        GuildWantedAnswer::Later
    }
    /// Says that the work is still held. `progress` is one fixed word.
    async fn keep(&self, run: &GuildRun, progress: &'static str) -> GuildKeepAnswer;
    /// Says how the work ended, under `key`.
    async fn end(
        &self,
        run: &GuildRun,
        key: &str,
        ending: &GuildEnding,
        tokens: Option<GuildTokens>,
    ) -> GuildEndAnswer;
    /// Whether the workspace is stopped by those who run its service.
    /// `None` when that is not known.
    async fn stopped(&self, guild_workspace_id: &str) -> Option<bool>;
    /// The work open to any of this service's Agents in the workspace,
    /// from `after` on. `None` when that is not known.
    async fn open_work(
        &self,
        guild_workspace_id: &str,
        after: Option<&str>,
    ) -> Option<GuildOpenWork>;
}

/// Takes what looks like a credential out of text before it leaves for a
/// workspace.
#[async_trait]
pub trait GuildScreen: Send + Sync {
    /// `text` with every such part replaced, or `None` when the text
    /// could not be looked through. Then none of it may leave.
    async fn screened(&self, text: &str) -> Option<String>;
}
