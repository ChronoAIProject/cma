//! One question per turn. The caller can repeat it, but cannot choose
//! a workspace, recipient, ticket, or the identity used to speak there.
use super::{ending, GuildRun, GuildRunChange, GuildRunPhase, GuildRunner, Next, PAUSE};
use crate::guild_shares::{
    launch::{GuildLaunchOutcome, GuildLaunchUseState},
    work::{
        task_parts::QUESTION_BYTES, waits::GuildAccessAsked, GuildQuestion,
        GuildQuestionReply as Reply, GuildQuestionState as State, GuildRunEnd, GuildTakeRefusal,
        GuildTurnLeft,
    },
    GuildShareError, GuildShareId,
};
use crate::rules::{
    guild_question_held_back, guild_question_hold, guild_question_replay, guild_question_scope,
    guild_question_text_valid, guild_ticket_need, same_command_fingerprint,
    GuildQuestionObservation, GuildQuestionReplayError, GuildQuestionTarget, GuildTicketNeed,
    GuildTicketWait,
};
use layer2_core::guild_shares::work::{
    GuildQuestionCaller, GuildQuestionError as Error, GuildQuestionTool,
};
use sha2::{Digest, Sha256};

impl GuildRun {
    /// A correlation label, never authority. A delayed call must not
    /// attach to a later turn of this Agent, even on the same item.
    pub(super) fn question_reference(&self) -> String {
        let hash = Sha256::digest(self.ask_key.as_bytes());
        format!("{}.{:x}", self.share_id, hash)
    }
}

impl GuildQuestion {
    fn result(&self) -> Result<(), Error> {
        match self.state {
            State::Posted(_) => Ok(()),
            State::Pending(_) => Err(Error::Pending),
            State::Refused => Err(Error::Refused),
            State::Screen => Err(Error::Screen),
            State::Limit => Err(Error::Limit),
            State::Over => Err(Error::Lost),
        }
    }
}

impl GuildRunner {
    async fn check_question(
        &self,
        caller: &GuildQuestionCaller,
        run: &GuildRun,
    ) -> Result<GuildLaunchOutcome, Error> {
        let hold = run.hold.as_ref().ok_or(Error::OutsideTurn)?;
        if !guild_question_hold(run.phase == GuildRunPhase::Held, run.halted, hold.fence) {
            return Err(Error::OutsideTurn);
        }
        let turn = self.turns.active(caller).await?.ok_or(Error::OutsideTurn)?;
        let outcome = self.outcome(run, hold).await?.ok_or(Error::OutsideTurn)?;
        let record = &outcome.record;
        if !guild_question_scope(
            GuildQuestionTarget {
                owner: caller.owner.as_str(),
                agent: caller.agent_id.as_str(),
                share: run.share_id.as_str(),
                run: &hold.run_id,
                turn,
            },
            GuildQuestionObservation {
                owner: record.owner.as_str(),
                agent: record.agent_id.as_str(),
                share: record.share_id.as_str(),
                run: &record.use_key,
                turn: record.turn_sequence,
                started: record.state == GuildLaunchUseState::Started,
                stopped: outcome.stop.is_some(),
            },
        ) {
            return Err(Error::OutsideTurn);
        }
        if !self
            .launches
            .permits_question(record, &run.guild_workspace_id)
            .await?
        {
            return Err(Error::GrantEnded);
        }
        Ok(outcome)
    }

    /// A final response replaces the request before we acknowledge it.
    /// A crash on either side of the write leaves a replayable record.
    async fn deliver(
        &self,
        run: &GuildRun,
        question: &GuildQuestion,
    ) -> Result<(GuildQuestion, Option<std::time::Duration>), GuildShareError> {
        let State::Pending(request) = &question.state else {
            return Ok((question.clone(), None));
        };
        let state = match self.desk.post_question(run, request).await {
            Reply::Later(wait) => return Ok((question.clone(), wait)),
            Reply::Over => State::Over,
            Reply::Limit => State::Limit,
            Reply::Refused => State::Refused,
            Reply::Posted(id) => State::Posted(id),
        };
        let receipt = GuildQuestion {
            renew_until: question.renew_until,
            fingerprint: question.fingerprint.clone(),
            state,
        };
        self.changed(run, GuildRunChange::Question(receipt.clone()))
            .await?;
        Ok((receipt, None))
    }

    pub(super) async fn settle_question(
        &self,
        run: &GuildRun,
        outcome: &GuildLaunchOutcome,
        question: &GuildQuestion,
        left: Option<GuildTurnLeft>,
    ) -> Result<Next, GuildShareError> {
        if run.now >= run.held_until() {
            return Ok(Next::Close("over"));
        }
        if run.halted || outcome.stop.is_some() {
            // The stop decides what the workspace is owed. In particular,
            // withdrawal leaves nothing to tell and no question to retry.
            return match ending::decide(outcome, left.as_ref(), run.halted) {
                Some(end) => self.decided(run, end, left).await,
                None => Ok(Next::Close("taken_back")),
            };
        }
        if !self
            .launches
            .permits_question(&outcome.record, &run.guild_workspace_id)
            .await?
        {
            let end = GuildRunEnd::GivenBack {
                why: ending::GRANT_ENDED.into(),
                counts: false,
            };
            return self.decided(run, end, left).await;
        }
        let (receipt, wait) = self.deliver(run, question).await?;
        let posted = match receipt.state {
            State::Posted(ask_id) => Some(ask_id),
            State::Over => return Ok(Next::Close("over")),
            State::Pending(_) => return Ok(Next::Unanswered(wait)),
            State::Limit | State::Screen | State::Refused => None,
        };
        // An answer that comes first starts nothing while the work waits
        // for access: the workspace keeps it for the next turn.
        let access = self.waits_for_access(run, outcome).await?;
        let until = match &access {
            Some(GuildRunEnd::WaitingForAccess { requests }) => {
                self.wait_ends(run, requests).await?
            }
            // Nobody would take the work up again for this Agent.
            Some(ended) => return self.decided(run, ended.clone(), left).await,
            None => run.now,
        };
        // No person can have let the work go on before it waits.
        let begins = GuildTicketWait {
            owed: access.is_some(),
            let_go: false,
            now: run.now,
            until,
        };
        let need = guild_ticket_need(Some(begins), posted.is_some());
        let end = match (need, access, posted) {
            (GuildTicketNeed::Access, Some(access), _) => access,
            (GuildTicketNeed::Answer, _, Some(ask_id)) => GuildRunEnd::WaitingForAnswer { ask_id },
            _ => GuildRunEnd::GivenBack {
                why: ending::QUESTION_FAILED.into(),
                counts: true,
            },
        };
        self.decided(run, end, left).await
    }
}

#[async_trait::async_trait]
impl GuildQuestionTool for GuildRunner {
    async fn ask_question(
        &self,
        caller: &GuildQuestionCaller,
        reference: &str,
        text: &str,
    ) -> Result<(), Error> {
        let (share, _) = reference.split_once('.').ok_or(Error::OutsideTurn)?;
        if !super::work_event_text(share) {
            return Err(Error::OutsideTurn);
        }
        let run = self
            .rows
            .get(&GuildShareId(share.into()))
            .await?
            .ok_or(Error::OutsideTurn)?;
        if reference != run.question_reference() {
            return Err(Error::OutsideTurn);
        }
        let outcome = self.check_question(caller, &run).await?;
        let text = text.trim();
        if !guild_question_text_valid(text.as_bytes()) {
            return Err(Error::Invalid);
        }
        let fingerprint = format!("{:x}", Sha256::digest(text.as_bytes()));
        if let Some(previous) = run.question.as_ref() {
            if !same_command_fingerprint(&previous.fingerprint, &fingerprint) {
                return Err(Error::Conflict);
            }
            return previous.result();
        }
        let asked = match run.can_wait {
            true => self.access.requests.asked(&outcome.record).await?,
            false => Vec::new(),
        };
        let open = asked.iter().any(GuildAccessAsked::open);
        if guild_question_held_back(run.can_wait, open) {
            return Err(Error::AccessOpen);
        }
        let state = match self.screen.screened(text).await {
            Some(clean) if !clean.trim().is_empty() && clean.len() <= QUESTION_BYTES => {
                self.desk.prepare_question(&run, &clean).await.map_or_else(
                    |why| match why {
                        GuildTakeRefusal::Over | GuildTakeRefusal::NotConnected => State::Over,
                        GuildTakeRefusal::Limit => State::Limit,
                        _ => State::Refused,
                    },
                    State::Pending,
                )
            }
            _ => State::Screen,
        };
        // Screening and looking up the recipient can outlive a turn.
        self.check_question(caller, &run).await?;
        let question = GuildQuestion {
            renew_until: run.held_until(),
            fingerprint,
            state,
        };
        let Some(claimed) = self.rows.reserve_question(&run, &question).await? else {
            let latest = self.rows.get(&run.share_id).await?.ok_or(Error::Lost)?;
            let prior = guild_question_replay(
                &run.ask_key,
                &latest.ask_key,
                latest
                    .question
                    .as_ref()
                    .map(|prior| (prior.fingerprint.as_str(), prior)),
                &question.fingerprint,
            )
            .map_err(|error| match error {
                GuildQuestionReplayError::Lost => Error::Lost,
                GuildQuestionReplayError::Conflict => Error::Conflict,
            })?;
            return prior.result();
        };
        let (receipt, wait) = self.deliver(&claimed, &question).await?;
        // The worker holds the lease until the turn ends, even if the
        // workspace already answered. Never pause a running turn.
        let wait = if matches!(receipt.state, State::Over) {
            std::time::Duration::ZERO
        } else {
            wait.unwrap_or(PAUSE)
        };
        self.rows.rest(&claimed, wait, false).await?;
        receipt.result()
    }
}
