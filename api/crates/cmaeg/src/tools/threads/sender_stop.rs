//! Single-process Channel closing. This is not cross-replica stop aggregation.
use super::dispatch_barrier::{DispatchBarrier, DispatchBarrierTable, DispatchPermit};
use super::sender_stop_store::Store;
use crate::records::{mongo::sender_stop::*, RecordClient, RecordError};
use cma_resource_execution_protocol::{sender::*, Digest, EffectJournalV1, Generation, OpaqueId};
use cmaeg_core::{channel::ChannelDefinition, seal::MasterKeyRing};
use std::{sync::Arc, time::Duration};

pub(crate) fn digest(value: &impl serde::Serialize) -> Digest {
    Digest::new(&crate::discord::mutation::hash(value)).expect("SHA-256 digest")
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum StopError {
    #[error("thread authority revoked")]
    Revoked,
    #[error("sender stop capacity exhausted")]
    Capacity,
    #[error("sender stop is pending; retry the original channel mutation")]
    Uncertain,
    #[error(transparent)]
    Storage(#[from] RecordError),
    #[error(transparent)]
    Evidence(#[from] SenderStopWriteError),
}

pub struct SenderStopCoordinator {
    pub(super) table: DispatchBarrierTable,
    store: Store,
    sender: SenderIdentityV1,
    issuer: Digest,
    drain_timeout: Duration,
    #[cfg(test)]
    pub(super) recheck_gate: std::sync::Mutex<Option<super::sender_stop_tests::Gate>>,
}

pub(super) struct Closing {
    request: SenderStopRequestV1,
    operation: Digest,
    barrier: Option<(Generation, EffectJournalV1)>,
    complete: bool,
    kind: ClosingKind,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ClosingKind {
    Update,
    Delete,
}

impl Closing {
    fn accepts_publication(&self, version: u64) -> bool {
        self.kind == ClosingKind::Update
            && self.complete
            && self
                .barrier
                .as_ref()
                .is_some_and(|(_, effects)| effects.unresolved_count == 0)
            && matches!(self.request.closing,
                SenderClosingV1::Channel { watermark, .. } if version > watermark.get())
    }
}

/// Only a completed close may admit the version published by that mutation.
pub(crate) struct ClosedChannel {
    barrier: Arc<DispatchBarrier>,
    operation: Digest,
}

impl ClosedChannel {
    pub async fn published(self, version: u64) {
        let mut closing = self.barrier.closing.lock().await;
        if closing
            .as_ref()
            .is_some_and(|c| c.operation == self.operation && c.accepts_publication(version))
            && self.barrier.reopen(version)
        {
            *closing = None;
        }
    }
}

impl SenderStopCoordinator {
    pub fn new(records: RecordClient, keys: Arc<MasterKeyRing>, issuer: &str) -> Self {
        let instance = uuid::Uuid::new_v4().to_string();
        let boot = uuid::Uuid::new_v4().to_string();
        Self {
            table: DispatchBarrierTable::default(),
            store: Store::new(records, keys),
            sender: SenderIdentityV1 {
                instance: OpaqueId::new(&instance).unwrap(),
                incarnation: digest(&("cmaeg.sender-incarnation.v1", &instance, &boot)),
                boot: OpaqueId::new(&boot).unwrap(),
            },
            issuer: digest(&issuer),
            drain_timeout: Duration::from_secs(10),
            #[cfg(test)]
            recheck_gate: std::sync::Mutex::new(None),
        }
    }

    pub(crate) async fn open(
        records: RecordClient,
        keys: Arc<MasterKeyRing>,
        issuer: &str,
    ) -> Result<Self, StopError> {
        let coordinator = Self::new(records, keys, issuer);
        if !coordinator.store.refresh().await? {
            tracing::warn!(
                migration = "gateway-sender-stop-v1",
                scope = "local_process",
                "sender stop migration pending; only local dispatch barriers are available"
            );
        }
        Ok(coordinator)
    }

    fn scope(&self, definition: &ChannelDefinition) -> Digest {
        digest(&(
            &self.issuer,
            &definition.record_id,
            &definition.created_at,
            &definition.owner,
        ))
    }

    pub(crate) fn begin_dispatch(
        &self,
        definition: &ChannelDefinition,
        version: u64,
        operation: Digest,
    ) -> Result<DispatchPermit, StopError> {
        self.table
            .channel(self.scope(definition))?
            .begin(version, operation)
    }

    pub(crate) async fn close_channel(
        &self,
        definition: &ChannelDefinition,
        version: u64,
        operation: Digest,
    ) -> Result<ClosedChannel, StopError> {
        self.close(definition, version, operation, ClosingKind::Update)
            .await
    }

    pub(crate) async fn close_for_delete(
        &self,
        definition: &ChannelDefinition,
        version: u64,
        operation: Digest,
    ) -> Result<(), StopError> {
        self.close(definition, version, operation, ClosingKind::Delete)
            .await
            .map(drop)
    }

    async fn close(
        &self,
        definition: &ChannelDefinition,
        version: u64,
        operation: Digest,
        kind: ClosingKind,
    ) -> Result<ClosedChannel, StopError> {
        let barrier = self.table.channel(self.scope(definition))?;
        // Raise admission synchronously before any storage await or cancel point.
        barrier.close();
        tokio::time::timeout(self.drain_timeout, async {
            let mut closing = barrier.closing.lock().await;
            barrier.close();
            if closing.is_none() {
                *closing = Some(Closing {
                    request: self.request(definition, version, &operation)?,
                    operation: operation.clone(),
                    barrier: None,
                    complete: false,
                    kind,
                });
            }
            let closing = closing.as_mut().unwrap();
            if closing.operation != operation || closing.kind != kind {
                return Err(StopError::Uncertain);
            }
            // Refresh until the migration appears; an installed but unusable store is an error.
            self.store.refresh().await?;
            self.store
                .write(&closing.request, SenderStopWrite::Request)
                .await?;
            if closing.barrier.is_none() {
                closing.barrier = Some(barrier.drain().await?);
            }
            let (sequence, effects) = closing.barrier.as_ref().unwrap();
            let verified = VerifiedBarrier::verify(
                &closing.request,
                *sequence,
                effects,
                OriginalSenderStopBarrier {
                    request: &closing.request,
                    sequence: *sequence,
                    effects,
                },
            )?;
            self.store
                .write(&closing.request, SenderStopWrite::Barrier(verified))
                .await?;
            let SenderClosingV1::Channel { watermark, .. } = closing.request.closing else {
                unreachable!()
            };
            let receipt = SenderStopReceiptV1 {
                protocol: 1,
                request: closing.request.clone(),
                durable_watermark: watermark,
                barrier_sequence: *sequence,
                stop_sequence: sequence.successor().map_err(|_| StopError::Capacity)?,
                submitters_closed: true,
                effects: effects.clone(),
            };
            self.store
                .write(
                    &closing.request,
                    SenderStopWrite::Receipt {
                        receipt: &receipt,
                        barrier: verified,
                    },
                )
                .await?;
            closing.complete = true;
            Ok(ClosedChannel {
                barrier: barrier.clone(),
                operation,
            })
        })
        .await
        .map_err(|_| StopError::Uncertain)?
    }

    fn request(
        &self,
        definition: &ChannelDefinition,
        version: u64,
        operation: &Digest,
    ) -> Result<SenderStopRequestV1, StopError> {
        let scope = self.scope(definition);
        let generation = Generation::new(version).map_err(|_| StopError::Capacity)?;
        let channel = ChannelAuthorityV1 {
            issuer: self.issuer.clone(),
            record_incarnation: scope.clone(),
            owner_kind: match definition.owner.kind {
                cmaeg_core::profile::NyxIdIdentityKind::Human => ChannelOwnerKindV1::Person,
                cmaeg_core::profile::NyxIdIdentityKind::Organization => {
                    ChannelOwnerKindV1::Organization
                }
                _ => return Err(StopError::Uncertain),
            },
            owner_subject: digest(&definition.owner.subject),
            generation,
        };
        // This registration covers the local channel's Discord thread submitter.
        // The journal binds each admitted event, custody, target and operation.
        Ok(SenderStopRequestV1 {
            protocol: 1,
            registration: digest(&(&scope, &self.sender, "discord-thread-submitter")),
            sender: self.sender.clone(),
            closing: SenderClosingV1::Channel {
                operation_id: operation.clone(),
                authority: channel.clone(),
                watermark: generation,
            },
            channel,
            basis: SenderBasisV1::Owner {},
            source_consumer: digest(&(&definition.sources, &definition.routing)),
            custody: digest(&(&scope, version)),
            origin: scope.clone(),
            credential_config: digest(&definition.to_blob_json()["secrets"]),
            target: scope,
            effect_id: OpaqueId::new("discord-thread-channel-stop").unwrap(),
            request_digest: operation.clone(),
        })
    }

    #[cfg(test)]
    pub(crate) fn recording(&mut self) -> Arc<super::sender_stop_store::Recording> {
        self.store.recording()
    }

    #[cfg(test)]
    pub(super) fn timeout(&mut self, timeout: Duration) {
        self.drain_timeout = timeout;
    }

    #[cfg(test)]
    pub(crate) fn is_closing(&self, definition: &ChannelDefinition) -> bool {
        self.table
            .channel(self.scope(definition))
            .unwrap()
            .is_closing()
    }

    pub(crate) async fn recover_publication(
        &self,
        definition: &ChannelDefinition,
        version: u64,
        operation: Digest,
    ) {
        if definition.mutation.is_some() {
            return;
        }
        if let Some(barrier) = self.table.existing(&self.scope(definition)) {
            ClosedChannel { barrier, operation }
                .published(version)
                .await;
        }
    }

    /// Call only with a validated, authoritative record read, never a cached snapshot.
    pub(crate) fn observe_publication(&self, definition: &ChannelDefinition, version: u64) {
        if definition.mutation.is_some()
            || definition
                .creation
                .as_ref()
                .is_some_and(|creation| !creation.ready)
        {
            return;
        }
        let Some(barrier) = self.table.existing(&self.scope(definition)) else {
            return;
        };
        // A credential recheck may hold a dispatch permit that the close is draining.
        let Ok(mut closing) = barrier.closing.try_lock() else {
            return;
        };
        if closing
            .as_ref()
            .is_some_and(|c| c.accepts_publication(version))
            && barrier.reopen(version)
        {
            *closing = None;
        }
    }
}
