use vstd::prelude::proof;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn same_pin(left: ProfilePin<'_>, right: ProfilePin<'_>) -> bool {
    left.id@ == right.id@ && left.revision == right.revision
}

pub open spec fn first_pin(pins: Seq<ProfilePin<'_>>, at: int) -> bool {
    forall|i: int| 0 <= i < at ==> !same_pin(#[trigger] pins[i], pins[at])
}

pub open spec fn first_pin_rule(pins: &[ProfilePin<'_>], at: usize, first: bool) -> bool {
    first <==> at < pins@.len() && first_pin(pins@, at as int)
}

pub open spec fn trigger_profile_key(key: Seq<u8>) -> bool {
    seq![b't', b'r', b'i', b'g', b'g', b'e', b'r', b'-', b'p', b'r', b'o', b'f', b'i', b'l', b'e', b':'].is_prefix_of(key)
}

pub open spec fn pin_filled(workspace: &str, pins: Seq<ProfilePin<'_>>, at: int, agent: ProfileAgent<'_>) -> bool {
    &&& 0 <= at < pins.len()
    &&& agent.workspace@ == workspace@
    &&& same_pin(agent.profile, pins[at])
    &&& match agent.admission {
        ProfileAdmission::Position { index, key } => index == at && agent.creation_key@ == key@,
        ProfileAdmission::Trigger => trigger_profile_key(agent.creation_key.spec_bytes()) && first_pin(pins, at),
        ProfileAdmission::Other => false,
    }
}

pub open spec fn filled_pin_rule(
    workspace: &str, pins: &[ProfilePin<'_>], at: usize, agent: &ProfileAgent<'_>, filled: bool,
) -> bool {
    filled <==> pin_filled(workspace, pins@, at as int, *agent)
}

pub open spec fn empty_pin(workspace: &str, pins: Seq<ProfilePin<'_>>, at: int, agents: Seq<ProfileAgent<'_>>) -> bool {
    forall|i: int| 0 <= i < agents.len() ==> !pin_filled(workspace, pins, at, #[trigger] agents[i])
}

pub open spec fn some_pin_empty(workspace: &str, pins: Seq<ProfilePin<'_>>, agents: Seq<ProfileAgent<'_>>) -> bool {
    exists|at: int| 0 <= at < pins.len() && #[trigger] empty_pin(workspace, pins, at, agents)
}

pub open spec fn pending_pins_rule(
    status: WorkspaceStatus, workspace: &str, pins: &[ProfilePin<'_>], agents: &[ProfileAgent<'_>], pending: bool,
) -> bool {
    pending <==> status is Ready && some_pin_empty(workspace, pins@, agents@)
}

} // verus!
