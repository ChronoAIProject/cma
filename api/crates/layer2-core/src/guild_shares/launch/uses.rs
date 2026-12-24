//! One record for each run key Guild presents for a share. It is the answer
//! that key gets from then on, whatever became of the attempt.
use super::{GuildLaunchGrant, GuildLaunchGrantId, GuildLaunchUseId, GuildShareError};
use crate::{
    guild_shares::{GuildShare, GuildShareId},
    ids::{AgentCommandId, AgentResponseId},
    sandbox::agent_io::{AdmittedAgentCommand, AgentResponseStatus},
    AgentId, SubjectId,
};
use serde::{Deserialize, Serialize};
use std::time::{Duration, UNIX_EPOCH};

pub const MAX_USE_KEY_BYTES: usize = 255;
/// A refusal given before any command existed costs Guild nothing to cause,
/// so a share keeps only this many of them.
pub const REFUSALS_KEPT: usize = 500;
/// Such a refusal stands at least this long. A key presented again within
/// a day gets the answer it got, however many other keys came in between.
pub const REFUSAL_KEPT_SECONDS: u64 = 86_400;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GuildLaunchUseState {
    /// A command waits in the Agent's queue. Nothing has started or been counted.
    Admitted,
    /// The command took its own turn, and the grant counted it.
    Started,
    /// The turn it started finished by itself.
    Ended,
    /// The turn it started was interrupted.
    Stopped,
    /// Nothing started and nothing will. `refusal` says why.
    Refused,
}

impl GuildLaunchUseState {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Admitted => "admitted",
            Self::Started => "started",
            Self::Ended => "ended",
            Self::Stopped => "stopped",
            Self::Refused => "refused",
        }
    }

    /// Whether the share is still held by this use.
    pub const fn open(self) -> bool {
        matches!(self, Self::Admitted | Self::Started)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GuildLaunchUse {
    pub use_id: GuildLaunchUseId,
    pub owner: SubjectId,
    /// Absent when the share had no grant to refuse under.
    pub grant_id: Option<GuildLaunchGrantId>,
    pub share_id: GuildShareId,
    pub agent_id: AgentId,
    pub use_key: String,
    /// Present once a command was admitted for this key.
    pub command_id: Option<AgentCommandId>,
    pub response_id: Option<AgentResponseId>,
    /// The turn this use started. One use starts at most one.
    pub turn_sequence: Option<u64>,
    pub state: GuildLaunchUseState,
    /// A stable code, present exactly when the state is `refused`.
    pub refusal: Option<String>,
    pub admitted_at: String,
    pub started_at: Option<String>,
    pub settled_at: Option<String>,
}

pub fn valid_use_key(key: &str) -> bool {
    !key.is_empty() && key.len() <= MAX_USE_KEY_BYTES && key.bytes().all(|b| b.is_ascii_graphic())
}

impl GuildLaunchUse {
    /// A final answer given before any command existed.
    pub fn refused(
        share: &GuildShare,
        grant: Option<&GuildLaunchGrant>,
        use_key: &str,
        refusal: &str,
        at: &str,
    ) -> Self {
        Self {
            use_id: GuildLaunchUseId::generate(),
            owner: share.owner.clone(),
            grant_id: grant.map(|grant| grant.grant_id.clone()),
            share_id: share.share_id.clone(),
            agent_id: share.current_agent_id.clone(),
            use_key: use_key.to_owned(),
            command_id: None,
            response_id: None,
            turn_sequence: None,
            state: GuildLaunchUseState::Refused,
            refusal: Some(refusal.to_owned()),
            admitted_at: at.to_owned(),
            started_at: None,
            settled_at: Some(at.to_owned()),
        }
    }

    /// The record written with the command it stands for.
    pub fn admitted(
        use_id: GuildLaunchUseId,
        grant: &GuildLaunchGrant,
        use_key: &str,
        command_id: AgentCommandId,
        response_id: AgentResponseId,
        at: &str,
    ) -> Self {
        Self {
            use_id,
            owner: grant.owner.clone(),
            grant_id: Some(grant.grant_id.clone()),
            share_id: grant.share_id.clone(),
            agent_id: grant.agent_id.clone(),
            use_key: use_key.to_owned(),
            command_id: Some(command_id),
            response_id: Some(response_id),
            turn_sequence: None,
            state: GuildLaunchUseState::Admitted,
            refusal: None,
            admitted_at: at.to_owned(),
            started_at: None,
            settled_at: None,
        }
    }

    /// A refusal that never had a command. These alone are ever forgotten:
    /// every other record stands for a command that exists.
    pub fn bare_refusal(&self) -> bool {
        self.state == GuildLaunchUseState::Refused && self.command_id.is_none()
    }

    /// Bare refusals of the share recorded before this stamp have stood
    /// long enough to make room for this one.
    pub fn outlasts(&self) -> Option<String> {
        let at = crate::seconds_from_rfc3339(&self.admitted_at)?;
        let before = at.checked_sub(REFUSAL_KEPT_SECONDS)?;
        Some(crate::rfc3339_at(UNIX_EPOCH + Duration::from_secs(before)))
    }

    pub fn validate(&self) -> Result<(), GuildShareError> {
        let started = matches!(
            self.state,
            GuildLaunchUseState::Started
                | GuildLaunchUseState::Ended
                | GuildLaunchUseState::Stopped
        );
        let commanded = self.command_id.is_some();
        if !crate::document_artifacts::valid_id(self.use_id.as_str(), "glu_")
            || !crate::document_artifacts::valid_id(self.share_id.as_str(), "gsh_")
            || self.owner.as_str().is_empty()
            || self.agent_id.as_str().is_empty()
            || !valid_use_key(&self.use_key)
            || commanded != self.response_id.is_some()
            || (self.state != GuildLaunchUseState::Refused && !commanded)
            || (commanded && self.grant_id.is_none())
            || started != self.turn_sequence.is_some()
            || started != self.started_at.is_some()
            || (self.state == GuildLaunchUseState::Refused) != self.refusal.is_some()
            || self.state.open() != self.settled_at.is_none()
        {
            return Err(GuildShareError::Unavailable);
        }
        Ok(())
    }

    /// What this use became once its command reached `command`'s state, or
    /// `None` while the command is still waiting or running. A command that
    /// never took a turn started nothing; a turn that was cut short was
    /// stopped; any other outcome is the turn's own end.
    pub fn settled(&self, command: &AdmittedAgentCommand, at: &str) -> Option<Self> {
        if !self.state.open()
            || self.command_id.as_ref() != Some(&command.receipt.envelope.command_id)
            || !command.status.is_terminal()
        {
            return None;
        }
        let mut next = self.clone();
        next.settled_at = Some(at.to_owned());
        match (self.state, command.status) {
            (GuildLaunchUseState::Started, AgentResponseStatus::Cancelled) => {
                next.state = GuildLaunchUseState::Stopped;
            }
            (GuildLaunchUseState::Started, _) => next.state = GuildLaunchUseState::Ended,
            _ => {
                next.state = GuildLaunchUseState::Refused;
                next.refusal = Some(
                    command
                        .work
                        .failure
                        .as_ref()
                        .and_then(|failure| serde_json::to_value(failure.code).ok())
                        .and_then(|code| code.as_str().map(str::to_owned))
                        .unwrap_or_else(|| "command_not_started".to_owned()),
                );
            }
        }
        Some(next)
    }
}

/// Failures are `GuildShareError::Unavailable`: the answer is unknown and
/// nothing may be assumed from it. Admitting and starting a use are not
/// here: they are written with the command, by the store that owns it.
#[async_trait::async_trait]
pub trait GuildLaunchUseStore: Send + Sync {
    async fn for_key(
        &self,
        share: &GuildShareId,
        use_key: &str,
    ) -> Result<Option<GuildLaunchUse>, GuildShareError>;
    /// The share's one use that has not settled, if any.
    async fn open(&self, share: &GuildShareId) -> Result<Option<GuildLaunchUse>, GuildShareError>;
    /// Records a refusal unless the key already has a record, and returns
    /// the record that stands for the key afterwards.
    ///
    /// A share that already holds `REFUSALS_KEPT` bare refusals drops its
    /// oldest one if that has stood for `REFUSAL_KEPT_SECONDS`. If none
    /// has, nothing is recorded and the call fails: the key has no answer
    /// yet and may be presented again.
    async fn refuse(&self, refused: &GuildLaunchUse) -> Result<GuildLaunchUse, GuildShareError>;
    /// Replaces an open use with its settled form, if it is still open.
    async fn settle(&self, settled: &GuildLaunchUse) -> Result<(), GuildShareError>;
    /// The uses recorded under `grant`, in the order of their ids, after
    /// the use `after`.
    async fn list(
        &self,
        grant: &GuildLaunchGrantId,
        after: Option<&GuildLaunchUseId>,
        limit: usize,
    ) -> Result<Vec<GuildLaunchUse>, GuildShareError>;
}

#[cfg(any(test, feature = "test-support"))]
pub use memory::InMemoryGuildLaunchUseStore;

#[cfg(any(test, feature = "test-support"))]
mod memory {
    use super::*;
    use std::sync::Mutex;

    #[derive(Default)]
    pub struct InMemoryGuildLaunchUseStore(Mutex<Vec<GuildLaunchUse>>);

    impl InMemoryGuildLaunchUseStore {
        /// Stands in for the command store, which writes admitted and
        /// started uses in its own transactions.
        pub fn put(&self, row: GuildLaunchUse) {
            let mut rows = self.0.lock().unwrap();
            rows.retain(|other| other.use_id != row.use_id);
            rows.push(row);
        }

        pub fn rows(&self) -> Vec<GuildLaunchUse> {
            self.0.lock().unwrap().clone()
        }

        fn find(
            &self,
            matches: impl Fn(&GuildLaunchUse) -> bool,
        ) -> Result<Option<GuildLaunchUse>, GuildShareError> {
            let rows = self.0.lock().map_err(|_| GuildShareError::Unavailable)?;
            Ok(rows.iter().find(|row| matches(row)).cloned())
        }
    }

    #[async_trait::async_trait]
    impl GuildLaunchUseStore for InMemoryGuildLaunchUseStore {
        async fn for_key(
            &self,
            share: &GuildShareId,
            use_key: &str,
        ) -> Result<Option<GuildLaunchUse>, GuildShareError> {
            self.find(|row| &row.share_id == share && row.use_key == use_key)
        }

        async fn open(
            &self,
            share: &GuildShareId,
        ) -> Result<Option<GuildLaunchUse>, GuildShareError> {
            self.find(|row| &row.share_id == share && row.state.open())
        }

        async fn refuse(
            &self,
            refused: &GuildLaunchUse,
        ) -> Result<GuildLaunchUse, GuildShareError> {
            refused.validate()?;
            let mut rows = self.0.lock().map_err(|_| GuildShareError::Unavailable)?;
            if let Some(existing) = rows
                .iter()
                .find(|row| row.share_id == refused.share_id && row.use_key == refused.use_key)
            {
                return Ok(existing.clone());
            }
            let bare =
                |row: &GuildLaunchUse| row.share_id == refused.share_id && row.bare_refusal();
            if rows.iter().filter(|row| bare(row)).count() >= REFUSALS_KEPT {
                let before = refused.outlasts().ok_or(GuildShareError::Unavailable)?;
                let oldest = rows
                    .iter()
                    .filter(|row| bare(row) && row.admitted_at < before)
                    .min_by(|a, b| a.admitted_at.cmp(&b.admitted_at))
                    .map(|row| row.use_id.clone())
                    .ok_or(GuildShareError::Unavailable)?;
                rows.retain(|row| row.use_id != oldest);
            }
            rows.push(refused.clone());
            Ok(refused.clone())
        }

        async fn settle(&self, settled: &GuildLaunchUse) -> Result<(), GuildShareError> {
            settled.validate()?;
            let mut rows = self.0.lock().map_err(|_| GuildShareError::Unavailable)?;
            if let Some(row) = rows
                .iter_mut()
                .find(|row| row.use_id == settled.use_id && row.state.open())
            {
                *row = settled.clone();
            }
            Ok(())
        }

        async fn list(
            &self,
            grant: &GuildLaunchGrantId,
            after: Option<&GuildLaunchUseId>,
            limit: usize,
        ) -> Result<Vec<GuildLaunchUse>, GuildShareError> {
            let rows = self.0.lock().map_err(|_| GuildShareError::Unavailable)?;
            let mut rows: Vec<_> = rows
                .iter()
                .filter(|row| {
                    row.grant_id.as_ref() == Some(grant)
                        && after.is_none_or(|after| row.use_id.as_str() > after.as_str())
                })
                .cloned()
                .collect();
            rows.sort_by(|a, b| a.use_id.as_str().cmp(b.use_id.as_str()));
            rows.truncate(limit);
            Ok(rows)
        }
    }
}
