//! Report Desktop preparation without polling an already-ready Agent.

use std::future::Future;

use crate::{
    desktop_prepared_rules::{desktop_preparation_route, DesktopPreparationRoute},
    existing_sandbox_driver::ExistingSandboxProgress,
};

const RUNNING: ExistingSandboxProgress = (
    "desktop_preparation",
    "running",
    "Preparing the Agent desktop; the first task is retained",
);
const READY: ExistingSandboxProgress = (
    "desktop_preparation",
    "ready",
    "Desktop prepared; Live requires an observed frame",
);

// formal: blocked — Preserve the exact two-event write on a ready Desktop and place single writes around the original Agent wait only when needed. | original lifecycle writer and authenticated Agent wait | desktop_preparation_route | lifecycle_readiness::desktop_preparation_keeps_the_original_effects
pub async fn prepare_desktop_agent<E, Pair, Report, Wait>(
    already_ready: bool,
    desktop: bool,
    pair: impl FnOnce(ExistingSandboxProgress, ExistingSandboxProgress) -> Pair,
    mut report: impl FnMut(ExistingSandboxProgress) -> Report,
    wait: impl FnOnce() -> Wait,
) -> Result<(), E>
where
    Pair: Future<Output = Result<(), E>>,
    Report: Future<Output = Result<(), E>>,
    Wait: Future<Output = Result<(), E>>,
{
    match desktop_preparation_route(already_ready, desktop) {
        DesktopPreparationRoute::Complete => Ok(()),
        DesktopPreparationRoute::ReportPair => pair(RUNNING, READY).await,
        DesktopPreparationRoute::Wait => wait().await,
        DesktopPreparationRoute::ReportAndWait => {
            report(RUNNING).await?;
            wait().await?;
            report(READY).await
        }
    }
}
