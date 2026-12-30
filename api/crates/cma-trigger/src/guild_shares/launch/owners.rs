//! Holding launch grants to their owners' accounts. A grant is the word of
//! a person who can sign in. Once the source of identities says they no
//! longer can, every grant they gave before then is ended as their own
//! revocation would end it, and the rounds that follow an ended grant
//! refuse, stop and archive as they do for any other.
//!
//! Nothing is restored when the person is let back in: an ended grant stays
//! ended, and a new one is theirs to give.
use super::{
    GuildLaunchEndingStore, GuildLaunchGrant, GuildLaunchService, GuildLaunchStartError,
    GuildShareError, ROUND_ROWS,
};
use layer2_core::{
    account_presence::{AccountNoticeStore, MAX_PRESENCE_SUBJECTS},
    SubjectId,
};
use std::{
    future::Future,
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::{sync::Notify, time::Instant};

/// Pages of active grants one pass may read. Past this it stops short and
/// says so, and the next pass starts over.
const PASS_PAGES: usize = 1_000;

/// Who learned that an owner can no longer sign in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuildLaunchWithdrawal {
    /// A notice from the source of identities.
    Notice,
    /// The question asked before a run is taken.
    Door,
    /// The pass over every owner of an active grant.
    Pass,
}

impl GuildLaunchWithdrawal {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Notice => "notice",
            Self::Door => "door",
            Self::Pass => "pass",
        }
    }
}

fn answered(asked: GuildLaunchWithdrawal, outcome: &'static str, people: usize) {
    metrics::counter!("cma_guild_launch_owner_answers_total",
        "asked" => asked.as_str(), "outcome" => outcome)
    .increment(people as u64);
}

impl GuildLaunchService {
    /// Ends every active grant `owner` gave at or before `until`, as their
    /// own revocation would, and returns how many it ended. Repeating it
    /// ends nothing more, and a grant given after `until` is left alone.
    pub async fn withdraw(
        &self,
        owner: &SubjectId,
        until: &str,
        learned_by: GuildLaunchWithdrawal,
    ) -> Result<usize, GuildShareError> {
        let ended = self.grants.end_for_owner(owner, until).await?;
        if ended > 0 {
            metrics::counter!("cma_guild_launch_grants_withdrawn_total",
                "learned_by" => learned_by.as_str())
            .increment(ended as u64);
            tracing::info!(
                parent: None,
                ended,
                learned_by = learned_by.as_str(),
                "guild launch grants ended for an owner who can no longer sign in"
            );
        }
        Ok(ended)
    }

    /// Ends `grant` alone, as its owner's own revocation would, if it was
    /// given at or before `until`. For an owner who can sign in again but
    /// was disabled since this grant: what they gave after coming back is
    /// theirs to keep.
    async fn withdraw_grant(
        &self,
        grant: &GuildLaunchGrant,
        until: &str,
        learned_by: GuildLaunchWithdrawal,
    ) -> Result<usize, GuildShareError> {
        let ended = self.grants.end_if_given_by(&grant.grant_id, until);
        let ended = usize::from(ended.await?);
        if ended > 0 {
            metrics::counter!("cma_guild_launch_grants_withdrawn_total",
                "learned_by" => learned_by.as_str())
            .increment(1);
            tracing::info!(
                parent: None,
                grant_id = grant.grant_id.as_str(),
                learned_by = learned_by.as_str(),
                "guild launch grant ended: its owner was disabled after giving it"
            );
        }
        Ok(ended)
    }

    /// Whether `grant` still has its owner's word, asked of the source of
    /// identities now. It does not once they cannot sign in, and it does
    /// not once they were disabled after giving it, even if they can sign
    /// in again. Either way this ends what they gave up to `asked_at`, the
    /// store's clock as it was read before asking: a grant given while the
    /// answer was on its way is not this answer's to end.
    ///
    /// No answer is a reason to come back later. It ends nothing and stops
    /// nothing.
    pub(super) async fn owner_stands(
        &self,
        grant: &GuildLaunchGrant,
        asked_at: &str,
    ) -> Result<bool, GuildLaunchStartError> {
        let door = GuildLaunchWithdrawal::Door;
        let owner = &grant.owner;
        let answers = self.presence.present(std::slice::from_ref(owner)).await;
        let answer = match answers.as_deref() {
            Ok([seen]) => Some((seen.present, grant.owner_disabled_since(seen))),
            _ => None,
        };
        use crate::rules::{guild_owner_standing, GuildOwnerStanding};
        match guild_owner_standing(owner, grant, asked_at, answer) {
            GuildOwnerStanding::WithdrawOwner { owner, asked_at } => {
                answered(door, "absent", 1);
                self.withdraw(owner, asked_at, door).await?;
                Ok(false)
            }
            GuildOwnerStanding::WithdrawGrant { grant, asked_at } => {
                answered(door, "returned", 1);
                self.withdraw_grant(grant, asked_at, door).await?;
                Ok(false)
            }
            GuildOwnerStanding::Stands => {
                answered(door, "present", 1);
                Ok(true)
            }
            GuildOwnerStanding::Unavailable => {
                answered(door, "unknown", 1);
                Err(GuildLaunchStartError::Unavailable)
            }
        }
    }
}

/// What one round over the notices met.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct GuildLaunchNoticeRound {
    pub notices: usize,
    /// Grants ended in this round.
    pub ended: usize,
    /// Notices dealt with for good.
    pub finished: usize,
    /// Notices left as they were because a step failed or a stamp could
    /// not be read. A later round takes them up again.
    pub deferred: usize,
}

/// What one pass over the owners of active grants met.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct GuildLaunchOwnerPass {
    /// Owners the source answered for.
    pub asked: usize,
    /// Of those, the ones who can no longer sign in.
    pub absent: usize,
    /// Of those, the ones who can sign in again but were disabled after
    /// giving a grant that was still active.
    pub returned: usize,
    /// Grants ended in this pass.
    pub ended: usize,
    /// Grants passed over because they could not be read.
    pub unreadable: usize,
    /// Whether every owner was answered for and every step succeeded.
    pub complete: bool,
}

/// A complete pass is what an alert watches for: without one for a while,
/// an owner who can no longer sign in may still hold a grant.
fn observed(pass: GuildLaunchOwnerPass) {
    let outcome = if pass.complete {
        "complete"
    } else {
        "incomplete"
    };
    metrics::counter!("cma_guild_launch_owner_passes_total", "outcome" => outcome).increment(1);
    if pass.complete {
        let now = SystemTime::now().duration_since(UNIX_EPOCH);
        metrics::gauge!("cma_guild_launch_owner_pass_completed_timestamp_seconds")
            .set(now.unwrap_or_default().as_secs() as f64);
    }
}

/// The work every replica does to hold grants to their owners' accounts:
/// acting on the notices that were recorded, and asking about every owner
/// in case a notice never came. Each step is a conditional write decided
/// from the records as they stand, so replicas need not take turns.
pub struct GuildLaunchOwners {
    launches: Arc<GuildLaunchService>,
    notices: Arc<dyn AccountNoticeStore>,
    scan: Arc<dyn GuildLaunchEndingStore>,
}

impl GuildLaunchOwners {
    // formal: no decision — Store the supplied fields and service references.
    pub fn new(
        launches: Arc<GuildLaunchService>,
        notices: Arc<dyn AccountNoticeStore>,
        scan: Arc<dyn GuildLaunchEndingStore>,
    ) -> Self {
        Self {
            launches,
            notices,
            scan,
        }
    }

    /// Rounds over the notices until `shutdown` resolves, `pause` apart
    /// and at once when `recorded` is notified, with a pass over every
    /// owner each `pass_every`, the first of them straight away. Trouble
    /// is logged when it changes, not every round.
    pub async fn run(
        &self,
        pause: Duration,
        pass_every: Duration,
        recorded: &Notify,
        shutdown: impl Future<Output = ()>,
    ) {
        tokio::pin!(shutdown);
        let mut next_pass = Instant::now();
        let mut deferred = 0;
        let mut incomplete = false;
        loop {
            let work = async {
                let round = self.round().await;
                let pass = if Instant::now() >= next_pass {
                    Some(self.pass().await)
                } else {
                    None
                };
                (round, pass)
            };
            let (round, pass) = tokio::select! {
                biased;
                () = &mut shutdown => return,
                done = work => done,
            };
            if round.deferred != deferred && round.deferred != 0 {
                tracing::warn!(
                    parent: None,
                    deferred = round.deferred,
                    "account notices were left for a later round"
                );
            }
            deferred = round.deferred;
            if let Some(pass) = pass {
                next_pass = Instant::now() + pass_every;
                observed(pass);
                if !pass.complete && !incomplete {
                    tracing::warn!(
                        parent: None,
                        asked = pass.asked,
                        unreadable = pass.unreadable,
                        "the pass over launch grant owners did not complete"
                    );
                }
                incomplete = !pass.complete;
            }
            tokio::select! {
                biased;
                () = &mut shutdown => return,
                () = recorded.notified() => {}
                () = tokio::time::sleep(pause) => {}
            }
        }
    }

    /// Acts on the notices that are due, at most `ROUND_ROWS` of them.
    ///
    /// A notice ends the grants its person gave up to the grace after the
    /// moment it names. It is applied at once, and once more when that time
    /// has passed by the store's clock, so that a grant whose request was
    /// already under way is ended too. Only then is the notice finished.
    pub async fn round(&self) -> GuildLaunchNoticeRound {
        let mut round = GuildLaunchNoticeRound::default();
        let Ok(due) = self.notices.due(ROUND_ROWS).await else {
            round.deferred += 1;
            return round;
        };
        for row in due {
            round.notices += 1;
            let applied = async {
                let until = row.covers_until().ok_or(GuildShareError::Unavailable)?;
                let learned_by = GuildLaunchWithdrawal::Notice;
                let owner = &row.notice.subject;
                let ended = self.launches.withdraw(owner, &until, learned_by).await?;
                let now = self.launches.grants.now().await?;
                let id = &row.notice.notice_id;
                let finished = now.as_str() >= until.as_str();
                let step = if finished {
                    self.notices.finish(id).await
                } else {
                    self.notices.put_off(id, &until).await
                };
                step.map_err(|_| GuildShareError::Unavailable)?;
                Ok::<_, GuildShareError>((ended, finished))
            };
            match applied.await {
                Ok((ended, finished)) => {
                    round.ended += ended;
                    round.finished += usize::from(finished);
                }
                Err(_) => round.deferred += 1,
            }
        }
        round
    }

    /// Asks the source of identities about every owner of an active grant.
    /// It ends the grants of those who can no longer sign in, and each
    /// grant whose owner was disabled after giving it, whether or not they
    /// can sign in again. The grants ended are those given up to the
    /// store's clock as it was read before each question.
    ///
    /// An unanswered question ends nothing: the pass stops there and is
    /// reported as incomplete.
    pub async fn pass(&self) -> GuildLaunchOwnerPass {
        let mut pass = GuildLaunchOwnerPass::default();
        let learned_by = GuildLaunchWithdrawal::Pass;
        let mut after = None;
        let mut failed = false;
        for _ in 0..PASS_PAGES {
            let page = self.scan.active(after.as_deref(), MAX_PRESENCE_SUBJECTS);
            let Ok(page) = page.await else {
                return pass;
            };
            pass.unreadable += page.unreadable;
            let mut owners: Vec<SubjectId> = Vec::new();
            for grant in &page.rows {
                if !owners.contains(&grant.owner) {
                    owners.push(grant.owner.clone());
                }
            }
            if !owners.is_empty() {
                let Ok(asked_at) = self.launches.grants.now().await else {
                    return pass;
                };
                let answers = match self.launches.presence.present(&owners).await {
                    Ok(answers) if answers.len() == owners.len() => answers,
                    _ => {
                        answered(learned_by, "unknown", owners.len());
                        return pass;
                    }
                };
                pass.asked += owners.len();
                let (mut absent, mut returned) = (0, 0);
                for (owner, seen) in owners.iter().zip(&answers) {
                    let launches = &self.launches;
                    let mut withdrawn = Vec::new();
                    if !seen.present {
                        absent += 1;
                        withdrawn.push(launches.withdraw(owner, &asked_at, learned_by).await);
                    } else {
                        // Back, or never gone: only what they gave before
                        // they were last disabled is ended.
                        let outdated = |grant: &&GuildLaunchGrant| {
                            &grant.owner == owner && grant.owner_disabled_since(seen)
                        };
                        for grant in page.rows.iter().filter(outdated) {
                            let ended = launches.withdraw_grant(grant, &asked_at, learned_by);
                            withdrawn.push(ended.await);
                        }
                        returned += usize::from(!withdrawn.is_empty());
                    }
                    for ended in withdrawn {
                        match ended {
                            Ok(ended) => pass.ended += ended,
                            Err(_) => failed = true,
                        }
                    }
                }
                pass.absent += absent;
                pass.returned += returned;
                answered(learned_by, "present", owners.len() - absent - returned);
                answered(learned_by, "absent", absent);
                answered(learned_by, "returned", returned);
            }
            let Some(next) = page.next else {
                pass.complete = !failed;
                return pass;
            };
            after = Some(next);
        }
        pass
    }
}
