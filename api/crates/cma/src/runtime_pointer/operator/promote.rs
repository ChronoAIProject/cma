//! Qualification-only operator promotion of the durable released runtime.
//!
//! A qualification lane follows no registry pointer, so its operator names the digest a lane
//! releases. The promotion commits one fenced transition, as a resolver's does: the lane
//! revision is compared and swapped, the writer cohort is fenced and the transition evidence
//! commits with it. It touches no pool target; Warm Pool v2 lanes follow the released runtime.
use layer2_core::released_runtime::{
    CandidateState, PromotionEvidence, ReleasedLane, ReleasedLaneRecord, ReleasedRuntimeRefusal,
};
use layer2_core::sandbox::SandboxStoreError;

use crate::store::{
    agent_ownership::admission::store_deadline,
    agent_worker_transaction::startup_transaction::WRITE_CONFLICT,
    contention_backoff,
    released_runtimes::{FenceOutcome, MongoReleasedRuntimes},
    start_transaction,
    transaction_terminal::{with_member_permit, GuardedTerminal as _},
    TRANSACTION_ATTEMPTS,
};

const USAGE: &str =
    "usage: cma --runtime-pointer promote <agent|machine> <repository@sha256:<64 hex digits>>";
const OPERATOR_SETTLE_WAIT: std::time::Duration = std::time::Duration::from_secs(150);
const SETTLE_POLL_MIN: std::time::Duration = std::time::Duration::from_millis(250);
const SETTLE_POLL_MAX: std::time::Duration = std::time::Duration::from_secs(1);

#[derive(Debug, thiserror::Error)]
pub(crate) enum PromotionRefusal {
    #[error("the image must be <repository>@sha256:<64 lowercase hex digits>")]
    Unpinned,
    #[error("the {0:?} runtime lane has not bootstrapped")]
    Missing(ReleasedLane),
    #[error("runtime pointer following is enabled on the {0:?} lane; freeze it first")]
    Following(ReleasedLane),
    #[error("the {0:?} lane still holds a frozen candidate whose provider work has not settled")]
    Candidate(ReleasedLane),
    #[error("unresolved legacy dispatches block an agent release")]
    LegacyDispatches,
    #[error(transparent)]
    Refused(#[from] ReleasedRuntimeRefusal),
    #[error(transparent)]
    Store(#[from] SandboxStoreError),
}

/// `cma --runtime-pointer promote <lane> <image>` prints the committed lane record.
pub(super) async fn command(arguments: &[String]) -> Result<(), String> {
    let (lane, image) = match arguments {
        [lane, image] if lane == "agent" => (ReleasedLane::Agent, image),
        [lane, image] if lane == "machine" => (ReleasedLane::Machine, image),
        _ => return Err(USAGE.into()),
    };
    if !pinned(image) {
        return Err(PromotionRefusal::Unpinned.to_string());
    }
    let config = match crate::config::StartupConfig::from_env()? {
        crate::config::StartupConfig::Execution(config) => config,
        _ => return Err("runtime pointer control requires execution configuration".into()),
    };
    let client = mongodb::Client::with_uri_str(&config.mongodb_uri)
        .await
        .map_err(|_| "connect to Agent Manager database")?;
    let lanes = MongoReleasedRuntimes::open(
        &client.database(&config.mongodb_database),
        &config.deployment_id,
    );
    let released = promote_when_settled(&lanes, lane, image, OPERATOR_SETTLE_WAIT)
        .await
        .map_err(|error| error.to_string())?;
    println!(
        "{}",
        serde_json::to_string(&released).map_err(|error| error.to_string())?
    );
    Ok(())
}

/// Promote `image` on a frozen `lane`, waiting up to `wait` for a recently rolled writer
/// cohort to finish settling before retrying the fenced transition.
pub(crate) async fn promote_when_settled(
    lanes: &MongoReleasedRuntimes,
    lane: ReleasedLane,
    image: &str,
    wait: std::time::Duration,
) -> Result<ReleasedLaneRecord, PromotionRefusal> {
    let deadline = tokio::time::Instant::now() + wait;
    loop {
        match promote(lanes, lane, image).await {
            Ok(released) => return Ok(released),
            Err(PromotionRefusal::Store(SandboxStoreError::Conflict)) => {}
            Err(refusal) => return Err(refusal),
        }
        if tokio::time::Instant::now() >= deadline {
            return Err(PromotionRefusal::Store(SandboxStoreError::Conflict));
        }
        let mut paused = false;
        while let Some(delay) = lanes.operator_cohort_wait(lane).await? {
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            if remaining.is_zero() {
                return Err(PromotionRefusal::Store(SandboxStoreError::Conflict));
            }
            tokio::time::sleep(delay.clamp(SETTLE_POLL_MIN, SETTLE_POLL_MAX).min(remaining)).await;
            paused = true;
        }
        if !paused {
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            if remaining.is_zero() {
                return Err(PromotionRefusal::Store(SandboxStoreError::Conflict));
            }
            tokio::time::sleep(SETTLE_POLL_MIN.min(remaining)).await;
        }
    }
}

/// Promote `image` on a frozen `lane` in one fenced transaction and return the committed
/// record. Promoting the active image again changes nothing, so a retried command converges.
pub(crate) async fn promote(
    lanes: &MongoReleasedRuntimes,
    lane: ReleasedLane,
    image: &str,
) -> Result<ReleasedLaneRecord, PromotionRefusal> {
    if !pinned(image) {
        return Err(PromotionRefusal::Unpinned);
    }
    let current = lanes
        .load(lane)
        .await?
        .ok_or(PromotionRefusal::Missing(lane))?;
    if !current.frozen {
        return Err(PromotionRefusal::Following(lane));
    }
    if current.active.image == image {
        return Ok(current);
    }
    if current.candidate.is_some() {
        return Err(PromotionRefusal::Candidate(lane));
    }
    let at = layer2_core::now_rfc3339();
    // The record this promotion replaces names its observation, so a retry reuses it.
    let observation_id = format!("operator:{}", current.revision);
    // A frozen lane refuses resolver steps. The promotion is therefore decided as a following
    // lane inside the transaction and committed frozen again; no state between is ever visible.
    let observed =
        current
            .enable_following()?
            .observe(image.to_owned(), observation_id.clone(), &at)?;
    let ready = observed.settle(&observation_id, CandidateState::Ready)?;
    let evidence = PromotionEvidence {
        image: image.to_owned(),
        observation_id,
        lane_revision: ready.revision,
    };
    let (promoted, transition) = ready.promote(&evidence, &at)?;
    let released = promoted.freeze()?;

    let deadline = store_deadline();
    let mut target_members = lanes.live_member_ids().await?;
    let mut last = None;
    let mut attempt = 0usize;
    let mut member_refreshes = 0usize;
    while attempt < TRANSACTION_ATTEMPTS {
        if tokio::time::timeout_at(deadline, contention_backoff(attempt))
            .await
            .is_err()
            || tokio::time::Instant::now() >= deadline
        {
            return Err(PromotionRefusal::Store(
                last.unwrap_or(SandboxStoreError::Conflict),
            ));
        }
        let admitted_set: std::collections::BTreeSet<String> =
            target_members.iter().cloned().collect();
        let (mut session, admission) = lanes
            .admitted_operator_session(&target_members, deadline)
            .await?;
        let result = with_member_permit(admission, async {
            start_transaction(&mut session).await.map_err(|error| {
                PromotionRefusal::Store(SandboxStoreError::Unavailable(error.to_string()))
            })?;
            let staged = async {
                match lanes
                    .fence_operator(lane, Some(&admitted_set), &mut session)
                    .await?
                {
                    FenceOutcome::Fenced(()) => {}
                    FenceOutcome::NeedMembers(members) => {
                        return Ok(FenceOutcome::NeedMembers(members));
                    }
                }
                if lane == ReleasedLane::Agent
                    && lanes.unresolved_legacy_dispatches(&mut session).await?
                {
                    return Err(PromotionRefusal::LegacyDispatches);
                }
                lanes
                    .replace(&current, observed.clone(), Some(&mut session))
                    .await?;
                lanes
                    .record_promotion(
                        &observed,
                        promoted.clone(),
                        transition.clone(),
                        &mut session,
                    )
                    .await?;
                lanes
                    .replace(&promoted, released.clone(), Some(&mut session))
                    .await?;
                Ok::<FenceOutcome<()>, PromotionRefusal>(FenceOutcome::Fenced(()))
            }
            .await;
            match staged {
                Ok(FenceOutcome::Fenced(())) => {
                    lanes.finish_promotion(&mut session, &transition).await?;
                    Ok(FenceOutcome::Fenced(()))
                }
                Ok(FenceOutcome::NeedMembers(members)) => {
                    let _ = session.abort_guarded().await;
                    Ok(FenceOutcome::NeedMembers(members))
                }
                Err(refusal) => {
                    // The command exits right after a refusal, before the background abort of a
                    // dropped session would reach the server. Abort in line, so no fence lock
                    // outlives it and no replica's writer lease lapses behind it.
                    let _ = session.abort_guarded().await;
                    Err(refusal)
                }
            }
        })
        .await;
        match result {
            Ok(FenceOutcome::Fenced(())) => return Ok(released),
            Ok(FenceOutcome::NeedMembers(members)) => {
                member_refreshes += 1;
                if member_refreshes > TRANSACTION_ATTEMPTS {
                    return Err(PromotionRefusal::Store(SandboxStoreError::Conflict));
                }
                target_members = members;
            }
            Err(PromotionRefusal::Store(error)) if matches!(&error, SandboxStoreError::Unavailable(text) if text == WRITE_CONFLICT) =>
            {
                last = Some(error);
                attempt += 1;
            }
            Err(refusal) => return Err(refusal),
        }
    }
    Err(PromotionRefusal::Store(
        last.unwrap_or(SandboxStoreError::Conflict),
    ))
}

fn pinned(image: &str) -> bool {
    image.rsplit_once('@').is_some_and(|(repository, digest)| {
        !repository.is_empty() && super::super::registry::valid_digest(digest)
    })
}

#[cfg(test)]
mod tests {
    use super::pinned;

    #[test]
    fn only_digest_pinned_images_are_promoted() {
        let digest = "0123456789abcdef".repeat(4);
        assert!(pinned(&format!(
            "localhost:5000/cma-runtime@sha256:{digest}"
        )));
        for image in [
            "localhost:5000/cma-runtime:latest".to_owned(),
            format!("@sha256:{digest}"),
            format!("cma-runtime@sha256:{}", digest.to_uppercase()),
            format!("cma-runtime@sha256:{}", &digest[1..]),
            format!("cma-runtime@sha512:{digest}"),
        ] {
            assert!(!pinned(&image), "{image}");
        }
    }
}
