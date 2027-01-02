use cma_usage::measured_repair_cli_rules::{
    measured_repair_command, measured_repair_database_name, measured_repair_minute_argument,
    measured_repair_producer, measured_repair_report, MeasuredRepairCommand, MeasuredRepairReport,
};

#[test]
fn explicit_repair_mode_precedes_minute_parsing() {
    assert!(matches!(
        measured_repair_command(&["--check"]),
        MeasuredRepairCommand::Ignore
    ));
    assert!(matches!(
        measured_repair_command(&["--repair-measured-usage"]),
        MeasuredRepairCommand::Refused(
            "usage: --repair-measured-usage SOURCE_STREAM MINUTE_SECONDS EVIDENCE_DIGEST PREDECESSOR_EVENT --dry-run|--apply"
        )
    ));
    let command = [
        "--repair-measured-usage",
        "source",
        "bad",
        "evidence",
        "predecessor",
        "--typo",
    ];
    assert!(matches!(
        measured_repair_command(&command),
        MeasuredRepairCommand::Refused("explicit repair mode required")
    ));
    let mut command = command;
    for (mode, apply) in [("--dry-run", false), ("--apply", true)] {
        command[5] = mode;
        let MeasuredRepairCommand::Repair(parsed) = measured_repair_command(&command) else {
            panic!("expected an explicitly selected repair");
        };
        assert_eq!(
            (
                parsed.source,
                parsed.minute,
                parsed.evidence,
                parsed.predecessor,
                parsed.apply
            ),
            ("source", "bad", "evidence", "predecessor", apply)
        );
    }
}

#[test]
fn minute_parser_matches_rust_unsigned_decimal() {
    for input in [
        "+007",
        "+",
        "-7",
        "",
        "7 ",
        " 7",
        "０",
        "18446744073709551615",
        "18446744073709551616",
        "+0000000000000000000000000000000000000000007",
        "340282366920938463463374607431768211456",
    ] {
        assert_eq!(
            measured_repair_minute_argument(input.as_bytes()),
            input.parse::<u64>().ok(),
            "{input:?}"
        );
    }
}

#[test]
fn database_name_keeps_legacy_byte_and_character_limits() {
    for input in [
        "",
        "db/a",
        "db\\a",
        "db.a",
        "db\"a",
        "db$a",
        "db\0a",
        "db\u{2003}a",
        "db\ta",
    ] {
        assert!(!measured_repair_database_name(input), "{input:?}");
    }
    let name = format!("{}n", "é".repeat(31));
    assert!(measured_repair_database_name(&name));
    assert!(!measured_repair_database_name(&format!("{name}n")));
    assert!(measured_repair_database_name("db_測定"));
}

#[test]
fn producer_names_keep_their_original_text_contract() {
    assert!(measured_repair_producer("names with space", "issuer"));
    assert!(measured_repair_producer(&"é".repeat(128), "issuer"));
    for refused in [
        "",
        " issuer",
        "issuer\u{2003}",
        "is\u{0080}suer",
        "issu\0er",
        &"é".repeat(129),
    ] {
        assert!(!measured_repair_producer("scope", refused), "{refused:?}");
        assert!(!measured_repair_producer(refused, "issuer"), "{refused:?}");
    }
}

#[test]
fn command_preserves_repair_timeout_refusal_and_dry_run_output() {
    assert_eq!(
        measured_repair_report::<u8>(None, false),
        Err("repair outcome uncertain; retry the same request")
    );
    assert_eq!(
        measured_repair_report(Some(Err(7u8)), true),
        Err("repair refused or incomplete; retain the exact request and inspect evidence")
    );
    assert_eq!(
        measured_repair_report::<u8>(Some(Ok(false)), false),
        Ok(MeasuredRepairReport {
            complete: false,
            dry_run: true
        })
    );
    assert_eq!(
        measured_repair_report::<u8>(Some(Ok(true)), true),
        Ok(MeasuredRepairReport {
            complete: true,
            dry_run: false
        })
    );
}

#[cfg(feature = "reporting")]
mod runner {
    use std::time::Duration;

    use cma_usage::measured_repair::MeasuredRepair;
    use cma_usage::measured_repair_cli::run_measured_repair_command;
    use cma_usage::measured_repair_cli_rules::MeasuredRepairReport;

    fn arguments(minute: &str, mode: &str) -> Vec<String> {
        [
            "--repair-measured-usage",
            "source",
            minute,
            "evidence",
            "predecessor",
            mode,
        ]
        .into_iter()
        .map(str::to_owned)
        .collect()
    }

    #[tokio::test]
    async fn configuration_reads_follow_the_original_refusal_order() {
        let no_lookup =
            |_| -> Result<String, &'static str> { panic!("unexpected configuration read") };
        let no_open =
            async |_, _, _| -> Result<(), &'static str> { panic!("unexpected store open") };
        let no_repair = async |_, _, _| -> Result<bool, ()> { panic!("unexpected repair") };

        let unrelated = vec!["--check".to_owned()];
        assert_eq!(
            run_measured_repair_command(&unrelated, no_lookup, no_open, no_repair).await,
            None
        );
        assert_eq!(
            run_measured_repair_command(
                &arguments("invalid", "--apply"),
                no_lookup,
                no_open,
                no_repair
            )
            .await,
            Some(Err("invalid minute"))
        );

        let invalid_database = |key| {
            assert_eq!(key, "CHRONO_MONGODB_DATABASE");
            Ok("invalid.database".to_owned())
        };
        assert_eq!(
            run_measured_repair_command(
                &arguments("120", "--apply"),
                invalid_database,
                no_open,
                no_repair
            )
            .await,
            Some(Err("invalid database name"))
        );

        let mut reads = Vec::new();
        assert_eq!(
            run_measured_repair_command(
                &arguments("120", "--dry-run"),
                |key| {
                    reads.push(key);
                    match key {
                        "CHRONO_MONGODB_DATABASE" => Ok("valid_database".to_owned()),
                        "CHRONO_SANDBOX_USAGE_PRODUCER_NAMESPACE" => {
                            Ok(" invalid namespace".to_owned())
                        }
                        "CHRONO_SANDBOX_USAGE_OWNER_ISSUER" => {
                            Err("explicit repair configuration required")
                        }
                        _ => panic!("unexpected key"),
                    }
                },
                no_open,
                no_repair,
            )
            .await,
            Some(Err("explicit repair configuration required"))
        );
        assert_eq!(
            reads,
            [
                "CHRONO_MONGODB_DATABASE",
                "CHRONO_SANDBOX_USAGE_PRODUCER_NAMESPACE",
                "CHRONO_SANDBOX_USAGE_OWNER_ISSUER",
            ]
        );
    }

    #[tokio::test(start_paused = true)]
    async fn the_repair_deadline_starts_after_opening_the_store() {
        let lookup = |key| {
            let value = match key {
                "CHRONO_MONGODB_DATABASE" => "measured",
                "CHRONO_SANDBOX_USAGE_PRODUCER_NAMESPACE" => "source namespace",
                "CHRONO_SANDBOX_USAGE_OWNER_ISSUER" => "issuer",
                _ => panic!("unexpected key"),
            };
            Ok(value.to_owned())
        };
        let open = async |name, namespace, issuer| {
            assert_eq!(
                (name, namespace, issuer),
                (
                    "measured".to_owned(),
                    "source namespace".to_owned(),
                    "issuer".to_owned()
                )
            );
            tokio::time::sleep(Duration::from_secs(61)).await;
            Ok(7)
        };
        let preview = async |store, request: MeasuredRepair, apply: bool| {
            assert_eq!(store, 7);
            assert_eq!(request.minute, 120);
            assert_eq!(
                (
                    request.source_stream.as_str(),
                    request.evidence_digest.as_str(),
                    request.predecessor_event.as_str()
                ),
                ("source", "evidence", "predecessor")
            );
            assert!(!apply);
            tokio::time::sleep(Duration::from_secs(59)).await;
            Ok::<_, ()>(false)
        };
        assert_eq!(
            run_measured_repair_command(&arguments("+00120", "--dry-run"), lookup, open, preview)
                .await,
            Some(Ok(MeasuredRepairReport {
                complete: false,
                dry_run: true
            }))
        );

        let slow_apply = async |_, _, apply: bool| {
            assert!(apply);
            tokio::time::sleep(Duration::from_secs(61)).await;
            Ok::<_, ()>(true)
        };
        let start = tokio::time::Instant::now();
        assert_eq!(
            run_measured_repair_command(&arguments("120", "--apply"), lookup, open, slow_apply)
                .await,
            Some(Err("repair outcome uncertain; retry the same request"))
        );
        assert_eq!(start.elapsed(), Duration::from_secs(121));
    }
}
