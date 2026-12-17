//! Publish the early writer and the first durable release before serving.
use super::*;

impl RuntimePointerController {
    pub(crate) async fn register_boot(&self) -> Result<(), String> {
        self.release
            .lanes
            .publish_boot(&self.writer)
            .await
            .map_err(|error| error.to_string())
    }

    pub(crate) fn spawn_heartbeat(
        self: &Arc<Self>,
        mut ready: tokio::sync::watch::Receiver<bool>,
        mut shutdown: tokio::sync::watch::Receiver<bool>,
    ) -> tokio::task::JoinHandle<()> {
        #[cfg(feature = "qualification-hooks")]
        self.refresh_on_signal(shutdown.clone());
        let controller = self.clone();
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(Duration::from_secs(5));
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            let mut awaiting_ready = !*ready.borrow();
            loop {
                tokio::select! {
                    _ = shutdown.changed() => break,
                    changed = ready.changed(), if awaiting_ready => {
                        let is_ready = *ready.borrow();
                        if is_ready || changed.is_err() {
                            awaiting_ready = false;
                        }
                        if !is_ready {
                            continue;
                        }
                        if let Err(error) = controller.release.lanes.renew_writer(&controller.writer, true).await {
                            tracing::warn!(%error, "runtime pointer writer heartbeat failed");
                        }
                    }
                    _ = tick.tick() => {
                        let is_ready = *ready.borrow();
                        if is_ready {
                            awaiting_ready = false;
                        }
                        if let Err(error) = controller.release.lanes.renew_writer(&controller.writer, is_ready).await {
                            tracing::warn!(%error, "runtime pointer writer heartbeat failed");
                        }
                        if let Err(error) = controller.release.refresh().await {
                            tracing::warn!(%error, "durable runtime release refresh failed");
                        }
                    }
                }
            }
            if let Err(error) = controller
                .release
                .lanes
                .remove_writer(&controller.writer)
                .await
            {
                tracing::warn!(%error, "runtime pointer writer lease removal deferred");
            }
        })
    }

    /// A qualification lane moves the durable pointer from another process. SIGUSR1 asks this
    /// member to refresh at once, so a moved release wakes its lanes without the next heartbeat.
    #[cfg(feature = "qualification-hooks")]
    fn refresh_on_signal(self: &Arc<Self>, mut shutdown: tokio::sync::watch::Receiver<bool>) {
        use tokio::signal::unix::{signal, SignalKind};

        let mut requested = match signal(SignalKind::user_defined1()) {
            Ok(requested) => requested,
            Err(error) => {
                tracing::warn!(%error, "runtime release refresh signal is unavailable");
                return;
            }
        };
        let controller = self.clone();
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = shutdown.changed() => break,
                    received = requested.recv() => {
                        if received.is_none() {
                            break;
                        }
                        if let Err(error) = controller.release.refresh().await {
                            tracing::warn!(%error, "signalled runtime release refresh failed");
                        }
                    }
                }
            }
        });
    }

    pub(crate) async fn bootstrap(&self) -> Result<(), String> {
        let captured = self
            .release
            .refresh()
            .await
            .map_err(|error| error.to_string())?;
        for (lane, pin) in [
            (ReleasedLane::Agent, Some(captured.agent.as_str())),
            (ReleasedLane::Machine, captured.machine.as_deref()),
        ] {
            if let Some(pin) = pin {
                self.bootstrap_lane(lane, pin).await?;
            }
        }
        self.release
            .refresh()
            .await
            .map_err(|error| error.to_string())?;
        Ok(())
    }

    async fn bootstrap_lane(&self, lane: ReleasedLane, pin: &str) -> Result<(), String> {
        // An existing lane is already the durable authority; Warm Pool v2
        // prepares capacity for its active image without a startup wait.
        if self.load_lane(lane).await?.is_some() {
            return Ok(());
        }
        // The Machine lane is published only after the Agent lane exists.
        if lane == ReleasedLane::Machine && self.load_lane(ReleasedLane::Agent).await?.is_none() {
            return Ok(());
        }
        let epoch = self
            .cutover_epoch
            .ok_or("first runtime pointer publication requires a controller cutover epoch")?;
        self.release
            .lanes
            .verify_cutover(epoch, &self.writer)
            .await
            .map_err(|error| format!("verify {lane:?} runtime pointer cutover: {error}"))?;
        let record = ReleasedLaneRecord::bootstrap(lane, pin.into(), &layer2_core::now_rfc3339())
            .map_err(|_| format!("{lane:?} runtime pin is not a valid release"))?;
        match self
            .release
            .lanes
            .publish_bootstrap(&self.writer, &record, epoch)
            .await
        {
            Ok(()) => Ok(()),
            // A concurrent writer may have published first; its record wins.
            Err(SandboxStoreError::Conflict) => self
                .load_lane(lane)
                .await?
                .map(|_| ())
                .ok_or_else(|| format!("{lane:?} runtime pointer publication conflicted")),
            Err(error) => Err(format!("publish {lane:?} runtime pointer: {error}")),
        }
    }

    async fn load_lane(&self, lane: ReleasedLane) -> Result<Option<ReleasedLaneRecord>, String> {
        self.release
            .lanes
            .load(lane)
            .await
            .map_err(|error| error.to_string())
    }
}
