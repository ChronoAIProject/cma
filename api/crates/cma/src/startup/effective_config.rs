//! Publish one immutable configuration snapshot across service generations.

use std::{
    io::{self, Write},
    sync::{Arc, Mutex},
    time::Instant,
};

use cma_effective_config::{Recorder, SanitizedSnapshot, StartupMetadata, StartupSnapshotCell};

pub(crate) struct Publication {
    pending: Mutex<Option<Recorder>>,
    snapshot: Arc<StartupSnapshotCell>,
    projection: crate::effective_config_readback::Projection,
}

impl Publication {
    pub(crate) fn new(recorder: Recorder, enabled: bool, started: Instant) -> Self {
        let snapshot = Arc::new(StartupSnapshotCell::new());
        Self {
            pending: Mutex::new(Some(recorder)),
            projection: crate::effective_config_readback::Projection::new(
                snapshot.clone(),
                enabled,
                started,
            ),
            snapshot,
        }
    }

    #[cfg(test)]
    pub(super) fn empty() -> Self {
        let snapshot = Arc::new(StartupSnapshotCell::new());
        Self {
            pending: Mutex::new(None),
            projection: crate::effective_config_readback::Projection::new(
                snapshot.clone(),
                false,
                Instant::now(),
            ),
            snapshot,
        }
    }

    pub(crate) fn projection(&self) -> crate::effective_config_readback::Projection {
        self.projection.clone()
    }

    #[cfg(test)]
    pub(crate) fn reader(&self) -> Arc<dyn cma_effective_config::SnapshotReader> {
        self.snapshot.clone()
    }

    fn install(&self) -> Option<Arc<SanitizedSnapshot>> {
        let Ok(mut pending) = self.pending.lock() else {
            tracing::warn!(
                code = "effective_config_capture_unavailable",
                "Configuration snapshot unavailable"
            );
            return None;
        };
        let recorder = pending.take()?;
        let Ok(snapshot) = StartupMetadata::current(crate::health::build_info::source_revision())
            .and_then(|metadata| recorder.freeze(metadata))
        else {
            tracing::warn!(
                code = "effective_config_encode_failed",
                "Configuration snapshot unavailable"
            );
            return None;
        };
        if !snapshot.hash_complete() {
            tracing::warn!(
                code = "effective_config_observation_incomplete",
                "Configuration snapshot is incomplete"
            );
        }
        self.snapshot.install(snapshot)
    }

    pub(crate) fn publish(&self) {
        let Some(snapshot) = self.install() else {
            return;
        };
        // Use a dedicated, one-shot writer so a blocked log sink cannot gate
        // startup or change the service's tracing filter.
        if std::thread::Builder::new()
            .name("effective-config-log".into())
            .spawn(move || {
                if io::stdout()
                    .lock()
                    .write_all(&snapshot.event_line())
                    .is_err()
                {
                    tracing::warn!(
                        code = "effective_config_write_failed",
                        "Configuration snapshot log unavailable"
                    );
                }
            })
            .is_err()
        {
            tracing::warn!(
                code = "effective_config_writer_unavailable",
                "Configuration snapshot log unavailable"
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use cma_effective_config::{Mode, Registry, Service};

    use super::*;

    #[test]
    fn successive_startup_generations_share_exactly_one_log_and_response_payload() {
        let publication = Publication::new(
            Recorder::new(Registry::new(Service::AgentManager, &[]), Mode::Execution),
            false,
            Instant::now(),
        );
        let reader = publication.reader();
        assert!(reader.startup_snapshot().is_none());
        let sink = publication.install().unwrap();
        assert!(publication.install().is_none());
        let served = reader.startup_snapshot().unwrap();
        assert!(Arc::ptr_eq(&sink, &served));
        let event = sink.event_line();
        let payload = event
            .windows(served.bytes().len())
            .filter(|window| *window == served.bytes())
            .count();
        assert_eq!(payload, 1);
    }
}
