//! What one record's turn comes to: what the committed records say the
//! workspace should be told, the telling, and what is recorded of the
//! answer.
use super::{unsettled, GuildRegistrar};
use crate::guild_shares::{
    launch::GuildLaunchGrant,
    work::{
        listing::{GuildListing, GuildListingAnswer, GuildListingRefusal, GuildWithdrawalAnswer},
        registration::{GuildRegistration, GuildRegistrationStep, GuildTold},
    },
    GuildShareError, GuildShareId,
};
use std::time::Duration;

/// How soon a share is looked at again while nothing may be told of it.
const HOLD: Duration = Duration::from_secs(30);
/// How soon a workspace that refused is asked again. Somebody has to
/// change something there first.
const REFUSED_RETRY: Duration = Duration::from_secs(600);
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

/// What the committed records say a workspace should be told of a share.
pub(super) enum Wanted {
    List(GuildListing),
    /// Nothing for now: a grant is in force that no longer speaks for the
    /// share, or one has ended and its work may not have stopped.
    Hold,
    Withdraw,
}

/// How one record's turn ended.
pub(super) enum Told {
    Listed,
    Withdrawn,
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
fn backoff(attempts: u32, asked: Option<Duration>) -> Duration {
    let doubled = FIRST_RETRY_SECONDS.saturating_mul(1 << attempts.min(16));
    Duration::from_secs(doubled)
        .max(asked.unwrap_or_default())
        .min(LONGEST_RETRY)
}

fn retry(refusal: GuildListingRefusal) -> Duration {
    match refusal {
        GuildListingRefusal::Other => LONGEST_RETRY,
        _ => REFUSED_RETRY,
    }
}

fn failed(refusal: Option<GuildListingRefusal>, again_in: Duration) -> GuildRegistrationStep {
    GuildRegistrationStep::Failed { refusal, again_in }
}

fn count(told: &'static str, outcome: &'static str) {
    metrics::counter!("cma_guild_registrations_total", "told" => told, "outcome" => outcome)
        .increment(1);
}

impl GuildRegistrar {
    pub(super) async fn tell(&self, claimed: &GuildRegistration) -> Result<Told, GuildShareError> {
        let wanted = match self.wanted(&claimed.share_id).await {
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
            Wanted::List(listing) => self.list(claimed, &listing).await,
            Wanted::Withdraw => self.withdraw(claimed).await,
            Wanted::Hold => {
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

    pub(super) async fn wanted(&self, share_id: &GuildShareId) -> Result<Wanted, GuildShareError> {
        let share = self.shares.get(share_id).await?;
        if let Some(grant) = self.grants.active(share_id).await? {
            let Some(share) = share.filter(|share| grant.covers(share)) else {
                return Ok(Wanted::Hold);
            };
            let name = self.names.owner_given(&share.current_agent_id).await?;
            return Ok(Wanted::List(GuildListing::of(&share, name.as_deref())));
        }
        // No grant is active. One given since that was read, or one whose
        // work may not have stopped, still stands in the way.
        let mut after: Option<GuildLaunchGrant> = None;
        loop {
            let page = self
                .grants
                .list(share_id, after.as_ref(), GRANT_PAGE)
                .await?;
            if page.iter().any(unsettled) {
                return Ok(Wanted::Hold);
            }
            if page.len() < GRANT_PAGE {
                return Ok(Wanted::Withdraw);
            }
            after = page.into_iter().last();
        }
    }

    async fn list(
        &self,
        claimed: &GuildRegistration,
        listing: &GuildListing,
    ) -> Result<Told, GuildShareError> {
        let told = GuildTold::Listed {
            availability: listing.availability,
        };
        let same = claimed.told.as_ref() == Some(&told);
        if same && claimed.confirmed && !claimed.stale {
            let unchanged = GuildRegistrationStep::Unchanged;
            self.rows.settle(claimed, &unchanged).await?;
            return Ok(Told::Nothing);
        }
        if !same && !self.rows.intend(claimed, &told).await? {
            return Ok(Told::Nothing);
        }
        let (step, outcome, label) = match self.directory.list(listing).await {
            GuildListingAnswer::Listed { agent_ref } => (
                GuildRegistrationStep::Confirmed { agent_ref },
                Told::Listed,
                "listed",
            ),
            GuildListingAnswer::Refused(refusal) => (
                failed(Some(refusal), retry(refusal)),
                Told::Refused,
                refusal.as_str(),
            ),
            GuildListingAnswer::Later(asked) => (
                failed(None, backoff(claimed.attempts, asked)),
                Told::Unanswered,
                "unanswered",
            ),
        };
        count("listed", label);
        self.rows.settle(claimed, &step).await?;
        Ok(outcome)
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
