use super::{Arc, DebtCandidate, Document, KeyIssuer, SecretValue, SubjectId};
use crate::outbox::credential::{
    CredentialFailure, ExactKeyDisposition, ExactKeyReceipt, ExactKeyRetirement,
};
use crate::outbox::home::{HomeReleaseFailure, HomeRetirementAuthority, RecoveredHome};
use crate::sandbox::credential::OwnerTokenSource;
use crate::store::outbox_debts::{AttemptError, ClaimToken, HomeReleaseTarget};
use layer2_core::DerivedOpKey;
use layer3_adapter::agent_sandbox::NativePoolCleanup;

pub(super) struct Grant(pub(super) SubjectId);

#[async_trait::async_trait]
impl OwnerTokenSource for Grant {
    async fn token_for(&self, owner: &SubjectId) -> Result<Option<SecretValue>, String> {
        assert_eq!(*owner, self.0);
        Ok(Some(SecretValue::new("synthetic-owner-grant".into())))
    }
}

pub(super) struct Provider(pub(super) Arc<KeyIssuer>, pub(super) &'static str);

#[async_trait::async_trait]
impl ExactKeyRetirement for Provider {
    async fn revoke_with_receipt(
        &self,
        owner: &SubjectId,
        provider_identity: &str,
        key_id: &str,
        grant: &SecretValue,
        effect_key: Option<&DerivedOpKey>,
        current: &(dyn Fn() -> bool + Send + Sync),
    ) -> Result<ExactKeyReceipt, CredentialFailure> {
        assert_eq!(provider_identity, self.0.provider_identity());
        assert_eq!(key_id, self.1);
        assert!(effect_key.is_some() && current());
        self.0
            .revoke(key_id, grant.expose())
            .await
            .map_err(|error| {
                assert!(matches!(
                    error,
                    cma_am_auth::auth::keys::KeyIssuerError::Refused(503)
                ));
                CredentialFailure::Retry(AttemptError::Unavailable)
            })?;
        assert!(current());
        Ok(ExactKeyReceipt {
            provider_identity: provider_identity.into(),
            owner: owner.clone(),
            key_id: key_id.into(),
            receipt_id: "fixture-key-revoked".into(),
            revision: 1,
            disposition: ExactKeyDisposition::Revoked,
        })
    }
}

pub(super) struct NoHomeEffects;

#[async_trait::async_trait]
impl HomeRetirementAuthority for NoHomeEffects {
    async fn fence_allocator(
        &self,
        _: &DebtCandidate,
        _: &HomeReleaseTarget,
        _: &str,
        _: &(dyn Fn() -> bool + Send + Sync),
    ) -> Result<(), HomeReleaseFailure> {
        panic!("credential-only retirement cannot fence a Home");
    }

    async fn recover_migrated(
        &self,
        _: &DebtCandidate,
        _: &Document,
    ) -> Result<RecoveredHome, HomeReleaseFailure> {
        panic!("credential-only retirement cannot recover a Home");
    }

    async fn checkpoint_cleanup(
        &self,
        _: &ClaimToken,
        _: &str,
        _: &NativePoolCleanup,
        _: &NativePoolCleanup,
    ) -> Result<NativePoolCleanup, HomeReleaseFailure> {
        panic!("credential-only retirement cannot change Home cleanup");
    }
}
