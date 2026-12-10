//! Separate live and retained polling lanes share the per-Sandbox lease.
use super::*;
use futures_util::TryStreamExt;
use std::sync::Arc;

impl MongoSandboxStore {
    pub(crate) fn spawn_usage_meter(
        self: Arc<Self>,
        stop: tokio::sync::watch::Receiver<bool>,
    ) -> tokio::task::JoinHandle<()> {
        tokio::spawn(async move {
            let live_seconds = self
                .usage_capture
                .as_ref()
                .map_or(300, |capture| capture.live_checkpoint_seconds());
            let holder = uuid::Uuid::new_v4().to_string();
            tokio::join!(
                self.meter_lane(LIVE_STATUSES, live_seconds, &holder, stop.clone()),
                self.meter_lane(RETAINED_STATUSES, 300, &holder, stop),
            );
        })
    }

    async fn meter_lane(
        &self,
        statuses: &[SandboxStatus],
        cadence: u64,
        holder: &str,
        mut stop: tokio::sync::watch::Receiver<bool>,
    ) {
        loop {
            tokio::select! {
                _ = stop.changed() => break,
                result = async {
                    self.checkpoint_usage(statuses, cadence, holder).await?;
                    if statuses == RETAINED_STATUSES {
                        super::checkpoint_finalization::recover(self, holder).await?;
                    }
                    Ok::<(), SandboxStoreError>(())
                } => {
                    if let Err(error) = result {
                        tracing::error!(%error, "sandbox usage checkpoint failed");
                    }
                }
            }
            // Wait from the end of the sweep to avoid missing an entire
            // interval solely because the previous claim took milliseconds.
            tokio::select! {
                _ = stop.changed() => break,
                _ = tokio::time::sleep(std::time::Duration::from_secs(cadence)) => {}
            }
        }
    }

    pub(super) async fn checkpoint_usage(
        &self,
        statuses: &[SandboxStatus],
        cadence: u64,
        holder: &str,
    ) -> Result<(), SandboxStoreError> {
        for status in statuses {
            let mut after = String::new();
            loop {
                let mut cursor = self
                    .sandboxes
                    .find(doc! {"status":status.as_str(), "_id":{"$gt":&after}})
                    .hint(mongodb::options::Hint::Name(
                        "sandboxes_maintenance_page".into(),
                    ))
                    .projection(UsageCheckpointAuthority::projection())
                    .sort(doc! {"_id":1})
                    .limit(100)
                    .await
                    .map_err(unavailable)?;
                let mut count = 0;
                while let Some(document) = cursor.try_next().await.map_err(unavailable)? {
                    after = document
                        .get_str("_id")
                        .map_err(|_| {
                            SandboxStoreError::Corrupt("invalid checkpoint identity".into())
                        })?
                        .to_owned();
                    count += 1;
                    let result = async {
                        let authority = UsageCheckpointAuthority::read(&document)?;
                        if let Some(lease) =
                            CheckpointLease::claim(self, &authority.sandbox_id, holder, cadence)
                                .await?
                        {
                            self.checkpoint_claimed(&authority, &lease, cadence).await?;
                        }
                        Ok::<(), SandboxStoreError>(())
                    }
                    .await;
                    if let Err(error) = result {
                        match error {
                            SandboxStoreError::Corrupt(_) => {
                                tracing::error!("usage checkpoint held for damaged evidence");
                            }
                            SandboxStoreError::Conflict => {
                                tracing::debug!("usage checkpoint superseded");
                            }
                            error => return Err(error),
                        }
                    }
                }
                if count < 100 {
                    break;
                }
                tokio::task::yield_now().await;
            }
        }
        Ok(())
    }

    pub(in crate::store::sandbox_usage) async fn checkpoint_claimed(
        &self,
        authority: &UsageCheckpointAuthority,
        lease: &CheckpointLease,
        cadence: u64,
    ) -> Result<UsageCheckpointOutcome, SandboxStoreError> {
        let millis = u64::try_from(lease.observed_at.timestamp_millis())
            .map_err(|_| SandboxStoreError::Corrupt("invalid checkpoint clock".into()))?;
        let at = layer2_core::rfc3339_at(
            std::time::UNIX_EPOCH + std::time::Duration::from_millis(millis),
        );
        let checkpoint = self.checkpoint_attempt(
            &authority.sandbox_id,
            &at,
            false,
            authority,
            Some((lease, cadence)),
        );
        tokio::pin!(checkpoint);
        let renewal = std::time::Duration::from_secs(checkpoint_lease::RENEW_SECONDS);
        let mut ticks = tokio::time::interval_at(tokio::time::Instant::now() + renewal, renewal);
        loop {
            tokio::select! {
                result = &mut checkpoint => return result,
                _ = ticks.tick() => {
                    // Keep polling the transaction while renewal waits on the
                    // lease document. Otherwise a transactional write can
                    // block the renewal while its own commit is suspended.
                    tokio::select! {
                        result = &mut checkpoint => return result,
                        result = lease.renew(self) => {
                            if let Err(error) = result {
                                tracing::warn!(%error, "usage checkpoint renewal refused");
                                return checkpoint.await;
                            }
                        }
                    }
                }
            }
        }
    }
}
