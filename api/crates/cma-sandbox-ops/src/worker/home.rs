//! Qualify a provider Home observation against its durable preimage.
use std::future::Future;

use layer2_core::sandbox::{Sandbox, SandboxHome};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("home_spec.rs");

// Admitting an early Agent advances the parent's activity timestamps and revision.
// Reuse this provider result only when the rest of its preimage is unchanged.
// formal: core — Normalize only activity metadata and the previous Home before qualifying the provider observation | worker::home::home_observation_matches
pub fn retain_home_observation(
    mut observed: Sandbox,
    previous: Option<Box<SandboxHome>>,
    mut current: Sandbox,
) -> Option<Sandbox> {
    let observed_revision = observed.revision;
    let activity_current = current.last_activity_at >= observed.last_activity_at;
    let home = std::mem::replace(&mut observed.lifecycle.home, previous);
    observed.revision = current.revision;
    observed.updated_at.clone_from(&current.updated_at);
    observed
        .last_activity_at
        .clone_from(&current.last_activity_at);
    if !home_observation_matches(
        observed_revision,
        current.revision,
        activity_current,
        observed == current,
    ) {
        return None;
    }
    current.lifecycle.home = home;
    Some(current)
}

// Rule — A provider Home observation survives a nondecreasing activity revision only when its remaining preimage is unchanged.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures home_observation_rule(observed_revision, current_revision, activity_current, exact_preimage, result)))]
pub fn home_observation_matches(
    observed_revision: u64,
    current_revision: u64,
    activity_current: bool,
    exact_preimage: bool,
) -> bool {
    current_revision >= observed_revision && activity_current && exact_preimage
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColdHomeJournal {
    Journaled,
    Plain,
    ObserveCapability,
}

// Rule — The persisted journal wins, a Home without that marker is plain, and only an unassigned Home observes capability.
#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures cold_home_journal_rule(has_journal, has_home, route)))]
pub fn cold_home_journal(has_journal: bool, has_home: bool) -> ColdHomeJournal {
    if has_journal {
        ColdHomeJournal::Journaled
    } else if has_home {
        ColdHomeJournal::Plain
    } else {
        ColdHomeJournal::ObserveCapability
    }
}

// formal: blocked — Preview the reservation only on the capability path and keep the exact preview for either capability answer. | Adapter future | cold_home_journal | home_worker::cold_home_journal_previews_only_unassigned_homes
pub async fn select_cold_home_journal<Reservation, Error>(
    has_journal: bool,
    has_home: bool,
    preview: impl Future<Output = Result<(Reservation, bool), Error>>,
) -> Result<(bool, Option<Reservation>), Error> {
    match cold_home_journal(has_journal, has_home) {
        ColdHomeJournal::Journaled => Ok((true, None)),
        ColdHomeJournal::Plain => Ok((false, None)),
        ColdHomeJournal::ObserveCapability => {
            let (reservation, supported) = preview.await?;
            Ok((supported, Some(reservation)))
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColdHomeWrite {
    Applied,
    StaleFence,
    Superseded,
    StoreError,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColdHomeWriteRefusal {
    CustodyLost,
    Retry,
}

// Rule — Journal apply keeps the journal, a fenced refusal falls back to plain confirmation, and a Store error retries.
#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures cold_home_begin_result_rule(observed, route)))]
pub fn cold_home_begin_result(observed: ColdHomeWrite) -> Result<bool, ColdHomeWriteRefusal> {
    match observed {
        ColdHomeWrite::Applied => Ok(true),
        ColdHomeWrite::StaleFence | ColdHomeWrite::Superseded => Ok(false),
        ColdHomeWrite::StoreError => Err(ColdHomeWriteRefusal::Retry),
    }
}

// Rule — Plain dispatch and progress need applied writes; a stale fence loses custody while other refusals retry.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cold_home_publish_result_rule(observed, result)))]
pub fn cold_home_publish_result(observed: ColdHomeWrite) -> Result<(), ColdHomeWriteRefusal> {
    match observed {
        ColdHomeWrite::Applied => Ok(()),
        ColdHomeWrite::StaleFence => Err(ColdHomeWriteRefusal::CustodyLost),
        ColdHomeWrite::Superseded | ColdHomeWrite::StoreError => Err(ColdHomeWriteRefusal::Retry),
    }
}

// formal: blocked — Observe journal admission only for the chosen route, then confirm plain dispatch only if needed. | Store futures | cold_home_begin_result, cold_home_publish_result | home_worker::cold_home_confirm_observes_only_the_selected_writes
pub async fn confirm_cold_home_dispatch(
    try_journal: bool,
    begin: impl Future<Output = ColdHomeWrite>,
    confirm_plain: impl Future<Output = ColdHomeWrite>,
) -> Result<bool, ColdHomeWriteRefusal> {
    if try_journal && cold_home_begin_result(begin.await)? {
        return Ok(true);
    }
    cold_home_publish_result(confirm_plain.await)?;
    Ok(false)
}
