use cma_sandbox_domain::profile_roster::*;
use cma_sandbox_domain::status::WorkspaceStatus;
use vstd::prelude::*;

verus! {

pub fn check_first_pin() {
    let pins = [ProfilePin { id: "a", revision: 1 }, ProfilePin { id: "a", revision: 2 }, ProfilePin { id: "a", revision: 1 }];
    let first = first_profile_pin(&pins, 0);
    let revised = first_profile_pin(&pins, 1);
    let repeated = first_profile_pin(&pins, 2);
    let absent = first_profile_pin(&pins, 3);
    proof {
        assert(same_pin(pins@[0], pins@[2]));
        assert(!same_pin(pins@[0], pins@[1]));
    }
    assert(first && revised && !repeated && !absent); // checks first_pin_rule with profile_roster_client::check_first_pin in profile_roster_cases::a_trigger_fills_only_the_first_equal_pin
}

pub fn check_filled_pin() {
    let pins = [ProfilePin { id: "a", revision: 1 }];
    let exact_row = ProfileAgent {
        workspace: "w", profile: ProfilePin { id: "a", revision: 1 },
        admission: ProfileAdmission::Position { index: 0, key: "k" }, creation_key: "k",
    };
    let moved_row = ProfileAgent {
        workspace: "w", profile: ProfilePin { id: "a", revision: 1 },
        admission: ProfileAdmission::Position { index: 1, key: "k" }, creation_key: "k",
    };
    let revised_row = ProfileAgent {
        workspace: "w", profile: ProfilePin { id: "a", revision: 2 },
        admission: ProfileAdmission::Position { index: 0, key: "k" }, creation_key: "k",
    };
    let manual_row = ProfileAgent {
        workspace: "w", profile: ProfilePin { id: "a", revision: 1 },
        admission: ProfileAdmission::Other, creation_key: "k",
    };
    let filled = profile_pin_filled("w", &pins, 0, &exact_row);
    let moved = profile_pin_filled("w", &pins, 0, &moved_row);
    let revised = profile_pin_filled("w", &pins, 0, &revised_row);
    let manual = profile_pin_filled("w", &pins, 0, &manual_row);
    assert(filled && !moved && !revised && !manual); // checks filled_pin_rule with profile_roster_client::check_filled_pin in profile_roster_cases::an_agent_fills_the_position_it_was_admitted_for
}

pub fn check_pending_pins(status: WorkspaceStatus) {
    let pins = [ProfilePin { id: "a", revision: 1 }];
    let none: [ProfileAgent<'static>; 0] = [];
    let rows = [ProfileAgent {
        workspace: "w", profile: ProfilePin { id: "a", revision: 1 },
        admission: ProfileAdmission::Position { index: 0, key: "k" }, creation_key: "k",
    }];
    let waiting = profile_pins_pending(status, "w", &pins, &none);
    let filled = profile_pins_pending(WorkspaceStatus::Ready, "w", &pins, &rows);
    proof {
        assert(empty_pin("w", pins@, 0, none@));
        assert(pin_filled("w", pins@, 0, rows@[0]));
        assert(!empty_pin("w", pins@, 0, rows@));
    }
    assert((waiting <==> status is Ready) && !filled); // checks pending_pins_rule with profile_roster_client::check_pending_pins in profile_roster_cases::a_ready_workspace_waits_for_every_pin
}

} // verus!
