use super::*;

#[test]
fn all_operator_modes_accept_optional_target_without_changing_command_body() {
    for args in [
        vec!["--replica-list-unresolved"],
        vec!["--replica-drain"],
        vec!["--replica-abandonment-audit", "--request-id", "synthetic"],
        vec![
            "--replica-abandon-unknown",
            "--dry-run",
            "--partition",
            "p",
            "--head-work",
            "w",
            "--head-version",
            "1",
            "--request-id",
            "synthetic",
            "--reason",
            "fixture",
        ],
        vec![
            "--replica-abandon-unknown",
            "--apply",
            "--partition",
            "p",
            "--head-work",
            "w",
            "--head-version",
            "1",
            "--request-id",
            "synthetic",
            "--reason",
            "fixture",
            "--plan-digest",
            "digest",
        ],
    ] {
        let (original, target) = parse(&args).unwrap();
        assert!(target.is_none());
        let mut remote = args.clone();
        remote.extend(["--target-url", "https://operator.invalid:8090"]);
        let (command, target) = parse(&remote).unwrap();
        assert!(target.is_some());
        assert_eq!(
            serde_json::to_value(command).unwrap(),
            serde_json::to_value(original).unwrap()
        );
        remote.extend(["--target-url", "https://other.invalid"]);
        assert!(!valid_args(&remote));
        let mut missing = args;
        missing.push("--target-url");
        assert!(!valid_args(&missing));
    }
}

#[test]
fn invalid_targets_and_modes_are_usage_errors() {
    for args in [
        vec![
            "--replica-list-unresolved",
            "--target-url",
            "ftp://operator.invalid",
        ],
        vec!["--replica-drain", "--apply"],
        vec!["--replica-list-unresolved", "--dry-run"],
        vec!["--replica-drain", "--request-id", "synthetic"],
        vec![
            "--replica-abandon-unknown",
            "--target-url",
            "https://operator.invalid",
        ],
        vec![
            "--replica-abandonment-audit",
            "--target-url",
            "https://operator.invalid",
        ],
    ] {
        assert!(!valid_args(&args));
    }
}
