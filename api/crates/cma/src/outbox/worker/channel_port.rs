//! Bind channel debt delivery to the current claim and Gateway ports.

use std::sync::Arc;

use cma_sandbox_ops::outbox_channel::{
    channel_requalified, channel_requalifying, ChannelAttempt, ChannelFault,
};
use cma_sandbox_ops::outbox_channel_delivery::{deliver_channels, ChannelDeliveryPort};
use layer2_core::DerivedOpKey;

use super::{digest, Failure};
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

// formal: core — Project the prepared effect key and original Gateway binding, then forward the selected result. | cma_sandbox_ops::outbox_channel::channel_prepare
pub(super) async fn deliver(
    channels: Option<&ChannelEffects>,
    row: &DebtCandidate,
    targets: &[UnbindTarget],
    current: &(dyn Fn() -> bool + Send + Sync),
) -> Result<AttemptResult, Failure> {
    let key = row.effect_key("unbind", &digest(targets)?);
    let port = channels.map(|channels| ChannelPort {
        channels,
        row,
        targets,
        current,
    });
    let evidence_id = deliver_channels(key, port.as_ref())
        .await
        .map_err(channel_failure)?;
    Ok(AttemptResult::Settled { evidence_id })
}

struct ChannelPort<'a> {
    channels: &'a ChannelEffects,
    row: &'a DebtCandidate,
    targets: &'a [UnbindTarget],
    current: &'a (dyn Fn() -> bool + Send + Sync),
}

struct PreparedChannel<'a> {
    qualified: &'a QualifiedChannelDebt,
    proofs: Vec<QualifiedUnbind<'a>>,
}

#[async_trait::async_trait]
impl ChannelDeliveryPort for ChannelPort<'_> {
    type Key = DerivedOpKey;
    type Qualified = QualifiedChannelDebt;
    type Prepared<'a>
        = PreparedChannel<'a>
    where
        Self: 'a;
    type Failure = AttemptError;

    // formal: no decision — Read the same live claim observation.
    fn is_current(&self) -> bool {
        (self.current)()
    }

    // formal: core — Bind the original debt and targets and pass the checked attempt phase. | cma_sandbox_ops::outbox_channel::channel_requalifying
    async fn qualify(
        &self,
        attempt: ChannelAttempt,
    ) -> Result<Self::Qualified, ChannelFault<Self::Failure>> {
        self.channels
            .authority
            .qualify(self.row, self.targets, channel_requalifying(attempt))
            .await
            .map_err(observe_unbind_failure)
    }

    // formal: core — Project each qualified target in order and use channel_requalified for its optional replacement evidence. | cma_sandbox_ops::outbox_channel::channel_requalified
    fn prepare<'a>(
        &'a self,
        qualified: &'a Self::Qualified,
        attempt: ChannelAttempt,
    ) -> Self::Prepared<'a> {
        let proofs: Vec<_> = qualified
            .targets
            .iter()
            .map(|target| QualifiedUnbind {
                target: &target.original,
                connection: target.connection,
                requalified: channel_requalified(attempt, target.requalified.as_ref()),
            })
            .collect();
        PreparedChannel { qualified, proofs }
    }

    // formal: no decision — Submit the original Gateway request with projected qualified evidence.
    async fn send<'a>(
        &'a self,
        key: &'a Self::Key,
        prepared: Self::Prepared<'a>,
    ) -> Result<String, ChannelFault<Self::Failure>> {
        let PreparedChannel { qualified, proofs } = prepared;
        self.channels
            .gateway
            .unbind_targets(
                UnbindAuthority {
                    debt_owner: &self.row.owner_id,
                    resource_owner: &qualified.owner,
                    grant: &qualified.grant,
                    qualified_targets: &proofs,
                },
                self.targets,
                key,
                self.current,
            )
            .await
            .map_err(observe_unbind_failure)
    }
}

// formal: no decision — Project the typed Gateway refusal and preserve its original payload.
fn observe_unbind_failure(error: UnbindFailure) -> ChannelFault<AttemptError> {
    match error {
        UnbindFailure::Retry(error) => ChannelFault::Retry(error),
        UnbindFailure::Permanent(error) => ChannelFault::Permanent(error),
        UnbindFailure::CustodyLost => ChannelFault::CustodyLost,
        UnbindFailure::VersionConflict => ChannelFault::VersionConflict,
    }
}

// formal: core — Map the exact proved channel completion to the existing outbox failure vocabulary. | cma_sandbox_ops::outbox_channel::channel_finish
fn channel_failure(error: ChannelFault<AttemptError>) -> Failure {
    match error {
        ChannelFault::Retry(error) => Failure::Retry(error),
        ChannelFault::Permanent(error) => Failure::Permanent(error),
        ChannelFault::CustodyLost => Failure::CustodyLost,
        ChannelFault::VersionConflict | ChannelFault::ProofUnavailable => {
            Failure::Retry(AttemptError::ProofUnavailable)
        }
        ChannelFault::Unavailable => Failure::Retry(AttemptError::Unavailable),
    }
}
