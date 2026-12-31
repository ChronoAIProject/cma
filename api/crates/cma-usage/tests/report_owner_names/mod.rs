#![cfg(feature = "reporting")]

use cma_usage::{
    hydrate_report_owner_names,
    sandbox_metrics::{public_option_name, MetricsError, Owner},
};
use std::{cell::RefCell, collections::BTreeMap, future};

#[test]
fn public_names_trim_exact_utf8_and_redact_identifiers() {
    const CASES: &[(&str, Option<&str>, Option<&str>)] = &[
        ("subject", None, None),
        ("subject", Some("\u{2003}\u{00a0}"), None),
        ("subject", Some(" \u{2003}李・明\u{00a0}"), Some("李・明")),
        ("subject", Some("subject (Display)"), None),
        (
            "subject",
            Some("Subject (Display)"),
            Some("Subject (Display)"),
        ),
        ("", Some("Ada Lovelace"), None),
        ("subject", Some("Ada sbx_"), None),
        ("subject", Some("Ada SBX_"), Some("Ada SBX_")),
        (
            "subject",
            Some("Xabcdef01-0123-ADEF-4567-abcdef012345Y"),
            None,
        ),
        (
            "subject",
            Some("X ----00112233445566778899aabbccddeeff Y"),
            None,
        ),
        ("subject", Some("李00112233445566778899aabbccddeeff"), None),
        (
            "subject",
            Some("李00112233445566778899aabbccddeef"),
            Some("李00112233445566778899aabbccddeef"),
        ),
        ("subject", Some("Ada\u{001f}Lovelace"), None),
        ("subject", Some("Ada\u{0085}Lovelace"), None),
    ];
    for &(subject, candidate, expected) in CASES {
        assert_eq!(
            public_option_name(subject, candidate),
            expected,
            "{candidate:?}"
        );
    }
}

#[tokio::test]
async fn owner_name_hydration_replaces_or_clears_in_the_original_page_order() {
    let mut second = Owner {
        subject: "z-owner".into(),
        display_name: Some("Old label".into()),
    };
    let mut first = Owner {
        subject: "a-owner".into(),
        display_name: Some("Deleted label".into()),
    };
    let read = RefCell::new(Vec::new());
    hydrate_report_owner_names(
        vec![&mut second, &mut first],
        || {
            read.borrow_mut().push("timer");
            Ok(())
        },
        |subjects| {
            read.borrow_mut().push("lookup");
            assert_eq!(subjects, ["z-owner", "a-owner"]);
            future::ready(Ok::<_, ()>(BTreeMap::from([
                ("z-owner".into(), "  Ada Lovelace  ".into()),
                ("not-on-page".into(), "Outside the page".into()),
            ])))
        },
    )
    .await
    .unwrap();
    assert_eq!(*read.borrow(), ["timer", "lookup"]);
    assert_eq!(second.display_name.as_deref(), Some("Ada Lovelace"));
    assert_eq!(first.display_name, None);
    assert_eq!(second.subject, "z-owner");
    assert_eq!(first.subject, "a-owner");
}

#[tokio::test(start_paused = true)]
async fn owner_name_lookup_keeps_the_original_deadline_and_failure_order() {
    hydrate_report_owner_names(
        vec![],
        || -> Result<(), MetricsError> { panic!("empty page opened a timer") },
        |_| -> future::Ready<Result<BTreeMap<String, String>, ()>> {
            panic!("empty page queried the directory")
        },
    )
    .await
    .unwrap();

    let mut owner = Owner {
        subject: "owner".into(),
        display_name: Some("Prior label".into()),
    };
    let result = hydrate_report_owner_names(
        vec![&mut owner],
        || -> Result<(), MetricsError> { Err(MetricsError::Busy) },
        |_| -> future::Ready<Result<BTreeMap<String, String>, ()>> {
            panic!("the directory ran before timer admission")
        },
    )
    .await;
    assert!(matches!(result, Err(MetricsError::Busy)));
    let started = tokio::time::Instant::now();
    let result = hydrate_report_owner_names(
        vec![&mut owner],
        || Ok(()),
        |_| future::pending::<Result<BTreeMap<String, String>, ()>>(),
    )
    .await;
    assert!(matches!(result, Err(MetricsError::Unavailable)));
    assert_eq!(started.elapsed(), std::time::Duration::from_secs(2));
    assert_eq!(owner.display_name.as_deref(), Some("Prior label"));
}
