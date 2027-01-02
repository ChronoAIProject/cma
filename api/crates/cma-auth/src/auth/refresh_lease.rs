use std::time::{Duration, SystemTime};

use layer2_core::{Authorization, StoreError, SubjectId};

use crate::auth::persistence::{
    next_auth_counter, DurableSubjectTokens, SubjectAuthState, SubjectRefreshLease,
};
use crate::auth::{token, AuthState};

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

pub(super) async fn acquire(
    auth: &AuthState,
    observed: &SubjectAuthState,
    first: bool,
) -> Result<Acquisition, StoreError> {
    observed.validate()?;
    tokio::time::timeout(WAIT_LIMIT, async {
        loop {
            let current = read(auth, &observed.subject).await?;
            if changed(observed, &current) || (!first && !super::due(&current)) {
                return Ok(Acquisition::Current(current));
            }
            if current.tokens != observed.tokens || current.access_handle != observed.access_handle
            {
                return Err(StoreError::Malformed(
                    "subject tokens changed without a generation".into(),
                ));
            }
            if current
                .refresh_lease
                .as_ref()
                .is_some_and(|lease| lease.expires_at > SystemTime::now())
            {
                tokio::time::sleep(POLL).await;
                continue;
            }
            let holder = token::random_token();
            let mut next = current.clone();
            next.revision = next_auth_counter(current.revision)?;
            next.refresh_lease = Some(SubjectRefreshLease {
                holder: holder.clone(),
                expires_at: SystemTime::now() + LEASE_LIFETIME,
            });
            if auth
                .store
                .replace_subject(&current.incarnation, current.revision, next.clone())
                .await?
            {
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

pub(super) fn changed(observed: &SubjectAuthState, current: &SubjectAuthState) -> bool {
    observed.incarnation != current.incarnation
        || observed.token_generation != current.token_generation
}

impl Claim {
    fn owns(&self, current: &SubjectAuthState) -> bool {
        current.incarnation == self.incarnation
            && current.token_generation == self.generation
            && current
                .refresh_lease
                .as_ref()
                .is_some_and(|lease| lease.holder == self.holder)
    }

    // formal: blocked — Reread after exchange before conditionally replacing the latest revision, stopping on a read error. | async, MongoDB | Decided by access_renewal::lease_update and person_access::ended_source and fencing::next_auth_counter and access_renewal::renewal_step with access_renewal::renewal_source, person_access::complete_row and fencing::SubjectFencing::validate. | auth::person_access::tests::renewal_tests::a_failed_reread_cannot_install_the_providers_answer
    pub(super) async fn finish(
        &self,
        auth: &AuthState,
        tokens: Option<DurableSubjectTokens>,
    ) -> Result<Option<SubjectAuthState>, StoreError> {
        use crate::access_renewal::{
            lease_update, renewal_step, LeaseUpdate, RenewalPoint, RenewalStep,
        };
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
            let live = lease.is_some_and(|lease| lease.expires_at > SystemTime::now());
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

    pub(super) async fn abandon(&self, auth: &AuthState) -> Result<(), StoreError> {
        for _ in 0..32 {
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
