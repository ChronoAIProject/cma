#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("stages_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum Stage {
    Inventory,
    Allocation,
    Measured,
    Source,
    Write,
    Authority,
}

impl Stage {
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures stage_label(self, result)))]
    pub fn label(self) -> &'static str {
        match self {
            Self::Inventory => "inventory",
            Self::Allocation => "allocation",
            Self::Measured => "measured",
            Self::Source => "source",
            Self::Write => "write",
            Self::Authority => "authority",
        }
    }

    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures stage_slot(self, result)))]
    pub fn slot(self) -> usize {
        match self {
            Self::Inventory => 0,
            Self::Allocation => 1,
            Self::Measured => 2,
            Self::Source => 3,
            Self::Write => 4,
            Self::Authority => 5,
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures observed_stage_label_rule(stage, result)))]
pub fn observed_stage_label(stage: Option<Stage>) -> &'static str {
    match stage {
        Some(stage) => stage.label(),
        None => "none",
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum Outcome {
    Cancelled,
    Failed,
    Complete,
}

impl Outcome {
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures outcome_label(self, result)))]
    pub fn label(self) -> &'static str {
        match self {
            Self::Cancelled => "cancelled",
            Self::Failed => "failed",
            Self::Complete => "complete",
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct Progress {
    pub failed_stage: Option<Stage>,
    pub outcome: Outcome,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures report_trace_new_rule(result)
))]
pub fn initial_progress() -> Progress {
    Progress {
        failed_stage: None,
        outcome: Outcome::Cancelled,
    }
}

impl Progress {
    #[cfg_attr(verus_keep_ghost, verus_spec(
        ensures report_trace_observe_rule(old(self), final(self), stage, accepted)
    ))]
    pub fn observe(&mut self, stage: Stage, accepted: bool) {
        if !accepted {
            self.failed_stage = Some(stage);
            self.outcome = Outcome::Failed;
        }
    }

    #[cfg_attr(verus_keep_ghost, verus_spec(
        ensures report_trace_finish_rule(old(self), final(self), succeeded)
    ))]
    pub fn finish(&mut self, succeeded: bool) {
        self.outcome = if succeeded { Outcome::Complete } else { Outcome::Failed };
    }
}
