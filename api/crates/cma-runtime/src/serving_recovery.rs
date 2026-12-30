//! Plan recovery from observed installation and shared file-read evidence.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("serving_recovery_spec.rs");

use crate::decisions::{recover_install_phase, Phase};

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum ObservedInstallation {
    Absent,
    Completed,
    Inherited,
    Terminal,
}

/// A retained Home supplies readiness. Otherwise only a completed install supplies it.
#[cfg_attr(verus_keep_ghost, verus_spec(phase => ensures observed_installation_phase_rule(state, home_ready, phase)))]
pub fn observed_installation_phase(
    state: ObservedInstallation,
    home_ready: Option<bool>,
) -> Option<Phase> {
    let ready = match home_ready {
        Some(ready) => ready,
        None => matches!(state, ObservedInstallation::Completed),
    };
    recover_install_phase(
        matches!(
            state,
            ObservedInstallation::Completed | ObservedInstallation::Inherited
        ),
        ready,
    )
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum FileReadRequest<'a> {
    List {
        path: &'a str,
        protected: &'a [String],
    },
    Read {
        bound: bool,
        path: &'a str,
        protected: &'a [String],
    },
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct SharedFileRead<'a> {
    pub path: &'a str,
    pub protected: &'a [String],
}

/// Only listings and reads with an existing Home binding may use the read gate.
#[cfg_attr(verus_keep_ghost, verus_spec(read => ensures shared_read_request_rule(request, read)))]
pub fn shared_read_request(request: FileReadRequest<'_>) -> Option<SharedFileRead<'_>> {
    match request {
        FileReadRequest::List { path, protected }
        | FileReadRequest::Read {
            bound: true,
            path,
            protected,
        } => Some(SharedFileRead { path, protected }),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct HomeReadEvidence {
    pub installation_ready: bool,
    pub journal_absent: Option<bool>,
    pub conflicting_bindings: Option<usize>,
    pub unbound_conflicts: Option<usize>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HomeReadStep {
    Exclusive,
    InspectJournal,
    InspectBindings,
    InspectUnbound,
    Shared,
}

/// Continue the existing ordered checks only when the current observation allows it.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures shared_file_execution_rule(evidence, step)))]
pub fn shared_file_execution_step(evidence: HomeReadEvidence) -> HomeReadStep {
    if !evidence.installation_ready {
        return HomeReadStep::Exclusive;
    }
    match evidence.journal_absent {
        None => return HomeReadStep::InspectJournal,
        Some(false) => return HomeReadStep::Exclusive,
        Some(true) => {}
    }
    match evidence.conflicting_bindings {
        None => return HomeReadStep::InspectBindings,
        Some(0) => {}
        Some(_) => return HomeReadStep::Exclusive,
    }
    match evidence.unbound_conflicts {
        None => HomeReadStep::InspectUnbound,
        Some(0) => HomeReadStep::Shared,
        Some(_) => HomeReadStep::Exclusive,
    }
}
