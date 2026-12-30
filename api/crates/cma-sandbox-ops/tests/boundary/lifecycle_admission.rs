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
