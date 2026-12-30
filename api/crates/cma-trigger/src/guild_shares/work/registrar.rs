//! The rounds that keep each workspace told of the shares made with it.
//!
//! What a workspace should be told is worked out, each time a record is
//! taken up, from what is committed then: the share, its grants and the
//! name its owner chose. A call that was lost, or records that changed in
//! another order than the calls went out, are put right the next time the
//! record is taken up. Every replica runs the rounds. A record is worked on
//! under a claim, so two replicas do not tell the workspace the same thing.
//!
//! A share is listed while a grant of its owner speaks for it. It is
//! listed as taking work only while it would start work given to it now:
//! not while launches are off, the grant's starts for the day are used
//! up, the share waits after work it could not start, or work of an
//! earlier grant may not have stopped. It is taken back once no grant of
//! it is in force and none has work that may not have stopped.
//!
//! A share its workspace took off the list unasked is not put back. Its
//! grant ends, and a new one lists it again: see `standing`.
use super::{
    listing::{GuildDirectory, GuildListingNames, GuildRecognition},
    registration::GuildTold,
    roster::GuildRoster,
};
use crate::guild_shares::{
    launch::{
        GuildArchiveTodo, GuildArchiveTodoStore, GuildLaunchEndPhase, GuildLaunchEndingStore,
        GuildLaunchGrant, GuildLaunchGrantStore, GuildLaunchPolicy, GuildLaunchScan, ROUND_ROWS,
    },
    GuildShareError, GuildShareId, GuildShareStore,
};
use std::{
    future::Future,
    sync::{Arc, Mutex},
    time::Duration,
};
use telling::{Told, Wanted};
use tokio::time::Instant;

#[path = "registrar_standing.rs"]
mod standing;
#[path = "registrar_telling.rs"]
mod telling;

/// Time between two looks at the notices that a share is to be taken back.
const NOTICE_PAUSE: Duration = Duration::from_secs(30);
/// How long the workspaces' service is taken to still know this service
/// after it said so, and how soon it is asked again after it did not.
const RECOGNITION_KEPT: Duration = Duration::from_secs(300);
const RECOGNITION_RETRY: Duration = Duration::from_secs(30);

/// What one round met. A round that met nothing read one page of grants
/// and looked for one record that was due.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct GuildRegistrationRound {
    /// Shares given a record because a grant of theirs is active.
    pub enrolled: usize,
    /// Records taken up.
    pub attended: usize,
    pub listed: usize,
    pub withdrawn: usize,
    /// Shares their workspace had taken off its list unasked. Their
    /// grants were ended.
    pub removed: usize,
    /// Notices removed: what they asked for is done or no longer wanted.
    pub discharged: usize,
    /// Records passed over because they, or what is recorded of their
    /// share, could not be read by this version.
    pub unreadable: usize,
    /// Left as it was for a later round: a step failed here, or a
    /// workspace refused or did not answer.
    pub deferred: usize,
    /// No record was taken up, because the workspaces' service does not
    /// know this service or did not say.
    pub unrecognised: bool,
}

pub struct GuildRegistrar {
    shares: Arc<dyn GuildShareStore>,
    grants: Arc<dyn GuildLaunchGrantStore>,
    scan: Arc<dyn GuildLaunchEndingStore>,
    notices: Arc<dyn GuildArchiveTodoStore>,
    names: Arc<dyn GuildListingNames>,
    rows: Arc<dyn GuildRoster>,
    directory: Arc<dyn GuildDirectory>,
    /// The settings a share is judged by before it is listed as taking
    /// work, as they stand in this process.
    policy: GuildLaunchPolicy,
    /// Whether a listing says that the Agent hands in the values a
    /// workspace asks for with work, as this process is set.
    pub(super) values: bool,
    /// Where each scan goes on. Kept by this replica alone: a lost position
    /// only means starting over from the first record.
    grants_from: Mutex<Option<String>>,
    notices_from: Mutex<Option<String>>,
    noticed_at: Mutex<Option<Instant>>,
    /// When the workspaces' service last said whether it knows this
    /// service, and what it said.
    recognition: Mutex<Option<(Instant, bool)>>,
}

fn held<T: Clone>(position: &Mutex<Option<T>>) -> Option<T> {
    position.lock().ok().and_then(|position| position.clone())
}

/// The page's records, with the scan moved on past them. A scan that
/// failed stays where it was.
fn taken<T>(
    position: &Mutex<Option<String>>,
    page: Result<GuildLaunchScan<T>, GuildShareError>,
    round: &mut GuildRegistrationRound,
) -> Vec<T> {
    let Ok(page) = page else {
        round.deferred += 1;
        return Vec::new();
    };
    if let Ok(mut position) = position.lock() {
        *position = page.next;
    }
    round.unreadable += page.unreadable;
    page.rows
}

impl GuildRegistrar {
    #[allow(clippy::too_many_arguments)]
    // formal: no decision — Store the supplied fields and service references.
    pub fn new(
        shares: Arc<dyn GuildShareStore>,
        grants: Arc<dyn GuildLaunchGrantStore>,
        scan: Arc<dyn GuildLaunchEndingStore>,
        notices: Arc<dyn GuildArchiveTodoStore>,
        names: Arc<dyn GuildListingNames>,
        rows: Arc<dyn GuildRoster>,
        directory: Arc<dyn GuildDirectory>,
        policy: GuildLaunchPolicy,
    ) -> Self {
        Self {
            shares,
            grants,
            scan,
            notices,
            names,
            rows,
            directory,
            policy,
            values: false,
            grants_from: Mutex::default(),
            notices_from: Mutex::default(),
            noticed_at: Mutex::default(),
            recognition: Mutex::default(),
        }
    }

    /// Sets whether listings say that Agents hand in the values a
    /// workspace asks for with work. Off, no listing says so, and one
    /// that was told so is told again without it.
    pub fn handing_in_values(mut self, values: bool) -> Self {
        self.values = values;
        self
    }

    /// Rounds until `shutdown` resolves, `pause` apart. Trouble is logged
    /// when it changes, not every round.
    pub async fn run(&self, pause: Duration, shutdown: impl Future<Output = ()>) {
        tokio::pin!(shutdown);
        let mut reported = (0, 0);
        let mut caught_up = false;
        loop {
            caught_up = caught_up || self.catch_up().await;
            let round = tokio::select! {
                biased;
                () = &mut shutdown => return,
                round = self.round() => round,
            };
            let trouble = (round.unreadable, round.deferred);
            if trouble != reported && trouble != (0, 0) {
                tracing::warn!(
                    parent: None,
                    unreadable = round.unreadable,
                    deferred = round.deferred,
                    "guild registration left records for a later round"
                );
            }
            reported = trouble;
            tokio::select! {
                biased;
                () = &mut shutdown => return,
                () = tokio::time::sleep(pause) => {}
            }
        }
    }

    /// Done once when the rounds begin. A listing is told again when its
    /// record is looked at, and a record is looked at when it is due. So
    /// every listing whose record says otherwise of values than this
    /// replica tells is made due now. Whether Agents are listed as
    /// handing values in changes with a restart, and reaches every
    /// workspace when the last replica has restarted, not a day later.
    pub async fn catch_up(&self) -> bool {
        self.rows.hasten_unlike(self.values).await.is_ok()
    }

    /// One page of active grants, one page of notices when it is time for
    /// them, and then the records that are due, at most `ROUND_ROWS`.
    pub async fn round(&self) -> GuildRegistrationRound {
        let mut round = GuildRegistrationRound::default();
        self.enroll(&mut round).await;
        if self.notices_due() {
            self.heed_notices(&mut round).await;
        }
        if self.recognised().await {
            self.attend(&mut round).await;
        } else {
            round.unrecognised = true;
        }
        round
    }

    /// Gives a record to each share that has an active grant and none.
    async fn enroll(&self, round: &mut GuildRegistrationRound) {
        let after = held(&self.grants_from);
        let page = self.scan.active(after.as_deref(), ROUND_ROWS).await;
        let grants = taken(&self.grants_from, page, round);
        if grants.is_empty() {
            return;
        }
        let shares: Vec<GuildShareId> = grants.iter().map(|grant| grant.share_id.clone()).collect();
        let Ok(known) = self.rows.enrolled(&shares).await else {
            round.deferred += 1;
            return;
        };
        for grant in grants
            .iter()
            .filter(|grant| !known.contains(&grant.share_id))
        {
            let enrolled = self.rows.enroll(&grant.share_id, &grant.guild_workspace_id);
            match enrolled.await {
                Ok(()) => round.enrolled += 1,
                Err(_) => round.deferred += 1,
            }
        }
    }

    fn notices_due(&self) -> bool {
        let Ok(mut last) = self.noticed_at.lock() else {
            return false;
        };
        if last.is_some_and(|at| at.elapsed() < NOTICE_PAUSE) {
            return false;
        }
        *last = Some(Instant::now());
        true
    }

    async fn heed_notices(&self, round: &mut GuildRegistrationRound) {
        let after = held(&self.notices_from);
        let page = self.notices.owed(after.as_deref(), ROUND_ROWS).await;
        for notice in taken(&self.notices_from, page, round) {
            match self.heed(&notice).await {
                Ok(true) => round.discharged += 1,
                Ok(false) => {}
                Err(_) => round.deferred += 1,
            }
        }
    }

    /// Acts on one notice that a share is to be taken back, and says
    /// whether the notice is done with. The notice itself tells no
    /// workspace anything: it makes the share's record due, and the record
    /// is what is told from. A notice was written when its grant was asked
    /// to stop, which is not its work having stopped.
    async fn heed(&self, notice: &GuildArchiveTodo) -> Result<bool, GuildShareError> {
        let grant = self.grants.get(&notice.grant_id).await?;
        let row = self.rows.get(&notice.share_id).await?;
        if grant.as_ref().is_some_and(unsettled) {
            // The share stays listed until its work has stopped, and the
            // listing says meanwhile that it takes none.
            if row.as_ref().is_some_and(telling::told_open) {
                self.rows.hasten(&notice.share_id).await?;
            }
            return Ok(false);
        }
        let Some(row) = row else {
            // Nothing is listed: the workspace was never told of the
            // share, or the share has been taken back since.
            self.discharge(notice, "not_listed").await?;
            return Ok(true);
        };
        match self.wanted(&row).await? {
            // A later grant speaks for the share and the workspace has it
            // listed under that one.
            Wanted::List(_)
                if row.confirmed && matches!(row.told, Some(GuildTold::Listed { .. })) =>
            {
                self.discharge(notice, "superseded").await?;
                Ok(true)
            }
            Wanted::Withdraw => {
                self.rows.hasten(&notice.share_id).await?;
                Ok(false)
            }
            _ => Ok(false),
        }
    }

    async fn discharge(
        &self,
        notice: &GuildArchiveTodo,
        why: &'static str,
    ) -> Result<(), GuildShareError> {
        self.notices.discharge(&notice.grant_id).await?;
        metrics::counter!("cma_guild_archive_notices_discharged_total", "why" => why).increment(1);
        Ok(())
    }

    /// Whether the workspaces' service knows this service, as it last
    /// said. Asked again when that is too long ago.
    async fn recognised(&self) -> bool {
        if let Some((at, known)) = held(&self.recognition) {
            let kept = if known {
                RECOGNITION_KEPT
            } else {
                RECOGNITION_RETRY
            };
            if at.elapsed() < kept {
                return known;
            }
        }
        self.prove().await
    }

    /// Asks the workspaces' service now whether it knows this service.
    async fn prove(&self) -> bool {
        let answer = self.directory.recognition().await;
        metrics::counter!("cma_guild_recognition_total", "outcome" => answer.as_str()).increment(1);
        let known = answer == GuildRecognition::Recognised;
        let before = self
            .recognition
            .lock()
            .ok()
            .and_then(|mut held| held.replace((Instant::now(), known)));
        if before.map(|(_, known)| known) != Some(known) {
            if known {
                tracing::info!(parent: None, "guild knows this service");
            } else {
                tracing::warn!(
                    parent: None,
                    outcome = answer.as_str(),
                    "guild does not answer this service as one it knows"
                );
            }
        }
        known
    }

    async fn attend(&self, round: &mut GuildRegistrationRound) {
        for _ in 0..ROUND_ROWS {
            let claimed = match self.rows.claim().await {
                Ok(Some(claimed)) => claimed,
                Ok(None) => return,
                Err(_) => {
                    round.deferred += 1;
                    return;
                }
            };
            round.attended += 1;
            match self.tell(&claimed).await {
                Ok(Told::Listed) => round.listed += 1,
                Ok(Told::Withdrawn) => round.withdrawn += 1,
                Ok(Told::Removed) => round.removed += 1,
                Ok(Told::Nothing) => {}
                Ok(Told::Unreadable) => round.unreadable += 1,
                Ok(Told::Refused) => round.deferred += 1,
                Ok(Told::Unanswered) | Err(_) => {
                    round.deferred += 1;
                    return;
                }
            }
        }
    }
}

/// Whether the grant is in force, or has ended with work that may not
/// have stopped.
fn unsettled(grant: &GuildLaunchGrant) -> bool {
    grant
        .end
        .as_ref()
        .is_none_or(|end| end.phase == GuildLaunchEndPhase::Stopping)
}

#[cfg(test)]
#[path = "registrar_tests.rs"]
mod tests;
