#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

// Rule — Every fence that a write carries must still hold. A write without a fence has none to lose.
#[cfg_attr(verus_keep_ghost, verus_spec(hold => ensures writer_fences_hold_rule(settings, execution, trigger, hold)))]
pub fn writer_fences_hold(
    settings: Option<bool>,
    execution: Option<bool>,
    trigger: Option<bool>,
) -> bool {
    !matches!(settings, Some(false))
        && !matches!(execution, Some(false))
        && !matches!(trigger, Some(false))
}

// Rule — A claimed prompt waits while the owner that runs it cannot start one.
#[cfg_attr(verus_keep_ghost, verus_spec(waits => ensures prompt_waits_rule(claimed, prompt, owner_ready, waits)))]
pub fn prompt_waits(claimed: bool, prompt: bool, owner_ready: Option<bool>) -> bool {
    claimed && prompt && matches!(owner_ready, Some(false))
}

// Rule — The access is read for a fenced command whose write names its Sandbox.
#[cfg_attr(verus_keep_ghost, verus_spec(reads => ensures reads_access_rule(fenced, guarded, reads)))]
pub fn reads_access(fenced: bool, guarded: bool) -> bool {
    fenced && guarded
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParentSource {
    /// The write carries no guard.
    Unguarded,
    /// The Sandbox of the access that was read.
    Access,
    /// The row that the guard names.
    Stored,
}

// Rule — A guard takes the Sandbox of the access only when both name the same one.
#[cfg_attr(verus_keep_ghost, verus_spec(source => ensures admission_parent_rule(guarded, same, source)))]
pub fn admission_parent(guarded: bool, same: Option<bool>) -> ParentSource {
    if !guarded {
        return ParentSource::Unguarded;
    }
    match same {
        Some(true) => ParentSource::Access,
        _ => ParentSource::Stored,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WriterProof {
    /// The settings fence against the current access.
    Settings,
    /// The binding and the execution fence against the current access.
    Execution,
    /// The policy of the Sandbox. The command was admitted without a fence.
    Policy,
    /// The write runs no command, or its Trigger proves it elsewhere.
    Checked,
}

// Rule — The first fence of a write proves its writer. A claimed command without any fence needs the policy of its Sandbox.
#[cfg_attr(verus_keep_ghost, verus_spec(proof => ensures writer_proof_rule(settings, execution, claimed, trigger, proof)))]
pub fn writer_proof(settings: bool, execution: bool, claimed: bool, trigger: bool) -> WriterProof {
    if settings {
        WriterProof::Settings
    } else if execution {
        WriterProof::Execution
    } else if claimed && !trigger {
        WriterProof::Policy
    } else {
        WriterProof::Checked
    }
}

// Rule — A command without a fence is admitted only for a personal Sandbox. A Sandbox without a policy is personal.
#[cfg_attr(verus_keep_ghost, verus_spec(admits => ensures policy_admits_rule(personal, admits)))]
pub fn policy_admits(personal: Option<bool>) -> bool {
    match personal {
        Some(personal) => personal,
        None => true,
    }
}

// Rule — The payer is asked for every write, except that of a claimed command, which asks at its binding, and the sole delivery event of a running Interrupt.
#[cfg_attr(verus_keep_ghost, verus_spec(asks => ensures asks_payer_rule(claimed, interrupt, delivery, asks)))]
pub fn asks_payer(claimed: bool, interrupt: Option<bool>, delivery: bool) -> bool {
    !claimed && !(matches!(interrupt, Some(true)) && delivery)
}
