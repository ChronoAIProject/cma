use cma_sandbox_domain::sandbox::service_admission::{
    allocated_sandbox_name, append_allocation_decimal, derived_name, exact_name, requested_name,
    sandbox_name_prefix, trim_profile_name, valid_explicit_name, SandboxAdmissionName,
};

#[test]
fn explicit_names_count_utf8_bytes_and_keep_existing_refusals() {
    assert!(valid_explicit_name("  retained  "));
    assert!(valid_explicit_name("a\tb"));
    assert!(valid_explicit_name(&"é".repeat(32)));
    assert!(!valid_explicit_name(&"é".repeat(33)));
    assert!(!valid_explicit_name(""));
    assert!(!valid_explicit_name(" \u{2003}\t"));
    assert!(!valid_explicit_name("a\0b"));
}

#[test]
fn profile_prefix_preserves_the_longest_utf8_boundary() {
    assert_eq!(sandbox_name_prefix("", 64), "");
    assert_eq!(sandbox_name_prefix("éx", 64), "éx");
    assert_eq!(sandbox_name_prefix(&"é".repeat(33), 64), "é".repeat(32));
    let exact = format!("{}x", "a".repeat(63));
    assert_eq!(sandbox_name_prefix(&exact, 64), exact);
    let truncated = format!("{}éx", "a".repeat(63));
    assert_eq!(sandbox_name_prefix(&truncated, 64), "a".repeat(63));
}

#[test]
fn profile_trim_precedes_the_utf8_prefix() {
    assert_eq!(trim_profile_name(""), "");
    assert_eq!(trim_profile_name("  \u{2003}\t"), "");
    assert_eq!(trim_profile_name("  \u{2003}雪  x\t "), "雪  x");
    let profile = format!("  {} 雪 ", "x".repeat(63));
    assert_eq!(
        sandbox_name_prefix(trim_profile_name(&profile), 64),
        format!("{} ", "x".repeat(63))
    );
}

#[test]
fn requested_name_keeps_original_explicit_text() {
    assert_eq!(exact_name("  explicit ".into()).unwrap(), "  explicit ");
    assert_eq!(
        requested_name(Some("  explicit ".into()), "profile").unwrap(),
        SandboxAdmissionName::Exact("  explicit ".into())
    );
    assert!(requested_name(Some("  ".into()), "profile").is_err());
    assert_eq!(
        requested_name(None, "  profile  ").unwrap(),
        SandboxAdmissionName::Allocate("profile".into())
    );
    assert_eq!(derived_name("  \u{2003} "), "");
}

#[test]
fn allocation_number_formats_canonically() {
    for number in [0, 1, 9, 10, 11, 99, 100, 1_000_000, u64::MAX] {
        assert_eq!(
            append_allocation_decimal("-".into(), number),
            format!("-{number}")
        );
    }
}

#[test]
fn allocated_names_validate_and_leave_room_for_the_suffix() {
    assert_eq!(allocated_sandbox_name("base", 0), None);
    assert_eq!(
        allocated_sandbox_name("  base  ", 1).as_deref(),
        Some("  base  ")
    );
    assert_eq!(allocated_sandbox_name("x", 2).as_deref(), Some("x-2"));
    assert_eq!(allocated_sandbox_name("  \u{2003}", 2), None);
    assert_eq!(allocated_sandbox_name("base\0", 2), None);
    assert_eq!(allocated_sandbox_name(&"é".repeat(33), 2), None);

    let base = format!("{}é", "a".repeat(61));
    assert_eq!(
        allocated_sandbox_name(&base, 2).unwrap(),
        format!("{}-2", "a".repeat(61))
    );
    let base = "é".repeat(32);
    let largest = allocated_sandbox_name(&base, u64::MAX).unwrap();
    assert_eq!(largest, format!("{}-18446744073709551615", "é".repeat(21)));
    assert_eq!(largest.len(), 63);
}
