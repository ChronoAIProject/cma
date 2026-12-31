use cma_runtime::writer_map_selection::*;

#[test]
fn writer_first_executable_contract() {
    let data = WriterMapRow { path: b"/", identity: (1, 2, 3), perms: [b'r', b'-', b'-', b'p'], start: 10, end: 15 };
    let wanted = WriterMapRow { path: b"/b", identity: (1, 2, 4), perms: [b'r', b'-', b'x', b'p'], start: 20, end: 25 };
    let later = WriterMapRow { start: 30, end: 35, ..wanted };
    let first = writer_first_executable(&[data, wanted, later]);
    let empty = writer_first_executable(&[data]);
    assert!(first == Some(1usize) && empty.is_none());
}

#[test]
fn writer_first_loader_contract() {
    let data = WriterMapRow { path: b"/", identity: (1, 2, 3), perms: [b'r', b'-', b'-', b'p'], start: 10, end: 15 };
    let wanted = WriterMapRow { path: b"/b", identity: (1, 2, 4), perms: [b'r', b'-', b'x', b'p'], start: 20, end: 25 };
    let later = WriterMapRow { start: 30, end: 35, ..wanted };
    let first = writer_first_loader(&[data, wanted, WriterMapRow { start: 20, ..later }], 20);
    let missing = writer_first_loader(&[data], 20);
    assert!(first == Some(1usize) && missing.is_none());
}

#[test]
fn writer_least_base_contract() {
    let data = WriterMapRow { path: b"/", identity: (1, 2, 3), perms: [b'r', b'-', b'-', b'p'], start: 10, end: 15 };
    let wanted = WriterMapRow { path: b"/b", identity: (1, 2, 4), perms: [b'r', b'-', b'x', b'p'], start: 20, end: 25 };
    let later = WriterMapRow { start: 30, end: 35, ..wanted };
    let base = writer_least_base(&[later, wanted], (wanted.path, wanted.identity));
    let missing = writer_least_base(&[data], (wanted.path, wanted.identity));
    assert!(base == Some(20u64) && missing.is_none());
}

#[test]
fn writer_prefixed_candidate_contract() {
    let data = WriterMapRow { path: b"/", identity: (1, 2, 3), perms: [b'r', b'-', b'-', b'p'], start: 10, end: 15 };
    let wanted = WriterMapRow { path: b"/b", identity: (1, 2, 4), perms: [b'r', b'-', b'x', b'p'], start: 20, end: 25 };
    let candidate = writer_prefixed_candidate(wanted, data.identity, None);
    let loader = writer_prefixed_candidate(wanted, data.identity, Some(wanted.identity));
    assert!(candidate && !loader);
}

#[test]
fn writer_ocf_header_contract() {
    let data = WriterMapRow { path: b"/", identity: (1, 2, 3), perms: [b'r', b'-', b'-', b'p'], start: 10, end: 15 };
    let wanted = WriterMapRow { path: b"/b", identity: (1, 2, 4), perms: [b'r', b'-', b'x', b'p'], start: 20, end: 25 };
    let candidate = writer_ocf_header(wanted.path, data, None);
    let loader = writer_ocf_header(wanted.path, data, Some(data.identity));
    assert!(candidate && !loader);
}

#[test]
fn writer_ocf_row_contract() {
    let data = WriterMapRow { path: b"/", identity: (1, 2, 3), perms: [b'r', b'-', b'-', b'p'], start: 10, end: 15 };
    let wanted = WriterMapRow { path: b"/b", identity: (1, 2, 4), perms: [b'r', b'-', b'x', b'p'], start: 20, end: 25 };
    let accepted = writer_ocf_row(wanted, data, (wanted.path, wanted.identity), None);
    let stale = writer_ocf_row(wanted, WriterMapRow { start: 20, ..data }, (wanted.path, wanted.identity), None);
    assert!(accepted == WriterOcfRow::Translator && stale == WriterOcfRow::Refuse);
}

#[test]
fn writer_split_mapping_contract() {
    let data = WriterMapRow { path: b"/", identity: (1, 2, 3), perms: [b'r', b'-', b'-', b'p'], start: 10, end: 15 };
    let wanted = WriterMapRow { path: b"/b", identity: (1, 2, 4), perms: [b'r', b'-', b'x', b'p'], start: 20, end: 25 };
    let accepted = writer_split_mapping(wanted, data, None);
    let loader = writer_split_mapping(wanted, data, Some(wanted.identity));
    assert!(accepted && !loader);
}

#[test]
fn writer_pinned_first_contract() {
    let data = WriterMapRow { path: b"/", identity: (1, 2, 3), perms: [b'r', b'-', b'-', b'p'], start: 10, end: 15 };
    let wanted = WriterMapRow { path: b"/b", identity: (1, 2, 4), perms: [b'r', b'-', b'x', b'p'], start: 20, end: 25 };
    let pinned = writer_pinned_first(wanted, (wanted.path, wanted.identity));
    let moved = writer_pinned_first(wanted, (wanted.path, data.identity));
    assert!(pinned && !moved);
}

#[test]
fn writer_executable_step_contract() {
    let data = WriterMapRow { path: b"/", identity: (1, 2, 3), perms: [b'r', b'-', b'-', b'p'], start: 10, end: 15 };
    let wanted = WriterMapRow { path: b"/b", identity: (1, 2, 4), perms: [b'r', b'-', b'x', b'p'], start: 20, end: 25 };
    let selected = writer_executable_step(wanted, (data.path, data.identity), (wanted.path, wanted.identity));
    let other = writer_executable_step(wanted, (data.path, data.identity), (data.path, data.identity));
    assert!(selected == WriterMapStep::Translator && other == WriterMapStep::InspectLibrary);
}

#[test]
fn writer_executable_layout_contract() {
    let data = WriterMapRow { path: b"/", identity: (1, 2, 3), perms: [b'r', b'-', b'-', b'p'], start: 10, end: 15 };
    let wanted = WriterMapRow { path: b"/b", identity: (1, 2, 4), perms: [b'r', b'-', b'x', b'p'], start: 20, end: 25 };
    let own = writer_executable_layout(Some(wanted), wanted.identity);
    let foreign = writer_executable_layout(Some(wanted), data.identity);
    let empty = writer_executable_layout(None, data.identity);
    assert!(own == WriterExecutableLayout::OwnFirst && foreign == WriterExecutableLayout::InterpreterFirst && empty == WriterExecutableLayout::Refuse);
}

#[test]
fn writer_prefixed_image_contract() {
    let data = WriterMapRow { path: b"/", identity: (1, 2, 3), perms: [b'r', b'-', b'-', b'p'], start: 10, end: 15 };
    let wanted = WriterMapRow { path: b"/b", identity: (1, 2, 4), perms: [b'r', b'-', b'x', b'p'], start: 20, end: 25 };
    let later = WriterMapRow { start: 30, end: 35, ..wanted };
    let found = writer_prefixed_image(&[data, wanted, later], data.identity, None);
    let absent = writer_prefixed_image(&[data], data.identity, None);
    assert!(found == Some(1usize) && absent.is_none());
}

#[test]
fn writer_ocf_image_contract() {
    let data = WriterMapRow { path: b"/", identity: (1, 2, 3), perms: [b'r', b'-', b'-', b'p'], start: 10, end: 15 };
    let wanted = WriterMapRow { path: b"/b", identity: (1, 2, 4), perms: [b'r', b'-', b'x', b'p'], start: 20, end: 25 };
    let later = WriterMapRow { start: 30, end: 35, ..wanted };
    let found = writer_ocf_image(&[data, wanted, later], data, (wanted.path, wanted.identity), None);
    let absent = writer_ocf_image(&[data], data, (wanted.path, wanted.identity), None);
    assert!(found && !absent);
}

#[test]
fn writer_unique_executable_contract() {
    let data = WriterMapRow { path: b"/", identity: (1, 2, 3), perms: [b'r', b'-', b'-', b'p'], start: 10, end: 15 };
    let wanted = WriterMapRow { path: b"/b", identity: (1, 2, 4), perms: [b'r', b'-', b'x', b'p'], start: 20, end: 25 };
    let later = WriterMapRow { start: 30, end: 35, ..wanted };
    let unique = writer_unique_executable(&[data, wanted], wanted.identity);
    let multiple = writer_unique_executable(&[data, wanted, later], wanted.identity);
    assert!(unique == Some(1usize) && multiple.is_none());
}

#[test]
fn writer_known_cache_contract() {
    let cache = writer_known_cache(&[(10, 20), (30, 40)], 10, 20);
    let changed = writer_known_cache(&[(10, 20), (30, 40)], 10, 21);
    assert!(cache && !changed);
}

#[test]
fn writer_split_choice_contract() {
    let data = WriterMapRow { path: b"/", identity: (1, 2, 3), perms: [b'r', b'-', b'-', b'p'], start: 10, end: 15 };
    let wanted = WriterMapRow { path: b"/b", identity: (1, 2, 4), perms: [b'r', b'-', b'x', b'p'], start: 20, end: 25 };
    let found = writer_split_choice(&[data, wanted], data, (data.path, wanted.identity), None, Some(data.path));
    let absent = writer_split_choice(&[data, wanted], data, (data.path, wanted.identity), None, None);
    assert!(found == Some(1usize) && absent.is_none());
}
