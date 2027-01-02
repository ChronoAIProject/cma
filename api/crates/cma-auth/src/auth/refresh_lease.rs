use std::time::{Duration, SystemTime};

use layer2_core::{Authorization, StoreError, SubjectId};

use crate::access_renewal::{renewal_step, RenewalPoint, RenewalStep};
use crate::auth::persistence::{
    next_auth_counter, DurableSubjectTokens, SubjectAuthState, SubjectRefreshLease,
};
use crate::auth::{browser_session::expiry_is_live, token, AuthState};
use crate::renewal_checks::{lease_matches, lease_step, LeasePoint, LeaseStep};

const LEASE_LIFETIME: Duration = Duration::from_secs(45);
const WAIT_LIMIT: Duration = Duration::from_secs(20);
const POLL: Duration = Duration::from_millis(50);

pub(super) struct Claim {
    subject: SubjectId,
    incarnation: String,
    generation: u64,
    holder: String,
}

pub(super) enum Acquisition {
    Owned(Claim, SubjectAuthState),
    Current(SubjectAuthState),
}

pub(super) async fn read(
    auth: &AuthState,
    subject: &SubjectId,
) -> Result<SubjectAuthState, StoreError> {
    let state = auth.store.subject(subject).await?.ok_or_else(|| {
        StoreError::Unavailable("subject authority disappeared during refresh".into())
    })?;
    state.validate()?;
    if state.subject != *subject {
        return Err(StoreError::Malformed(
            "subject authority crossed identity".into(),
        ));
    }
    Ok(state)
}

// formal: blocked — Reread before claiming, wait on a live lease or failed replacement and reread before retrying. | async, MongoDB | Decided by renewal_checks::lease_step, rules::browser_expiry_is_live, access_renewal::renewal_step, access_renewal::renewal_source, access_renewal::verification_step, fencing::SubjectFencing::validate and fencing::next_auth_counter. | auth::refresh::tests::a_contended_lease_waits_and_a_lost_write_reads_the_winner
pub(super) async fn acquire(
    auth: &AuthState,
    observed: &SubjectAuthState,
    first: bool,
) -> Result<Acquisition, StoreError> {
    observed.validate()?;
    tokio::time::timeout(WAIT_LIMIT, async {
        loop {
            let current = read(auth, &observed.subject).await?;
            let lease = current.refresh_lease.as_ref();
            let inspect = |due, live| {
                lease_step(LeasePoint::Row {
                    incarnation: current.incarnation == observed.incarnation,
                    generation: current.token_generation == observed.token_generation,
                    first,
                    due,
                    tokens: current.tokens == observed.tokens,
                    had_handle: observed.access_handle.is_some(),
                    handle: current
                        .access_handle
                        .as_ref()
                        .map(|handle| Some(handle) == observed.access_handle.as_ref()),
                    lease: lease.map(|_| live),
                })
            };
            let mut due = None;
            let mut step = inspect(due, None);
            if step == LeaseStep::CheckDue {
                due = Some(super::due(&current));
                step = inspect(due, None);
            }
            if step == LeaseStep::CheckExpiry {
                step = inspect(
                    due,
                    lease.map(|row| expiry_is_live(row.expires_at, SystemTime::now())),
                );
            }
            match step {
                LeaseStep::Adopt => return Ok(Acquisition::Current(current)),
                LeaseStep::Reject => {
                    return Err(StoreError::Malformed(
                        "subject tokens changed without a generation".into(),
                    ))
                }
                LeaseStep::Write => {}
                _ => {
                    tokio::time::sleep(POLL).await;
                    continue;
                }
            }
            let holder = token::random_token();
            let mut next = current.clone();
            next.revision = next_auth_counter(current.revision)?;
            next.refresh_lease = Some(SubjectRefreshLease {
                holder: holder.clone(),
                expires_at: SystemTime::now() + LEASE_LIFETIME,
            });
            let replaced = auth
                .store
                .replace_subject(&current.incarnation, current.revision, next.clone())
                .await?;
            if lease_step(LeasePoint::Written { replaced }) == LeaseStep::Owned {
                return Ok(Acquisition::Owned(
                    Claim {
                        subject: current.subject,
                        incarnation: current.incarnation,
                        generation: current.token_generation,
                        holder,
                    },
                    next,
                ));
            }
            tokio::time::sleep(POLL).await;
        }
    })
    .await
    .map_err(|_| StoreError::Unavailable("subject refresh is already leased".into()))?
}

impl Claim {
    // formal: core — Compare the claim to the latest row without requiring an unexpired lease for release. | renewal_checks::lease_matches
    fn owns(&self, current: &SubjectAuthState) -> bool {
        lease_matches(
            current.incarnation == self.incarnation,
            current.token_generation == self.generation,
            current
                .refresh_lease
                .as_ref()
                .is_some_and(|lease| lease.holder == self.holder),
        )
    }

    // formal: blocked — Reread after exchange before conditionally replacing the latest revision, stopping on a read error. | async, MongoDB | Decided by access_renewal::lease_update with renewal_checks::lease_matches and rules::browser_expiry_is_live and person_access::ended_source and fencing::next_auth_counter and access_renewal::renewal_step with access_renewal::renewal_source, person_access::complete_row and fencing::SubjectFencing::validate. | auth::person_access::tests::renewal_tests::a_failed_reread_cannot_install_the_providers_answer
    pub(super) async fn finish(
        &self,
        auth: &AuthState,
        tokens: Option<DurableSubjectTokens>,
    ) -> Result<Option<SubjectAuthState>, StoreError> {
        use crate::access_renewal::{lease_update, LeaseUpdate};
        use crate::person_access::{ended_source, EndedSource};
        for attempts in 0.. {
            if renewal_step(RenewalPoint::Conflict { attempts }) == RenewalStep::Propagate {
                break;
            }
            let current = read(auth, &self.subject).await?;
            let lease = current.refresh_lease.as_ref();
            let revision = next_auth_counter(current.revision);
            let generation = next_auth_counter(current.token_generation);
            let ended = ended_source(current.renewal(), current.access_handle.is_some());
            let check = |live| {
                lease_update(
                    current.incarnation == self.incarnation,
                    current.token_generation == self.generation,
                    lease.is_some_and(|lease| lease.holder == self.holder),
                    live,
                    (revision.is_ok(), generation.is_ok()),
                    tokens.is_some(),
                    (ended == EndedSource::UseHandle).then_some(current.tokens.is_some()),
                )
            };
            if check(None) != LeaseUpdate::CheckExpiry {
                return Ok(None);
            }
            let live =
                lease.is_some_and(|lease| expiry_is_live(lease.expires_at, SystemTime::now()));
            let update = check(Some(live));
            // Preserve the latest grants and display state across a renewal.
            let mut next = current.clone();
            match update {
                LeaseUpdate::Lost | LeaseUpdate::CheckExpiry => return Ok(None),
                LeaseUpdate::Exhausted => return revision.and(generation).map(|_| None),
                LeaseUpdate::Install => next.tokens = tokens.clone(),
                LeaseUpdate::Handover => {
                    let expired = next
                        .tokens
                        .as_mut()
                        .ok_or_else(|| StoreError::Malformed("missing subject token".into()))?;
                    expired.refresh_token = None;
                    expired.expires_at = SystemTime::UNIX_EPOCH;
                }
                LeaseUpdate::MissingToken => {
                    return Err(StoreError::Malformed("missing subject token".into()))
                }
                LeaseUpdate::Clear => {
                    next.tokens = None;
                    next.access_handle = None;
                    next.authorization = Authorization::none();
                }
            }
            next.revision = revision?;
            next.token_generation = generation?;
            next.refresh_lease = None;
            if auth
                .store
                .replace_subject(&current.incarnation, current.revision, next.clone())
                .await?
            {
                return Ok(Some(next));
            }
        }
        Err(StoreError::Unavailable(
            "subject refresh completion remained contended".into(),
        ))
    }

    // formal: blocked — Check the current holder before release and reread on every failed replacement. | async, MongoDB | Decided by renewal_checks::lease_matches, access_renewal::renewal_step, access_renewal::verification_step, fencing::SubjectFencing::validate and fencing::next_auth_counter. | auth::refresh::tests::release_rereads_after_a_conflict_and_keeps_a_foreign_holder
    pub(super) async fn abandon(&self, auth: &AuthState) -> Result<(), StoreError> {
        for attempts in 0.. {
            if renewal_step(RenewalPoint::Conflict { attempts }) == RenewalStep::Propagate {
                break;
            }
            let current = read(auth, &self.subject).await?;
            if !self.owns(&current) {
                return Ok(());
            }
            let mut next = current.clone();
            next.revision = next_auth_counter(current.revision)?;
            next.refresh_lease = None;
            if auth
                .store
                .replace_subject(&current.incarnation, current.revision, next)
                .await?
            {
                return Ok(());
            }
        }
        Err(StoreError::Unavailable(
            "subject refresh release remained contended".into(),
        ))
    }
}
