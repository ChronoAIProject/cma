//! Order the guarded dispatch transaction before a Restart effect is sent.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("restart_dispatch_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct DispatchFacts<'a, Row, Stored, Pin> {
    pub fence: Option<bool>,
    pub owner_fenced: bool,
    pub row: Option<Option<&'a Row>>,
    pub runtime: Option<bool>,
    pub stored: Option<&'a Stored>,
    pub credit: Option<bool>,
    pub pin: Option<&'a Pin>,
    pub matches: Option<bool>,
    pub written: Option<bool>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum DispatchStep<'a, Row, Stored, Pin> {
    CheckFence,
    FenceOwner,
    ReadRow,
    CheckRuntime(&'a Row),
    CheckCredit,
    Create,
    Decode(&'a Stored),
    CheckPin(&'a Pin),
    Write(&'a Pin),
    Unchanged,
    Conflict,
    CreditRestricted,
    Pinned(&'a Pin),
}

// Rule — Check custody, owner, row and runtime before credit. Only a fresh pin checks credit and a refusal wins over a mismatched request. Reuse a stored pin and send only after the guarded write.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures restart_dispatch_step_rule(facts, step)))]
pub fn dispatch_step<'a, Row, Stored, Pin>(
    facts: &DispatchFacts<'a, Row, Stored, Pin>,
) -> DispatchStep<'a, Row, Stored, Pin> {
    match facts.fence {
        None => return DispatchStep::CheckFence,
        Some(false) => return DispatchStep::Unchanged,
        Some(true) => {}
    }
    if !facts.owner_fenced {
        return DispatchStep::FenceOwner;
    }
    let row = match facts.row {
        None => return DispatchStep::ReadRow,
        Some(None) => return DispatchStep::Unchanged,
        Some(Some(row)) => row,
    };
    match facts.runtime {
        None => return DispatchStep::CheckRuntime(row),
        Some(false) => return DispatchStep::Conflict,
        Some(true) => {}
    }
    if facts.stored.is_none() {
        match facts.credit {
            None => return DispatchStep::CheckCredit,
            Some(false) => return DispatchStep::CreditRestricted,
            Some(true) => {}
        }
    }
    let pin = match facts.pin {
        Some(pin) => pin,
        None => match facts.stored {
            Some(stored) => return DispatchStep::Decode(stored),
            None => return DispatchStep::Create,
        },
    };
    match facts.matches {
        None => return DispatchStep::CheckPin(pin),
        Some(false) => return DispatchStep::Conflict,
        Some(true) => {}
    }
    match facts.written {
        None => DispatchStep::Write(pin),
        Some(false) => DispatchStep::Unchanged,
        Some(true) => DispatchStep::Pinned(pin),
    }
}
