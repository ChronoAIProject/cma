//! Channel-unbind outbox delivery helpers extracted to keep `outbox::worker` compact.

use std::sync::Arc;

use cma_sandbox_ops::outbox_channel::deliver_channel;
use layer2_core::DerivedOpKey;

use super::worker::{digest, Failure};
use crate::{
    auth::persistence::SecretValue,
    gateway::{
        unbind::{ConnectionCustody, QualifiedUnbind, UnbindAuthority, UnbindFailure},
        GatewayBots,
    },
    store::outbox_debts::{AttemptError, AttemptResult, DebtCandidate, UnbindTarget},
};

pub(crate) struct QualifiedChannelDebt {
    pub owner: layer2_core::resource_access::ResourceOwner,
    pub grant: SecretValue,
    pub targets: Vec<QualifiedChannelTarget>,
}

pub(crate) struct QualifiedChannelTarget {
    pub original: UnbindTarget,
    pub connection: ConnectionCustody,
    pub requalified: Option<UnbindTarget>,
}

#[async_trait::async_trait]
pub(crate) trait ChannelDebtAuthority: Send + Sync {
    async fn qualify(
        &self,
        debt: &DebtCandidate,
        targets: &[UnbindTarget],
        after_version_conflict: bool,
    ) -> Result<QualifiedChannelDebt, UnbindFailure>;
}

pub(crate) struct ChannelEffects {
    pub gateway: Arc<GatewayBots>,
    pub authority: Arc<dyn ChannelDebtAuthority>,
}

pub(super) async fn deliver_channels(
    channels: Option<&ChannelEffects>,
    row: &DebtCandidate,
    targets: &[UnbindTarget],
    current: &(dyn Fn() -> bool + Send + Sync),
) -> Result<AttemptResult, Failure> {
    let key = row
        .effect_key("unbind", &digest(targets)?)
        .ok_or(Failure::Retry(AttemptError::ProofUnavailable))?;
    let channels = channels.ok_or(Failure::Retry(AttemptError::Unavailable))?;
    let key = &key;
    let evidence_id = deliver_channel(
        |after_conflict| unbind(channels, row, targets, key, current, after_conflict),
        |error| matches!(error, UnbindFailure::VersionConflict),
    )
    .await
    .map_err(unbind_failure)?;
    Ok(AttemptResult::Settled { evidence_id })
}

async fn unbind(
    channels: &ChannelEffects,
    debt: &DebtCandidate,
    targets: &[UnbindTarget],
    key: &DerivedOpKey,
    current: &(dyn Fn() -> bool + Send + Sync),
    after_version_conflict: bool,
) -> Result<String, UnbindFailure> {
    if !current() {
        return Err(UnbindFailure::CustodyLost);
    }
    let qualified = channels
        .authority
        .qualify(debt, targets, after_version_conflict)
        .await?;
    let proofs: Vec<_> = qualified
        .targets
        .iter()
        .map(|target| QualifiedUnbind {
            target: &target.original,
            connection: target.connection,
            requalified: target
                .requalified
                .as_ref()
                .filter(|_| after_version_conflict),
        })
        .collect();
    if !current() {
        return Err(UnbindFailure::CustodyLost);
    }
    channels
        .gateway
        .unbind_targets(
            UnbindAuthority {
                debt_owner: &debt.owner_id,
                resource_owner: &qualified.owner,
                grant: &qualified.grant,
                qualified_targets: &proofs,
            },
            targets,
            key,
            current,
        )
        .await
}

fn unbind_failure(error: UnbindFailure) -> Failure {
    match error {
        UnbindFailure::Retry(error) => Failure::Retry(error),
        UnbindFailure::Permanent(error) => Failure::Permanent(error),
        UnbindFailure::CustodyLost => Failure::CustodyLost,
        UnbindFailure::VersionConflict => Failure::Retry(AttemptError::ProofUnavailable),
    }
}
