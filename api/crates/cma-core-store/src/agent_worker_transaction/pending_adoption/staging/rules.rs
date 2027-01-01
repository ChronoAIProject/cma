//! Decide how a witness is admitted before its log is staged, and what the commit of that admission proves.
use crate::agent_admission_errors::rules::AdmissionError;
use crate::agent_capacity_recovery::observations::rules::{Outcome, Stage};
use cma_kit_mongo::transactions::CommitResolution;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// How the stored witness continues one admission.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AdmissionStep {
    Reuse,
    Admit,
    Refuse,
}

/// What the gates allow for a witness that is not admitted yet.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GateStep {
    Admit,
    Skip,
    Refuse,
}

/// The witness that the new one takes the place of.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Replaced<W> {
    Nothing,
    Witness(W),
    Refused,
}

/// What the end of an admission allows, and how it is counted.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AdmissionEnd {
    pub admitted: bool,
    pub count: Option<(Stage, Outcome)>,
}

// Rule — A witness is admitted only under a work lease that ends after the present time.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires forall |expires: &'a str, now: &'a str| #[trigger] later.requires((expires, now)),
        crate::rules::answers_once_each(later),
    ensures adoption_work_lease_rule(expires, now, later, result),
))]
pub fn work_lease_open<'a, F: Fn(&'a str, &'a str) -> bool>(
    expires: Option<&'a str>,
    now: &'a str,
    later: F,
) -> bool {
    match expires {
        Some(expires) => later(expires, now),
        None => false,
    }
}

// Rule — The same witness reuses its admission; a new one needs the unchanged earlier witness and the switch.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures adoption_admission_rule(same_witness, same_earlier, enabled, result)))]
pub fn admission_step(same_witness: bool, same_earlier: bool, enabled: bool) -> AdmissionStep {
    if same_witness {
        AdmissionStep::Reuse
    } else if same_earlier && enabled {
        AdmissionStep::Admit
    } else {
        AdmissionStep::Refuse
    }
}

// Rule — A closed gate skips a first admission and refuses one that replaces a witness.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures adoption_gate_rule(selected, replaces, result)))]
pub fn gate_step(selected: bool, replaces: bool) -> GateStep {
    match (selected, replaces) {
        (true, _) => GateStep::Admit,
        (false, false) => GateStep::Skip,
        (false, true) => GateStep::Refuse,
    }
}

// Rule — An earlier witness is replaced as it was read, and only when it permits that.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures adoption_marker_rule(earlier, permitted, result)))]
pub fn replaced_witness<W>(earlier: Option<W>, permitted: bool) -> Replaced<W> {
    match earlier {
        None => Replaced::Nothing,
        Some(earlier) if permitted => Replaced::Witness(earlier),
        Some(_) => Replaced::Refused,
    }
}

// Rule — Only a known commit is staged; it counts as new or as repeated, and a failed one is not counted.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures adoption_admission_end_rule(resolution, fresh, result)))]
pub fn admission_end<E>(resolution: CommitResolution<E>, fresh: bool) -> AdmissionEnd {
    match resolution {
        CommitResolution::Committed => AdmissionEnd {
            admitted: true,
            count: Some((
                Stage::Admitted,
                if fresh {
                    Outcome::Committed
                } else {
                    Outcome::Replay
                },
            )),
        },
        CommitResolution::Unknown(_) => AdmissionEnd {
            admitted: false,
            count: Some((Stage::Blocked, Outcome::Unknown)),
        },
        CommitResolution::Retry(_) => AdmissionEnd {
            admitted: false,
            count: Some((Stage::Blocked, Outcome::KnownAbort)),
        },
        CommitResolution::Failed(_) => AdmissionEnd {
            admitted: false,
            count: None,
        },
    }
}

// Rule — A domain error is reported unchanged, a duplicate Agent as a conflict and a driver error as unavailable.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures adoption_error_rule(error, conflict, unavailable, result)))]
pub fn staging_error<D, E>(error: AdmissionError<D, E>, conflict: D, unavailable: D) -> D {
    match error {
        AdmissionError::Domain(error) => error,
        AdmissionError::AgentDuplicate => conflict,
        AdmissionError::Driver(_) => unavailable,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct AdoptionPosition<'a, M> {
    pub agent: &'a str,
    pub schema: i64,
    pub revision: i64,
    pub sequence: i64,
    pub fence: i64,
    pub holder: &'a str,
    pub expires: &'a str,
    pub marker: M,
}

// Rule — A staged witness names the unchanged Agent position, work lease and earlier marker.
#[cfg_attr(verus_keep_ghost, verus_spec(guard => ensures adoption_position_guard_rule(agent, schema, position, holder, expires, marker, &guard)))]
pub fn admission_position<'a, M>(
    agent: &'a str,
    schema: i64,
    position: (i64, i64, i64),
    holder: &'a str,
    expires: &'a str,
    marker: M,
) -> AdoptionPosition<'a, M> {
    let (revision, sequence, fence) = position;
    AdoptionPosition {
        agent,
        schema,
        revision,
        sequence,
        fence,
        holder,
        expires,
        marker,
    }
}
