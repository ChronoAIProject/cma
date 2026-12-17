//! The last confirmed lease bounds every retry and the publication of its successor.
use super::{
    super::config::RENEW, write_member, Clock, Error, Member, Membership, Readiness, Store, View,
    LEASE, MAX_MEMBERS,
};
use crate::records::mongo::ReplicaKind;
use std::{future::Future, time::Duration};
use tokio::time::{self, Instant};

const FIRST_BACKOFF: Duration = Duration::from_millis(250);
const MAX_BACKOFF: Duration = Duration::from_secs(1);
type Members = Vec<(String, Member, u64)>;

#[derive(Clone)]
pub(super) struct Lease {
    pub(super) member: Member,
    pub(super) version: u64,
    pub(super) deadline: Instant,
}

pub(super) trait RenewalStore: Send + Sync + 'static {
    fn clock(&self) -> impl Future<Output = Result<Clock, Error>> + Send;
    fn members(&self, deployment: &str) -> impl Future<Output = Result<Members, Error>> + Send;
    fn write(
        &self,
        id: &str,
        member: &Member,
        version: u64,
        previous: Option<i64>,
    ) -> impl Future<Output = Result<u64, Error>> + Send;
}

impl RenewalStore for Store {
    async fn clock(&self) -> Result<Clock, Error> {
        Store::clock(self).await
    }

    async fn members(&self, deployment: &str) -> Result<Members, Error> {
        self.active(ReplicaKind::Member, deployment, None, MAX_MEMBERS)
            .await
    }

    async fn write(
        &self,
        id: &str,
        member: &Member,
        version: u64,
        previous: Option<i64>,
    ) -> Result<u64, Error> {
        write_member(self, id, member, Some(version), previous).await
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Failure {
    Transient,
    UnknownOutcome,
    Expired,
    IdentityMismatch,
    Protocol,
    Draining,
}

impl From<Error> for Failure {
    fn from(error: Error) -> Self {
        match error {
            Error::Unavailable => Self::Transient,
            Error::Expired => Self::Expired,
            Error::Lost | Error::Busy => Self::IdentityMismatch,
            Error::Corrupt | Error::Capacity => Self::Protocol,
        }
    }
}

pub(super) async fn run(
    membership: Membership,
    store: impl RenewalStore,
    readiness: Readiness,
    id: String,
    mut confirmed: Lease,
) {
    let renewal = Renewal {
        membership: &membership,
        store: &store,
        readiness: &readiness,
        id: &id,
    };
    let mut acknowledged = confirmed.clone();
    let failure = loop {
        let deadline = confirmed.deadline;
        let next = async {
            time::sleep(RENEW).await;
            let (lease, view) = renewal.attempt(&confirmed, &mut acknowledged).await?;
            renewal.publish(deadline, view)?;
            Ok(lease)
        };
        tokio::select! {
            biased;
            _ = membership.control.requested() => break Failure::Draining,
            _ = time::sleep_until(deadline) => break Failure::Expired,
            result = next => match result {
                Ok(lease) => confirmed = lease,
                Err(failure) => break failure,
            },
        }
    };
    if failure != Failure::Draining {
        tracing::warn!(?failure, "replica membership authority withdrawn");
    }
    membership.control.start();
    readiness.replica_membership(false);
    membership.view.write().unwrap().instances.clear();
    if matches!(failure, Failure::IdentityMismatch | Failure::Protocol) {
        return;
    }
    acknowledged.member.draining = true;
    // A pending renewal may have advanced the row. Never overwrite a successor
    // during drain; the stored expiry bounds an unconfirmed row.
    if let Err(error) = store
        .write(&id, &acknowledged.member, acknowledged.version, None)
        .await
    {
        tracing::warn!(
            ?error,
            "replica membership drain marker unavailable; expiry retained"
        );
    }
}

struct Renewal<'a, S> {
    membership: &'a Membership,
    store: &'a S,
    readiness: &'a Readiness,
    id: &'a str,
}

impl<S: RenewalStore> Renewal<'_, S> {
    async fn attempt(
        &self,
        confirmed: &Lease,
        acknowledged: &mut Lease,
    ) -> Result<(Lease, View), Failure> {
        let mut backoff = FIRST_BACKOFF;
        let mut clock = self.read(|| self.store.clock(), &mut backoff).await?;
        ensure_live(confirmed, &clock)?;
        let mut member = confirmed.member.clone();
        member.until_ms = clock
            .millis
            .checked_add(LEASE.as_millis() as i64)
            .filter(|expiry| *expiry > confirmed.member.until_ms)
            .ok_or(Failure::Protocol)?;
        let version = confirmed.version.checked_add(1).ok_or(Failure::Protocol)?;
        let proposed = Lease {
            member,
            version,
            deadline: clock.started + LEASE,
        };

        let mut uncertain = false;
        let rows = loop {
            if self.membership.control.is_draining() {
                return Err(Failure::Draining);
            }
            ensure_live(confirmed, &clock)?;
            match self
                .store
                .write(
                    self.id,
                    &proposed.member,
                    confirmed.version,
                    Some(confirmed.member.until_ms),
                )
                .await
            {
                Ok(version) if version == proposed.version => {
                    *acknowledged = proposed.clone();
                    break self.read_members(confirmed, &mut backoff).await?;
                }
                Ok(_) => return Err(Failure::Protocol),
                Err(error @ (Error::Unavailable | Error::Busy)) => {
                    // A timeout can race commit. Any reattempt must use this
                    // exact successor and only after observing the previous row.
                    uncertain |= error == Error::Unavailable;
                    self.wait(
                        if uncertain {
                            Failure::UnknownOutcome
                        } else {
                            Failure::IdentityMismatch
                        },
                        &mut backoff,
                    )
                    .await;
                    clock = self.read(|| self.store.clock(), &mut backoff).await?;
                    ensure_live(confirmed, &clock)?;
                    let rows = self.read_members(confirmed, &mut backoff).await?;
                    match rows.iter().find(|(id, _, _)| id == self.id) {
                        Some((_, member, version))
                            if member == &proposed.member && *version == proposed.version =>
                        {
                            *acknowledged = proposed.clone();
                            break rows;
                        }
                        Some((_, member, version))
                            if uncertain
                                && member == &confirmed.member
                                && *version == confirmed.version => {}
                        _ => return Err(Failure::IdentityMismatch),
                    }
                }
                Err(error) => return Err(error.into()),
            }
        };
        // A read back from a newer clock may shorten the local horizon on a
        // clock jump. It cannot extend the original proposal.
        let remaining = proposed.member.until_ms.saturating_sub(clock.millis);
        if remaining <= 0 {
            return Err(Failure::Expired);
        }
        let proposed = Lease {
            deadline: proposed
                .deadline
                .min(clock.started + LEASE.min(Duration::from_millis(remaining as u64))),
            ..proposed
        };
        let view = Membership::view_for(rows, self.id, &proposed, &clock)?;
        Ok((proposed, view))
    }

    async fn read_members(
        &self,
        confirmed: &Lease,
        backoff: &mut Duration,
    ) -> Result<Members, Failure> {
        self.read(|| self.store.members(&confirmed.member.deployment), backoff)
            .await
    }

    async fn read<T, F: Future<Output = Result<T, Error>>>(
        &self,
        mut read: impl FnMut() -> F,
        backoff: &mut Duration,
    ) -> Result<T, Failure> {
        loop {
            match read().await {
                Ok(value) => return Ok(value),
                Err(Error::Unavailable) => self.wait(Failure::Transient, backoff).await,
                Err(error) => return Err(error.into()),
            }
        }
    }

    async fn wait(&self, failure: Failure, backoff: &mut Duration) {
        {
            let mut view = self.membership.view.write().unwrap();
            if !view.admission_paused {
                view.admission_paused = true;
                self.readiness.replica_membership(false);
                tracing::warn!(
                    ?failure,
                    "replica membership unconfirmed; pausing admission"
                );
            }
        }
        time::sleep(*backoff).await;
        *backoff = (*backoff * 2).min(MAX_BACKOFF);
    }

    fn publish(&self, confirmed_deadline: Instant, view: View) -> Result<(), Failure> {
        self.membership
            .control
            .while_running(|| {
                let mut current = self.membership.view.write().unwrap();
                let now = Instant::now();
                if now >= confirmed_deadline || now >= view.until {
                    return Err(Failure::Expired);
                }
                let resumed = current.admission_paused;
                *current = view;
                self.readiness.replica_membership(true);
                if resumed {
                    tracing::info!("replica membership confirmed; resuming admission");
                }
                Ok(())
            })
            .unwrap_or(Err(Failure::Draining))
    }
}

fn ensure_live(lease: &Lease, clock: &Clock) -> Result<(), Failure> {
    if Instant::now() >= lease.deadline || clock.millis >= lease.member.until_ms {
        return Err(Failure::Expired);
    }
    Ok(())
}

#[cfg(test)]
#[path = "membership_renewal_tests.rs"]
mod tests;
