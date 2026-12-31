use cma_sandbox_domain::profile_roster::*;
use cma_sandbox_domain::status::WorkspaceStatus;

fn pin(id: &str, revision: u32) -> ProfilePin<'_> {
    ProfilePin { id, revision }
}

fn agent<'a>(
    workspace: &'a str,
    profile: ProfilePin<'a>,
    admission: ProfileAdmission<'a>,
    creation_key: &'a str,
) -> ProfileAgent<'a> {
    ProfileAgent {
        workspace,
        profile,
        admission,
        creation_key,
    }
}

#[test]
fn a_trigger_fills_only_the_first_equal_pin() {
    let pins = [pin("a", 1), pin("a", 2), pin("a", 1)];
    assert!(first_profile_pin(&pins, 0));
    assert!(first_profile_pin(&pins, 1));
    assert!(!first_profile_pin(&pins, 2));
    assert!(!first_profile_pin(&pins, 3));

    let trigger = agent(
        "w",
        pin("a", 1),
        ProfileAdmission::Trigger,
        "trigger-profile:1",
    );
    assert!(profile_pin_filled("w", &pins, 0, &trigger));
    assert!(!profile_pin_filled("w", &pins, 1, &trigger));
    assert!(!profile_pin_filled("w", &pins, 2, &trigger));
    let other = agent("w", pin("a", 1), ProfileAdmission::Trigger, "trigger:1");
    assert!(!profile_pin_filled("w", &pins, 0, &other));
}

#[test]
fn an_agent_fills_the_position_it_was_admitted_for() {
    let pins = [pin("a", 1), pin("a", 1)];
    let at = |index| ProfileAdmission::Position { index, key: "key" };
    assert!(profile_pin_filled(
        "w",
        &pins,
        0,
        &agent("w", pin("a", 1), at(0), "key")
    ));
    assert!(profile_pin_filled(
        "w",
        &pins,
        1,
        &agent("w", pin("a", 1), at(1), "key")
    ));
    for wrong in [
        agent("other", pin("a", 1), at(0), "key"),
        agent("w", pin("b", 1), at(0), "key"),
        agent("w", pin("a", 2), at(0), "key"),
        agent("w", pin("a", 1), at(1), "key"),
        agent("w", pin("a", 1), at(0), "other"),
        agent("w", pin("a", 1), ProfileAdmission::Other, "key"),
    ] {
        assert!(!profile_pin_filled("w", &pins, 0, &wrong));
    }
    assert!(!profile_pin_filled(
        "w",
        &pins,
        2,
        &agent("w", pin("a", 1), at(2), "key")
    ));
}

#[test]
fn a_ready_workspace_waits_for_every_pin() {
    let pins = [pin("a", 1), pin("b", 1)];
    let at = |index| ProfileAdmission::Position { index, key: "key" };
    let first = agent("w", pin("a", 1), at(0), "key");
    let second = agent("w", pin("b", 1), at(1), "key");
    assert!(profile_pins_pending(
        WorkspaceStatus::Ready,
        "w",
        &pins,
        &[]
    ));
    assert!(profile_pins_pending(
        WorkspaceStatus::Ready,
        "w",
        &pins,
        std::slice::from_ref(&first)
    ));
    assert!(profile_pins_pending(
        WorkspaceStatus::Ready,
        "w",
        &pins,
        std::slice::from_ref(&second)
    ));
    for status in [
        WorkspaceStatus::Preparing,
        WorkspaceStatus::Removing,
        WorkspaceStatus::Failed,
        WorkspaceStatus::Removed,
    ] {
        assert!(!profile_pins_pending(status, "w", &pins, &[]));
    }
    assert!(!profile_pins_pending(WorkspaceStatus::Ready, "w", &[], &[]));
    assert!(!profile_pins_pending(
        WorkspaceStatus::Ready,
        "w",
        &pins,
        &[second, first]
    ));
}
