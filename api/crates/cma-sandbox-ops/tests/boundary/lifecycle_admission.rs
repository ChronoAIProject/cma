use cma_sandbox_ops::{lifecycle_admission_rules::*, lifecycle_image::valid_immutable_image};

#[test]
fn task_experience_granted_rule() {
    assert!(task_experience_granted(true, false, true, false));
    assert!(task_experience_granted(false, true, false, true));
    assert!(!task_experience_granted(true, true, true, false));
    assert!(!task_experience_granted(true, false, false, true));
}
#[test]
fn lifecycle_task_capacity_rule() {
    assert!(lifecycle_task_capacity(0, 1));
    assert!(!lifecycle_task_capacity(1, 1));
    assert!(!lifecycle_task_capacity(0, 0));
}
#[test]
fn lifecycle_drain_result_rule() {
    assert!(lifecycle_drain_result(Some(true)));
    assert!(!lifecycle_drain_result(Some(false)));
    assert!(!lifecycle_drain_result(None));
}
#[test]
fn image_ascii_alphanumeric_rule() {
    for byte in u8::MIN..=u8::MAX {
        assert_eq!(image_ascii_alphanumeric(byte), byte.is_ascii_alphanumeric());
    }
}
#[test]
fn immutable_image_name_rule() {
    assert!(immutable_image_name(b"a"));
    assert!(immutable_image_name(b"registry:5000/team/image_name-0.1"));
    assert!(!immutable_image_name(b"registry//image"));
    assert!(!immutable_image_name(b"registry/image:"));
    assert!(!immutable_image_name(b"/registry/image"));
    assert!(!immutable_image_name(b""));
    assert!(!immutable_image_name(&vec![b'o'; 2_049]));
}
#[test]
fn immutable_image_reference() {
    let digest = "a".repeat(64);
    assert!(valid_immutable_image(&format!(
        "registry:5000/team/image@sha256:{digest}"
    )));
    for name in [
        "",
        "https://image",
        "registry//image",
        "image@",
        "image:",
        "image/",
    ] {
        assert!(
            !valid_immutable_image(&format!("{name}@sha256:{digest}")),
            "{name}"
        );
    }
    for invalid_digest in ["a".repeat(63), "A".repeat(64), "g".repeat(64)] {
        assert!(!valid_immutable_image(&format!(
            "image@sha256:{invalid_digest}"
        )));
    }
}

#[test]
fn task_policy_checks_only_required_capabilities_in_order() {
    use cma_sandbox_ops::agent_lifecycle_policy::{task_policy_admits, TaskExperienceRequest};
    use layer2_core::sandbox::task_experience::TaskExperienceCapability::{
        DesktopEnable, TaskHomeAdmission,
    };

    for (message, title, desktop, machine, task_grant, desktop_grant, expected, ordered) in [
        (false, false, false, false, false, false, true, vec![]),
        (
            false,
            true,
            false,
            true,
            false,
            true,
            false,
            vec![TaskHomeAdmission],
        ),
        (
            false,
            false,
            false,
            true,
            false,
            true,
            true,
            vec![DesktopEnable],
        ),
        (
            true,
            false,
            true,
            false,
            true,
            false,
            false,
            vec![TaskHomeAdmission, DesktopEnable],
        ),
        (
            false,
            true,
            true,
            false,
            true,
            true,
            true,
            vec![TaskHomeAdmission, DesktopEnable],
        ),
    ] {
        let mut read = Vec::new();
        let admitted = task_policy_admits(
            TaskExperienceRequest {
                initial_message: message,
                title_mode: title,
                desktop,
                machine_included: machine,
            },
            |capability| {
                read.push(capability);
                match capability {
                    TaskHomeAdmission => task_grant,
                    DesktopEnable => desktop_grant,
                    _ => panic!("unexpected capability"),
                }
            },
        );
        assert_eq!(admitted, expected);
        assert_eq!(read, ordered);
    }
}

#[test]
fn account_policy_preserves_each_required_grant() {
    use cma_sandbox_ops::{
        agent_lifecycle_policy::TaskExperienceRequest,
        agent_lifecycle_task_policy::account_task_policy_admits,
    };
    use layer2_core::{sandbox::task_experience::TaskExperiencePolicy, SubjectId};
    use serde_json::json;

    let owner = SubjectId::new("owner");
    let stranger = SubjectId::new("other");
    let request = |initial_message, desktop| TaskExperienceRequest {
        initial_message,
        title_mode: false,
        desktop,
        machine_included: false,
    };
    let parse = |capabilities: &[&str]| -> TaskExperiencePolicy {
        serde_json::from_value(json!({
            "mode": "accounts",
            "accounts": ["owner"],
            "capabilities": capabilities,
        }))
        .unwrap()
    };
    let task_only = parse(&["task_home_admission"]);
    let desktop_only = parse(&["desktop_enable"]);
    let both = parse(&["task_home_admission", "desktop_enable"]);

    assert!(account_task_policy_admits(
        None,
        &owner,
        request(false, false)
    ));
    assert!(!account_task_policy_admits(
        None,
        &owner,
        request(true, false)
    ));
    assert!(!account_task_policy_admits(
        None,
        &owner,
        request(false, true)
    ));
    assert!(!account_task_policy_admits(
        Some(&both),
        &stranger,
        request(true, true)
    ));
    assert!(account_task_policy_admits(
        Some(&both),
        &owner,
        request(true, true)
    ));
    assert!(account_task_policy_admits(
        Some(&task_only),
        &owner,
        request(true, false)
    ));
    assert!(account_task_policy_admits(
        Some(&desktop_only),
        &owner,
        request(false, true)
    ));
    assert!(!account_task_policy_admits(
        Some(&task_only),
        &owner,
        request(true, true)
    ));
    assert!(!account_task_policy_admits(
        Some(&desktop_only),
        &owner,
        request(true, true)
    ));
}
