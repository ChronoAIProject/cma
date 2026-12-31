use cma_runtime::writer_map_inventory::*;
use cma_runtime::writer_map_rules::TranslatorMode;
use cma_runtime::writer_map_selection::WriterMapRow;

#[test]
fn writer_loader_identity_contract() {
    let first = WriterMapRow {
        path: b"/a",
        identity: (1, 2, 3),
        perms: *b"r-xp",
        start: 10,
        end: 11,
    };
    let target = WriterMapRow {
        path: b"/b",
        identity: (1, 2, 4),
        perms: *b"r-xp",
        start: 20,
        end: 21,
    };
    let rows = [first, target];
    let exact = writer_loader_identity(&rows, Some(20));
    let missing = writer_loader_identity(&rows, Some(19));
    let absent = writer_loader_identity(&rows, None);
    assert!(exact == Some((1u64, 2u64, 4u64)) && missing.is_none() && absent.is_none());
}

#[test]
fn writer_candidate_mode_contract() {
    let first = WriterMapRow {
        path: b"/a",
        identity: (1, 2, 3),
        perms: *b"r-xp",
        start: 10,
        end: 11,
    };
    let target = WriterMapRow {
        path: b"/b",
        identity: (1, 2, 4),
        perms: *b"r-xp",
        start: 20,
        end: 21,
    };
    let rows = [first, target];
    let orig = (first.path, first.identity);
    let chosen = (target.path, target.identity);
    let prefixed = writer_candidate_mode(&rows, first, orig, chosen, None, Some(b"/b"));
    let omitted = writer_candidate_mode(&rows, first, orig, chosen, None, None);
    assert!(prefixed == Some(TranslatorMode::Prefixed) && omitted.is_none());
}

#[test]
fn writer_original_first_contract() {
    let first = WriterMapRow {
        path: b"/a",
        identity: (1, 2, 3),
        perms: *b"r-xp",
        start: 10,
        end: 11,
    };
    let target = WriterMapRow {
        path: b"/b",
        identity: (1, 2, 4),
        perms: *b"r-xp",
        start: 20,
        end: 21,
    };
    let rows = [first, target];
    let orig = (first.path, first.identity);
    let selected = writer_original_first(&rows, first, orig, None, Some(target.path));
    let no_argv = writer_original_first(&rows, first, orig, None, None);
    assert!(
        matches!(selected , Some(image) if image.0 == target.path && image.1 == (1u64, 2u64, 4u64) && image.2 == TranslatorMode::Prefixed)
            && no_argv.is_none()
    );
}

#[test]
fn writer_interpreter_first_contract() {
    let first = WriterMapRow {
        path: b"/a",
        identity: (1, 2, 3),
        perms: *b"r-xp",
        start: 10,
        end: 11,
    };
    let target = WriterMapRow {
        path: b"/b",
        identity: (1, 2, 4),
        perms: *b"r-xp",
        start: 20,
        end: 21,
    };
    let rows = [first, target];
    let chosen = (target.path, target.identity);
    let selected = writer_interpreter_first(&rows, first, chosen, None, None);
    let absent = writer_interpreter_first(&[first], first, chosen, None, None);
    assert!(
        matches!(selected , Some(image) if image.0 == target.path && image.1 == (1u64, 2u64, 4u64) && image.2 == TranslatorMode::PreservesArgv0)
            && absent.is_none()
    );
}

#[test]
fn writer_program_contract() {
    let first = WriterMapRow {
        path: b"/a",
        identity: (1, 2, 3),
        perms: *b"r-xp",
        start: 10,
        end: 11,
    };
    let target = WriterMapRow {
        path: b"/b",
        identity: (1, 2, 4),
        perms: *b"r-xp",
        start: 20,
        end: 21,
    };
    let rows = [first, target];
    let orig = (first.path, first.identity);
    let program = writer_program(&rows, orig, None, Some(target.path));
    let empty = writer_program(&[], orig, None, None);
    assert!(
        matches!(program , Some((first_row, image)) if first_row.start == 10 && image.0 == target.path && image.1 == (1u64, 2u64, 4u64) && image.2 == TranslatorMode::Prefixed)
            && empty.is_none()
    );
}

#[test]
fn writer_program_base_contract() {
    let target = WriterMapRow {
        path: b"/b",
        identity: (1, 2, 4),
        perms: *b"r-xp",
        start: 20,
        end: 21,
    };
    let kept = writer_program_base(
        &[target],
        20,
        (target.path, target.identity, TranslatorMode::Prefixed),
    );
    let refused = writer_program_base(
        &[target],
        20,
        (target.path, target.identity, TranslatorMode::PreservesArgv0),
    );
    assert!(kept == Some(20u64) && refused.is_none());
}

#[test]
fn writer_cache_ranges_contract() {
    let reserved = WriterMapRow {
        path: b"",
        identity: (0, 0, 0),
        perms: *b"r-xp",
        start: 20,
        end: 21,
    };
    let later = WriterMapRow {
        start: 30,
        end: 31,
        ..reserved
    };
    let below = WriterMapRow {
        start: 10,
        end: 11,
        ..reserved
    };
    let rows = [later, below, reserved];
    let caches = writer_cache_ranges(&rows, 20);
    assert!(caches == vec![(30, 31), (20, 21)]);
}

#[test]
fn writer_translator_inventory_contract() {
    let first = WriterMapRow {
        path: b"/a",
        identity: (1, 2, 3),
        perms: *b"r-xp",
        start: 10,
        end: 11,
    };
    let target = WriterMapRow {
        path: b"/b",
        identity: (1, 2, 4),
        perms: *b"r-xp",
        start: 20,
        end: 21,
    };
    let rows = [first, target];
    let orig = (first.path, first.identity);
    let selected = writer_translator_inventory(&rows, orig, None, Some(target.path));
    let absent = writer_translator_inventory(&[], orig, None, None);
    assert!(
        matches!(selected , Some(inventory) if inventory.path == target.path && inventory.identity == (1u64, 2u64, 4u64) && inventory.base == 20 && inventory.mode == TranslatorMode::Prefixed)
            && absent.is_none()
    );
}

#[test]
fn writer_inventory_first_contract() {
    let first = WriterMapRow {
        path: b"/a",
        identity: (1, 2, 3),
        perms: *b"r-xp",
        start: 10,
        end: 11,
    };
    let valid = writer_inventory_first(Some(first), (first.path, first.identity));
    let wrong = writer_inventory_first(Some(first), (first.path, (0, 0, 99)));
    let absent = writer_inventory_first(None, (first.path, first.identity));
    assert!(valid && !wrong && !absent);
}

#[test]
fn writer_supervisor_maps_contract() {
    let valid = writer_supervisor_maps(Some(7u64));
    let invalid = writer_supervisor_maps(None::<u64>);
    assert!(
        matches!(invalid , Err(reason) if reason == "malformed supervisor mappings"  )
            && valid == Ok(7u64)
    );
}

#[test]
fn writer_library_outcome_contract() {
    let allowed = writer_library_outcome::<u64>(Ok(true));
    let denied = writer_library_outcome::<u64>(Ok(false));
    let error = writer_library_outcome(Err(7u64));
    assert!(
        allowed == WriterLibraryOutcome::Retain
            && denied == WriterLibraryOutcome::Refuse
            && error == WriterLibraryOutcome::Error(7u64)
    );
}

#[test]
fn writer_contains_translator_contract() {
    let first = WriterMapRow {
        path: b"/a",
        identity: (1, 2, 3),
        perms: *b"r-xp",
        start: 10,
        end: 11,
    };
    let target = WriterMapRow {
        path: b"/b",
        identity: (1, 2, 4),
        perms: *b"r-xp",
        start: 20,
        end: 21,
    };
    let rows = [first, target];
    let chosen = (target.path, target.identity);
    let found = writer_contains_translator(&rows, chosen);
    let wrong = writer_contains_translator(&rows, (target.path, (7, 7, 7)));
    assert!(found && !wrong);
}

#[test]
fn writer_first_separator_contract() {
    let found = writer_first_separator(b"a:b:c", b':');
    let missing = writer_first_separator(b"abc", b':');
    assert!(found == Some(1usize) && missing.is_none());
}

#[test]
fn writer_perms_field_contract() {
    let valid = writer_perms_field(b"r-xp");
    let invalid = writer_perms_field(b"rwxa");
    let short = writer_perms_field(b"r-x");
    assert!(valid == Some(*b"r-xp") && invalid.is_none() && short.is_none());
}

#[test]
fn writer_records_boundary_contract() {
    let body = writer_records_boundary(b"x\n");
    let empty = writer_records_boundary(b"\n");
    let double_ending = writer_records_boundary(b"x\n\n");
    assert!(body == Some(1usize) && empty.is_none() && double_ending == Some(2usize));
}
