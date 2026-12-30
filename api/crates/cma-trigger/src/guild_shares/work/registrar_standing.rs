//! Listing a share, and what is done when its workspace has taken it off
//! the list unasked.
//!
//! A person may leave a workspace, or be removed from it, and the
//! workspace then takes their Agents off its list by itself. Should they
//! come back, their Agents do not come back with them: they are asked
//! first. So a share that was listed is never told again without asking
//! how it stands. One the workspace removed has its grant ended, which
//! stops its work like any grant's end, and it is listed again only
//! under a grant given after that.
//!
//! A workspace also takes every Agent of this service off its list when
//! it stops working with this service altogether. Once it works with it
//! again, the shares are listed as before, because nobody left. The two
//! are told apart by what the record holds: that the workspace's
//! connection changed, or that the workspace was not there when it was
//! last asked.
//!
//! What a workspace says has changed is only ever a reason to ask. It may
//! arrive long after the share was listed anew.
use super::{
    telling::{backoff, count, failed, retry, Telling, Told, HOLD, REFUSED_RETRY},
    GuildRegistrar,
};
use crate::guild_shares::{
    launch::{GuildLaunchEndReason, GuildLaunchGrantId},
    work::{
        listing::{
            GuildAvailability, GuildListing, GuildListingAnswer, GuildListingRefusal, GuildStanding,
        },
        registration::{GuildRegistration, GuildRegistrationStep, GuildTold},
    },
    GuildShareError,
};

/// What asking how a listed share stands came to.
enum Stands {
    /// On the list, as the workspace was told.
    Listed,
    /// Off the list, because the workspace did not work with this
    /// service for a while. It is put back.
    PutBack,
    /// The record's turn is over.
    Over(Told),
}

/// The workspace's id for the share, if the workspace has listed it since
/// this service last set out to take it back. A share taken back is off
/// the list by this service's own doing: its record keeps no id, and it
/// is listed under a later grant like one that never was.
fn known(claimed: &GuildRegistration) -> Option<&str> {
    let listed = matches!(claimed.told, Some(GuildTold::Listed { .. }));
    claimed.agent_ref.as_deref().filter(|_| listed)
}

impl GuildRegistrar {
    pub(super) async fn list(
        &self,
        claimed: &GuildRegistration,
        telling: &Telling,
    ) -> Result<Told, GuildShareError> {
        let (listing, look_again) = (&telling.listing, telling.look_again);
        let told = GuildTold::Listed {
            availability: listing.availability,
        };
        let same = claimed.told.as_ref() == Some(&told);
        // A listing that says something else of values than the one
        // last told is not that listing. It is told, and with that the
        // workspace is told what this process says of values.
        let told_so = same && claimed.told_values == listing.values;
        let fresh = told_so && claimed.confirmed && !claimed.stale;
        let mut put_back = false;
        if let Some(agent_ref) = known(claimed) {
            // Something may have changed there, or the workspace is
            // about to be told again, which would put back a share it
            // took off its list.
            let doubted = claimed.questioned() || claimed.reconnected || claimed.attempts > 0;
            if !fresh || doubted {
                match self.stands(claimed, agent_ref, telling).await? {
                    Stands::Listed => {}
                    Stands::PutBack => put_back = true,
                    Stands::Over(told) => return Ok(told),
                }
            }
        }
        if fresh && !put_back {
            let unchanged = GuildRegistrationStep::Unchanged { look_again };
            self.rows.settle(claimed, &unchanged).await?;
            return Ok(Told::Nothing);
        }
        let intended = match (told_so, listing.values) {
            (true, _) => true,
            (false, true) => self.rows.intend_valued(claimed, &told).await?,
            (false, false) => self.rows.intend(claimed, &told).await?,
        };
        if !intended {
            return Ok(Told::Nothing);
        }
        let mut answer = self.directory.list(listing).await;
        if answer == GuildListingAnswer::NoValues {
            // A workspace from before work asked for values. It is told
            // what such a workspace was always told, and the record
            // says that first.
            if !self.rows.intend(claimed, &told).await? {
                return Ok(Told::Nothing);
            }
            let plain = GuildListing {
                values: false,
                ..listing.clone()
            };
            answer = self.directory.list(&plain).await;
        }
        let (step, outcome, label) = match answer {
            GuildListingAnswer::Listed { agent_ref } => (
                GuildRegistrationStep::Confirmed {
                    agent_ref,
                    look_again,
                },
                Told::Listed,
                "listed",
            ),
            // The owner is no longer someone the workspace lets work
            // there. For a share it had listed, that is the workspace
            // having removed it. For one it never listed, the owner has
            // yet to join, and it is asked again later.
            GuildListingAnswer::Refused(GuildListingRefusal::OwnerNotMember)
                if known(claimed).is_some() =>
            {
                return self.removed(claimed, telling.grant.as_ref()).await;
            }
            GuildListingAnswer::Refused(refusal) => (
                failed(Some(refusal), retry(refusal)),
                Told::Refused,
                refusal.as_str(),
            ),
            // Told nothing of values, a workspace has nothing of them to
            // refuse. One that says so all the same is not understood.
            GuildListingAnswer::NoValues => {
                let other = GuildListingRefusal::Other;
                (
                    failed(Some(other), retry(other)),
                    Told::Refused,
                    other.as_str(),
                )
            }
            GuildListingAnswer::Later(asked) => (
                failed(None, backoff(claimed.attempts, asked)),
                Told::Unanswered,
                "unanswered",
            ),
        };
        count("listed", label);
        let settled = self.rows.settle(claimed, &step).await?;
        let opened = listing.availability == GuildAvailability::Active
            && matches!(outcome, Told::Listed)
            && !(same && claimed.confirmed);
        if settled && opened {
            // The share takes work that it did not a moment ago, and
            // what was offered meanwhile is looked for. A look that
            // cannot be asked for now comes round by itself.
            let _ = self.rows.look(&claimed.guild_workspace_id).await;
        }
        Ok(outcome)
    }

    /// Asks the workspace how the share it knows as `agent_ref` stands.
    async fn stands(
        &self,
        claimed: &GuildRegistration,
        agent_ref: &str,
        telling: &Telling,
    ) -> Result<Stands, GuildShareError> {
        let workspace = &claimed.guild_workspace_id;
        let (step, told, label) = match self.directory.standing(workspace, agent_ref).await {
            GuildStanding::Listed => return Ok(Stands::Listed),
            GuildStanding::Removed => {
                let away = claimed.reconnected
                    || claimed.refusal == Some(GuildListingRefusal::NotConnected);
                if away {
                    count("standing", "put_back");
                    return Ok(Stands::PutBack);
                }
                let removed = self.removed(claimed, telling.grant.as_ref()).await?;
                return Ok(Stands::Over(removed));
            }
            GuildStanding::NotConnected => {
                let refusal = GuildListingRefusal::NotConnected;
                let step = failed(Some(refusal), REFUSED_RETRY);
                (step, Told::Refused, refusal.as_str())
            }
            GuildStanding::Unknown(asked) => {
                let step = failed(None, backoff(claimed.attempts, asked));
                (step, Told::Unanswered, "unanswered")
            }
        };
        count("standing", label);
        self.rows.settle(claimed, &step).await?;
        Ok(Stands::Over(told))
    }

    /// The workspace took the share off its list, and this service had
    /// not asked it to. `grant` is the one that spoke for the share when
    /// the workspace was asked, and it ends: a grant given after that is
    /// the owner's word that the share may be listed again.
    ///
    /// The grant is ended before anything else is written, and ending it
    /// twice ends it once. The record then says that the share is to be
    /// taken back, so that a later grant lists it without asking how it
    /// stood. It is taken back like any share whose grant ended, once
    /// its work has stopped.
    async fn removed(
        &self,
        claimed: &GuildRegistration,
        grant: Option<&GuildLaunchGrantId>,
    ) -> Result<Told, GuildShareError> {
        if let Some(grant) = grant {
            let reason = GuildLaunchEndReason::RemovedFromWorkspace;
            self.grants.end(grant, reason).await?;
            tracing::info!(
                parent: None,
                share_id = %claimed.share_id,
                "a guild share was removed by its workspace, and its grant ended"
            );
        }
        count("listed", "removed");
        if self.rows.intend(claimed, &GuildTold::Withdrawn).await? {
            let wait = GuildRegistrationStep::Waiting(HOLD);
            self.rows.settle(claimed, &wait).await?;
        }
        Ok(Told::Removed)
    }
}
