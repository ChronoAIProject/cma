use cma_core_store::sandbox_storage::sandbox_records::rules::{
    new_row, nullable_text_matches, origin_key_admitted, replacement_row_allowed, row_route,
    sandbox_identity_matches, sandbox_progress_matches, work_hint_matches, NewRow, NewRowRefusal,
    RowRoute, SandboxIdentity, SandboxProgress, TextColumn,
};

const WRONG: [TextColumn<'static>; 3] = [
    TextColumn::Missing,
    TextColumn::Other,
    TextColumn::Text("other"),
];

#[test]
fn an_optional_column_is_text_or_a_stored_null() {
    assert!(nullable_text_matches(TextColumn::Text("at"), Some("at")));
    assert!(nullable_text_matches(TextColumn::Null, None));
    assert!(!nullable_text_matches(TextColumn::Null, Some("at")));
    assert!(!nullable_text_matches(TextColumn::Text(""), None));
    for wrong in WRONG {
        assert!(!nullable_text_matches(wrong, Some("at")));
        assert!(!nullable_text_matches(wrong, None));
    }
}

#[test]
fn only_a_missing_origin_operation_counts_as_null() {
    let value = SandboxIdentity {
        id: "sbx_1",
        owner: "usr_1",
        name: "research",
        status: "active",
        origin_type: "manual",
        origin_launch: None,
        origin_operation: None,
        runtime_version: None,
    };
    let row = SandboxIdentity {
        id: Some("sbx_1"),
        owner: Some("usr_1"),
        name: Some("research"),
        status: Some("active"),
        origin_type: Some("manual"),
        origin_launch: TextColumn::Null,
        origin_operation: TextColumn::Null,
        runtime_version: TextColumn::Null,
    };
    assert!(sandbox_identity_matches(row, value));
    let older = SandboxIdentity {
        origin_operation: TextColumn::Missing,
        ..row
    };
    assert!(sandbox_identity_matches(older, value));
    let owned = SandboxIdentity {
        origin_operation: Some("op_1"),
        ..value
    };
    assert!(!sandbox_identity_matches(older, owned));
    for text in [None, Some("other")] {
        for changed in [
            SandboxIdentity { id: text, ..row },
            SandboxIdentity { owner: text, ..row },
            SandboxIdentity { name: text, ..row },
            SandboxIdentity {
                status: text,
                ..row
            },
            SandboxIdentity {
                origin_type: text,
                ..row
            },
        ] {
            assert!(!sandbox_identity_matches(changed, value));
        }
    }
    for wrong in WRONG {
        for changed in [
            SandboxIdentity {
                origin_launch: wrong,
                ..row
            },
            SandboxIdentity {
                runtime_version: wrong,
                ..row
            },
        ] {
            assert!(!sandbox_identity_matches(changed, value));
        }
    }
    for wrong in [TextColumn::Other, TextColumn::Text("other")] {
        let changed = SandboxIdentity {
            origin_operation: wrong,
            ..row
        };
        assert!(!sandbox_identity_matches(changed, value));
    }
}

#[test]
fn every_progress_column_must_equal_the_sandbox() {
    let value = SandboxProgress {
        updated_at: "10:00",
        work_ready_at: "10:01",
        revision: 7,
        retired_at: Some("11:00"),
        purge_after: Some("12:00"),
        lease_expires_at: None,
    };
    let row = SandboxProgress {
        updated_at: Some("10:00"),
        work_ready_at: Some("10:01"),
        revision: Some(7),
        retired_at: TextColumn::Text("11:00"),
        purge_after: TextColumn::Text("12:00"),
        lease_expires_at: TextColumn::Null,
    };
    assert!(sandbox_progress_matches(row, value));
    for text in [None, Some("other")] {
        for changed in [
            SandboxProgress {
                updated_at: text,
                ..row
            },
            SandboxProgress {
                work_ready_at: text,
                ..row
            },
        ] {
            assert!(!sandbox_progress_matches(changed, value));
        }
    }
    for revision in [None, Some(6), Some(8)] {
        assert!(!sandbox_progress_matches(
            SandboxProgress { revision, ..row },
            value
        ));
    }
    for wrong in WRONG {
        for changed in [
            SandboxProgress {
                retired_at: wrong,
                ..row
            },
            SandboxProgress {
                purge_after: wrong,
                ..row
            },
            SandboxProgress {
                lease_expires_at: wrong,
                ..row
            },
        ] {
            assert!(!sandbox_progress_matches(changed, value));
        }
    }
}

#[test]
fn a_claimed_sandbox_needs_its_work_hint() {
    assert!(work_hint_matches(Some(true), true));
    assert!(work_hint_matches(Some(true), false));
    assert!(work_hint_matches(Some(false), false));
    assert!(!work_hint_matches(Some(false), true));
    assert!(!work_hint_matches(None, true));
    assert!(!work_hint_matches(None, false));
}

#[test]
fn an_origin_key_is_visible_and_bounded() {
    for admitted in [
        "lch_1",
        " lch 1 ",
        "\u{a0}x",
        &"k".repeat(128),
        &"é".repeat(64),
    ] {
        assert!(origin_key_admitted(admitted), "{admitted:?}");
    }
    for refused in [
        "",
        "  ",
        "\u{3000}",
        "lch\n1",
        "a\u{1f}",
        "a\u{7f}",
        "a\u{85}",
        "a\u{9f}",
        &"k".repeat(129),
        &"é".repeat(65),
    ] {
        assert!(!origin_key_admitted(refused), "{refused:?}");
    }
    // The rule names the control characters itself, so it must agree with the standard library.
    for scalar in '\0'..='\u{2fff}' {
        assert_eq!(
            origin_key_admitted(&format!("a{scalar}")),
            !scalar.is_control(),
            "{scalar:?}"
        );
    }
}

#[test]
fn a_quarantined_or_sealed_row_is_never_consumed() {
    assert_eq!(row_route(false, false), RowRoute::Consume);
    assert_eq!(row_route(false, true), RowRoute::Original);
    assert_eq!(row_route(true, false), RowRoute::Refuse);
    assert_eq!(row_route(true, true), RowRoute::Refuse);
}

#[test]
fn an_origin_needs_a_valid_admission() {
    let digest = [b'a'; 64];
    let key = Some("lch_1");
    assert_eq!(new_row(None, None), Ok(NewRow::Plain));
    assert_eq!(new_row(None, Some(&digest)), Ok(NewRow::Plain));
    assert_eq!(new_row(key, Some(&digest)), Ok(NewRow::Admitted));
    assert_eq!(new_row(key, None), Err(NewRowRefusal::NeedsAdmission));
    for origin in [None, key] {
        for forged in [&digest[1..], &[b'A'; 64], &[b'g'; 64], &[b'a'; 65], &[]] {
            assert_eq!(
                new_row(origin, Some(forged)),
                Err(NewRowRefusal::Fingerprint)
            );
        }
    }
}

#[test]
fn a_pending_retirement_archive_blocks_replacement() {
    assert!(replacement_row_allowed::<&str>(None));
    assert!(!replacement_row_allowed::<&str>(Some(None)));
    assert!(replacement_row_allowed(Some(Some(&"evidence"))));
}
