use std::process::Command;

#[test]
fn ledger_discovery_checks_private_paths_before_connecting() {
    let output = Command::new(env!("CARGO_BIN_EXE_cma"))
        .args(["--ledger-failed-page", "relative-input", "relative-output"])
        .env_clear()
        .output()
        .expect("run the compiled API executable");
    assert_eq!(output.status.code(), Some(2));
    assert!(output.stdout.is_empty());
    assert_eq!(
        String::from_utf8(output.stderr).unwrap(),
        "ledger census requires private create-only artifact paths\n"
    );
}
