//! What one record's turn comes to: what the committed records say the
//! workspace should be told, the telling, and what is recorded of the
//! answer.
use super::GuildRegistrar;
use crate::guild_shares::{
    launch::{GuildLaunchEndPhase, GuildLaunchGrant, GuildLaunchGrantId, GuildLaunchStartRefusal},
    work::{
        listing::{GuildAvailability, GuildListing, GuildListingRefusal, GuildWithdrawalAnswer},
        registration::{GuildRegistration, GuildRegistrationStep, GuildTold},
    },
    GuildShare, GuildShareError, GuildShareId,
};
use std::time::Duration;

/// How soon a share is looked at again while nothing may be told of it.
pub(super) const HOLD: Duration = Duration::from_secs(30);
/// How soon a workspace that refused is asked again. Somebody has to
/// change something there first.
pub(super) const REFUSED_RETRY: Duration = Duration::from_secs(600);
/// How soon a share listed as taking no work is looked at again while
/// launches are off here. Another replica may have them on.
const SWITCH_RETRY: Duration = Duration::from_secs(600);
/// The same for a refusal this service does not tell apart, and the
/// longest wait between two attempts that were not answered.
const LONGEST_RETRY: Duration = Duration::from_secs(3600);
/// The wait after the first attempt that was not answered. It doubles with
/// each one after it.
const FIRST_RETRY_SECONDS: u64 = 5;
/// How long a share is left alone when what is recorded of it cannot be
/// read by this version. Only another version changes that.
const UNREADABLE_RETRY: Duration = Duration::from_secs(600);
/// Grants of one share read at a time.
const GRANT_PAGE: usize = 16;

/// A listing to tell.
pub(super) struct Telling {
    pub listing: GuildListing,
    /// How soon what the listing says may have to change with nothing
    /// else happening.
    pub look_again: Option<Duration>,
    /// The grant that speaks for the share, when one is in force.
    pub grant: Option<GuildLaunchGrantId>,
}

/// What the committed records say a workspace should be told of a share.
pub(super) enum Wanted {
    List(Telling),
    /// Nothing new for now: a grant is in force that no longer speaks for
    /// the share, or one has ended and its work may not have stopped. The
    /// listing is what a share told as taking work is told as meanwhile:
    /// listed still, and taking none.
    Hold(Option<Telling>),
    Withdraw,
}

/// Whether the workspace was last told that the share takes work.
pub(super) fn told_open(row: &GuildRegistration) -> bool {
    let open = GuildTold::Listed {
        availability: GuildAvailability::Active,
    };
    row.told == Some(open)
}

/// How long from `now` until `then`, both the store's stamps. A moment
/// that cannot be read, or has passed, is looked at again soon.
fn until(now: &str, then: &str) -> Duration {
    let seconds = |stamp: &str| layer2_core::seconds_from_rfc3339(stamp);
    let left = seconds(then).zip(seconds(now));
    let left = left.map_or(0, |(then, now)| then.saturating_sub(now));
    Duration::from_secs(left).max(HOLD)
}

/// How one record's turn ended.
pub(super) enum Told {
    Listed,
    Withdrawn,
    /// The workspace took the share off its list, and its grant ended.
    Removed,
    Nothing,
    /// What is recorded of the share cannot be read by this version.
    Unreadable,
    Refused,
    /// The workspaces' service did not answer. Asking it about the next
    /// record now would not go better.
    Unanswered,
}

/// The wait before an attempt that was not answered is made again: longer
/// each time, never shorter than the workspaces' service asked for, and
/// never longer than an hour.
pub(super) fn backoff(attempts: u32, asked: Option<Duration>) -> Duration {
    let doubled = FIRST_RETRY_SECONDS.saturating_mul(1 << attempts.min(16));
    Duration::from_secs(doubled)
        .max(asked.unwrap_or_default())
        .min(LONGEST_RETRY)
}

pub(super) fn retry(refusal: GuildListingRefusal) -> Duration {
    match refusal {
        GuildListingRefusal::Other => LONGEST_RETRY,
        _ => REFUSED_RETRY,
    }
}

pub(super) fn failed(
    refusal: Option<GuildListingRefusal>,
    again_in: Duration,
) -> GuildRegistrationStep {
    GuildRegistrationStep::Failed { refusal, again_in }
}

// formal: no decision — Record the supplied operation and outcome labels in the fixed metric.
pub(super) fn count(told: &'static str, outcome: &'static str) {
    metrics::counter!("cma_guild_registrations_total", "told" => told, "outcome" => outcome)
        .increment(1);
}

impl GuildRegistrar {
    /// The listing of `share` as this process tells it.
    fn listing(
        &self,
        share: &GuildShare,
        owner_given: Option<&str>,
        availability: GuildAvailability,
    ) -> GuildListing {
        GuildListing {
            values: self.values,
            ..GuildListing::of(share, owner_given, availability)
        }
    }

    pub(super) async fn tell(&self, claimed: &GuildRegistration) -> Result<Told, GuildShareError> {
        let wanted = match self.wanted(claimed).await {
            Ok(wanted) => wanted,
            Err(error) => {
                // Records out of reach are read on a later round, and the
                // share keeps its place. Records this version cannot read
                // would keep that place on every round, so the share waits
                // and those after it are reached.
                if !self.unreadable(&claimed.share_id).await {
                    return Err(error);
                }
                let wait = GuildRegistrationStep::Waiting(UNREADABLE_RETRY);
                self.rows.settle(claimed, &wait).await?;
                count("nothing", "unreadable");
                return Ok(Told::Unreadable);
            }
        };
        match wanted {
            Wanted::List(telling) => self.list(claimed, &telling).await,
            Wanted::Withdraw => self.withdraw(claimed).await,
            Wanted::Hold(Some(telling)) if told_open(claimed) => self.list(claimed, &telling).await,
            Wanted::Hold(_) => {
                let wait = GuildRegistrationStep::Waiting(HOLD);
                self.rows.settle(claimed, &wait).await?;
                Ok(Told::Nothing)
            }
        }
    }

    /// Whether the share, or a grant of it, is recorded in a way this
    /// version cannot read. A store that does not say counts as no.
    async fn unreadable(&self, share_id: &GuildShareId) -> bool {
        matches!(self.shares.unreadable(share_id).await, Ok(true))
            || matches!(self.grants.unreadable(share_id).await, Ok(true))
    }

    /// What the workspace should be told of the share `row` records.
    pub(super) async fn wanted(&self, row: &GuildRegistration) -> Result<Wanted, GuildShareError> {
        let share_id = &row.share_id;
        let share = self.shares.get(share_id).await?;
        let grant = self.grants.active(share_id).await?;
        let (in_force, stopping) = self.grants_of(share_id).await?;
        match (grant, share) {
            (Some(grant), Some(share)) if grant.covers(&share) => {
                let name = self.names.owner_given(&share.current_agent_id).await?;
                let (availability, look_again) = if stopping {
                    (GuildAvailability::Paused, Some(HOLD))
                } else {
                    self.open(&share, &grant, row).await?
                };
                Ok(Wanted::List(Telling {
                    listing: self.listing(&share, name.as_deref(), availability),
                    look_again,
                    grant: Some(grant.grant_id),
                }))
            }
            // The grant no longer speaks for the share, or one was given
            // since the active one was looked for.
            (Some(_), _) => Ok(Wanted::Hold(None)),
            (None, _) if in_force => Ok(Wanted::Hold(None)),
            (None, Some(share)) if stopping => {
                let name = self.names.owner_given(&share.current_agent_id).await?;
                let paused = GuildAvailability::Paused;
                Ok(Wanted::Hold(Some(Telling {
                    listing: self.listing(&share, name.as_deref(), paused),
                    look_again: Some(HOLD),
                    grant: None,
                })))
            }
            (None, None) if stopping => Ok(Wanted::Hold(None)),
            (None, _) => Ok(Wanted::Withdraw),
        }
    }

    /// Whether a grant of the share is in force, and whether one has
    /// ended with work that may not have stopped.
    async fn grants_of(&self, share_id: &GuildShareId) -> Result<(bool, bool), GuildShareError> {
        let (mut in_force, mut stopping) = (false, false);
        let mut after: Option<GuildLaunchGrant> = None;
        loop {
            let page = self
                .grants
                .list(share_id, after.as_ref(), GRANT_PAGE)
                .await?;
            for grant in &page {
                match &grant.end {
                    None => in_force = true,
                    Some(end) => stopping |= end.phase == GuildLaunchEndPhase::Stopping,
                }
            }
            if page.len() < GRANT_PAGE {
                return Ok((in_force, stopping));
            }
            after = page.into_iter().last();
        }
    }

    /// Whether the share would start work given to it now, and how soon
    /// that may change with nothing else happening. The launch service
    /// judges again when work is given: this only keeps a workspace from
    /// offering work to a share that would turn it down.
    async fn open(
        &self,
        share: &GuildShare,
        grant: &GuildLaunchGrant,
        row: &GuildRegistration,
    ) -> Result<(GuildAvailability, Option<Duration>), GuildShareError> {
        let paused = |again: Duration| Ok((GuildAvailability::Paused, Some(again)));
        let Some(limits) = self.policy.limits() else {
            return paused(SWITCH_RETRY);
        };
        if let Some(left) = row.cooling {
            return paused(left);
        }
        let now = self.grants.now().await?;
        match grant.started(share, &now, &limits) {
            Ok(_) => Ok((GuildAvailability::Active, None)),
            Err(GuildLaunchStartRefusal::DailyLimitReached { retry_at }) => {
                paused(until(&now, &retry_at))
            }
            // The grant is about to end, and the listing follows it.
            Err(_) => paused(HOLD),
        }
    }

    async fn withdraw(&self, claimed: &GuildRegistration) -> Result<Told, GuildShareError> {
        if claimed.told.is_none() {
            // The workspace was never told of the share, so there is
            // nothing to take back.
            self.rows.remove(claimed).await?;
            return Ok(Told::Nothing);
        }
        let told = GuildTold::Withdrawn;
        if claimed.told.as_ref() != Some(&told) && !self.rows.intend(claimed, &told).await? {
            return Ok(Told::Nothing);
        }
        let workspace = &claimed.guild_workspace_id;
        let answer = self.directory.withdraw(workspace, &claimed.share_id).await;
        // That the workspace is not there for this service means the share
        // is not listed only if this service is still the one asking. Asked
        // under an identity the workspaces' service does not know, every
        // workspace reads so. So it is asked afterwards, and not taken from
        // what it said before.
        let gone = answer == GuildWithdrawalAnswer::NotConnected && self.prove().await;
        let unanswered = |asked: Option<Duration>| failed(None, backoff(claimed.attempts, asked));
        let (step, outcome, label) = match answer {
            GuildWithdrawalAnswer::Withdrawn => (None, Told::Withdrawn, "withdrawn"),
            GuildWithdrawalAnswer::NotConnected if gone => (None, Told::Withdrawn, "not_connected"),
            GuildWithdrawalAnswer::NotConnected => {
                (Some(unanswered(None)), Told::Unanswered, "unproved")
            }
            GuildWithdrawalAnswer::NotPermitted => {
                let refusal = GuildListingRefusal::NotPermitted;
                let step = failed(Some(refusal), retry(refusal));
                (Some(step), Told::Refused, refusal.as_str())
            }
            GuildWithdrawalAnswer::Refused => {
                let refusal = GuildListingRefusal::Other;
                let step = failed(Some(refusal), retry(refusal));
                (Some(step), Told::Refused, refusal.as_str())
            }
            GuildWithdrawalAnswer::Later(asked) => {
                (Some(unanswered(asked)), Told::Unanswered, "unanswered")
            }
        };
        count("withdrawn", label);
        match step {
            Some(step) => self.rows.settle(claimed, &step).await?,
            None => self.rows.remove(claimed).await?,
        };
        Ok(outcome)
    }
}
