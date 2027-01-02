use layer2_core::{Authorization, StoreError, SubjectId};

use super::{persistence, AuthState};
use crate::{profile::Profile, DurableSubjectTokens, SignInSubject, SubjectAuthState};

impl AuthState {
    pub async fn store_sign_in(
        &self,
        subject: SubjectId,
        tokens: DurableSubjectTokens,
        authorization: Authorization,
        profile: Profile,
    ) -> Result<(), StoreError> {
        for _ in 0..32 {
            let mut next = SubjectAuthState::new(
                subject.clone(),
                authorization.clone(),
                profile.clone(),
                Some(tokens.clone()),
            );
            let current = match self.store.subject(&subject).await {
                Ok(current) => current,
                Err(error) => {
                    if self.publish_sign_in(SignInSubject::Unfenced, next).await? {
                        // A legacy replacement cannot identify the prior token.
                        self.identity_store.clear();
                        self.bearer_verifications
                            .detach(tokens.access_token.expose())
                            .await;
                        self.notify_sandbox_renewals(&subject).await;
                        return Ok(());
                    }
                    return Err(error);
                }
            };
            let previous = if let Some(current) = &current {
                if current.subject != subject {
                    return Err(StoreError::Malformed(
                        "subject authority crossed identity".into(),
                    ));
                }
                next.access_handle = current.access_handle.clone();
                next.revision = persistence::next_auth_counter(current.revision)?;
                next.token_generation = persistence::next_auth_counter(current.token_generation)?;
                SignInSubject::Current {
                    incarnation: &current.incarnation,
                    revision: current.revision,
                }
            } else {
                SignInSubject::Absent
            };
            let replaced = self.publish_sign_in(previous, next).await?;
            if replaced {
                // Fence the incoming credential before releasing any retry
                // that was verifying a different, prior credential.
                self.identity_store
                    .invalidate_token(tokens.access_token.expose());
            }
            // A lost compare-and-swap also means the observed subject changed.
            // Invalidate its credential on every attempt, never other users'.
            if let Some(prior) = current
                .and_then(|state| state.tokens)
                .filter(|prior| !replaced || prior.access_token != tokens.access_token)
            {
                self.identity_store
                    .invalidate_token(prior.access_token.expose());
            }
            if replaced {
                self.bearer_verifications
                    .detach(tokens.access_token.expose())
                    .await;
                self.notify_sandbox_renewals(&subject).await;
                return Ok(());
            }
        }
        Err(StoreError::Unavailable(
            "subject sign-in remained contended".into(),
        ))
    }

    pub(super) async fn publish_sign_in(
        &self,
        previous: SignInSubject<'_>,
        next: SubjectAuthState,
    ) -> Result<bool, StoreError> {
        if self.retirement_wake_enabled() {
            let stored = self
                .store
                .store_sign_in_with_retirement_wake(previous, next)
                .await?;
            if stored {
                self.notify_retirement_wake();
            }
            return Ok(stored);
        }
        match previous {
            SignInSubject::Absent => self.store.insert_subject(next).await,
            SignInSubject::Unfenced => self.store.replace_unfenced_subject(next).await,
            SignInSubject::Current {
                incarnation,
                revision,
            } => {
                self.store
                    .replace_subject(incarnation, revision, next)
                    .await
            }
        }
    }
}
