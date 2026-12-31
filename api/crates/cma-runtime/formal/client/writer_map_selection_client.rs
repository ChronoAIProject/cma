use cma_runtime::enforcement::same_bytes;
use cma_runtime::writer_map_selection::*;
use cma_runtime::writer_map_rules::writer_read_only_mapping_rule;
use vstd::prelude::*;

verus! {

pub fn check_first_exe() {
    let data = WriterMapRow { path: b"/", identity: (1, 2, 3), perms: [b'r', b'-', b'-', b'p'], start: 10, end: 15 };
    let wanted = WriterMapRow { path: b"/b", identity: (1, 2, 4), perms: [b'r', b'-', b'x', b'p'], start: 20, end: 25 };
    let later = WriterMapRow { start: 30, end: 35, ..wanted };
    proof { reveal_byteslit(b"/"); reveal_byteslit(b"/b"); }
    let first = writer_first_executable(&[data, wanted, later]);
    let empty = writer_first_executable(&[data]);
    assert(first == Some(1usize) && empty is None); // checks writer_first_exec_rule as selection-first-exe with writer_map_selection_client::check_first_exe in writer_map_selection::writer_first_executable_contract
}

pub fn check_first_loader() {
    let data = WriterMapRow { path: b"/", identity: (1, 2, 3), perms: [b'r', b'-', b'-', b'p'], start: 10, end: 15 };
    let wanted = WriterMapRow { path: b"/b", identity: (1, 2, 4), perms: [b'r', b'-', b'x', b'p'], start: 20, end: 25 };
    let later = WriterMapRow { start: 30, end: 35, ..wanted };
    proof { reveal_byteslit(b"/"); reveal_byteslit(b"/b"); }
    let first = writer_first_loader(&[data, wanted, WriterMapRow { start: 20, ..later }], 20);
    let missing = writer_first_loader(&[data], 20);
    assert(first == Some(1usize) && missing is None); // checks writer_first_loader_rule as selection-first-loader with writer_map_selection_client::check_first_loader in writer_map_selection::writer_first_loader_contract
}

pub fn check_least_base() {
    let data = WriterMapRow { path: b"/", identity: (1, 2, 3), perms: [b'r', b'-', b'-', b'p'], start: 10, end: 15 };
    let wanted = WriterMapRow { path: b"/b", identity: (1, 2, 4), perms: [b'r', b'-', b'x', b'p'], start: 20, end: 25 };
    let later = WriterMapRow { start: 30, end: 35, ..wanted };
    proof { reveal_byteslit(b"/"); reveal_byteslit(b"/b"); }
    let base = writer_least_base(&[later, wanted], (wanted.path, wanted.identity));
    let missing = writer_least_base(&[data], (wanted.path, wanted.identity));
    assert(base == Some(20u64) && missing is None); // checks writer_least_base_rule as selection-least-base with writer_map_selection_client::check_least_base in writer_map_selection::writer_least_base_contract
}

pub fn check_prefixed_candidate() {
    let data = WriterMapRow { path: b"/", identity: (1, 2, 3), perms: [b'r', b'-', b'-', b'p'], start: 10, end: 15 };
    let wanted = WriterMapRow { path: b"/b", identity: (1, 2, 4), perms: [b'r', b'-', b'x', b'p'], start: 20, end: 25 };
    let later = WriterMapRow { start: 30, end: 35, ..wanted };
    proof { reveal_byteslit(b"/"); reveal_byteslit(b"/b"); }
    let candidate = writer_prefixed_candidate(wanted, data.identity, None);
    let loader = writer_prefixed_candidate(wanted, data.identity, Some(wanted.identity));
    assert(candidate && !loader); // checks writer_prefixed_candidate_rule as selection-prefixed-candidate with writer_map_selection_client::check_prefixed_candidate in writer_map_selection::writer_prefixed_candidate_contract
}

pub fn check_ocf_header() {
    let data = WriterMapRow { path: b"/", identity: (1, 2, 3), perms: [b'r', b'-', b'-', b'p'], start: 10, end: 15 };
    let wanted = WriterMapRow { path: b"/b", identity: (1, 2, 4), perms: [b'r', b'-', b'x', b'p'], start: 20, end: 25 };
    let later = WriterMapRow { start: 30, end: 35, ..wanted };
    proof { reveal_byteslit(b"/"); reveal_byteslit(b"/b"); }
    let candidate = writer_ocf_header(wanted.path, data, None);
    let loader = writer_ocf_header(wanted.path, data, Some(data.identity));
    assert(candidate && !loader); // checks writer_ocf_header_rule as selection-ocf-header with writer_map_selection_client::check_ocf_header in writer_map_selection::writer_ocf_header_contract
}

pub fn check_ocf_row() {
    let data = WriterMapRow { path: b"/", identity: (1, 2, 3), perms: [b'r', b'-', b'-', b'p'], start: 10, end: 15 };
    let wanted = WriterMapRow { path: b"/b", identity: (1, 2, 4), perms: [b'r', b'-', b'x', b'p'], start: 20, end: 25 };
    let later = WriterMapRow { start: 30, end: 35, ..wanted };
    proof { reveal_byteslit(b"/"); reveal_byteslit(b"/b"); }
    let accepted = writer_ocf_row(wanted, data, (wanted.path, wanted.identity), None);
    let stale = writer_ocf_row(wanted, WriterMapRow { start: 20, ..data }, (wanted.path, wanted.identity), None);
    assert(accepted is Translator && stale is Refuse); // checks writer_ocf_row_rule as selection-ocf-row with writer_map_selection_client::check_ocf_row in writer_map_selection::writer_ocf_row_contract
}

pub fn check_split_mapping() {
    let data = WriterMapRow { path: b"/", identity: (1, 2, 3), perms: [b'r', b'-', b'-', b'p'], start: 10, end: 15 };
    let wanted = WriterMapRow { path: b"/b", identity: (1, 2, 4), perms: [b'r', b'-', b'x', b'p'], start: 20, end: 25 };
    let later = WriterMapRow { start: 30, end: 35, ..wanted };
    proof { reveal_byteslit(b"/"); reveal_byteslit(b"/b"); }
    assert(wanted.path@.len() != data.path@.len());
    let accepted = writer_split_mapping(wanted, data, None);
    let loader = writer_split_mapping(wanted, data, Some(wanted.identity));
    assert(accepted && !loader); // checks writer_split_mapping_rule as selection-split-mapping with writer_map_selection_client::check_split_mapping in writer_map_selection::writer_split_mapping_contract
}

pub fn check_pinned_first() {
    let data = WriterMapRow { path: b"/", identity: (1, 2, 3), perms: [b'r', b'-', b'-', b'p'], start: 10, end: 15 };
    let wanted = WriterMapRow { path: b"/b", identity: (1, 2, 4), perms: [b'r', b'-', b'x', b'p'], start: 20, end: 25 };
    let later = WriterMapRow { start: 30, end: 35, ..wanted };
    proof { reveal_byteslit(b"/"); reveal_byteslit(b"/b"); }
    let pinned = writer_pinned_first(wanted, (wanted.path, wanted.identity));
    let moved = writer_pinned_first(wanted, (wanted.path, data.identity));
    assert(pinned && !moved); // checks writer_pinned_first_rule as selection-pinned-first with writer_map_selection_client::check_pinned_first in writer_map_selection::writer_pinned_first_contract
}

pub fn check_executable_step() {
    let data = WriterMapRow { path: b"/", identity: (1, 2, 3), perms: [b'r', b'-', b'-', b'p'], start: 10, end: 15 };
    let wanted = WriterMapRow { path: b"/b", identity: (1, 2, 4), perms: [b'r', b'-', b'x', b'p'], start: 20, end: 25 };
    let later = WriterMapRow { start: 30, end: 35, ..wanted };
    proof { reveal_byteslit(b"/"); reveal_byteslit(b"/b"); }
    let selected = writer_executable_step(wanted, (data.path, data.identity), (wanted.path, wanted.identity));
    let other = writer_executable_step(wanted, (data.path, data.identity), (data.path, data.identity));
    assert(selected is Translator && other is InspectLibrary); // checks writer_executable_step_rule as selection-executable-step with writer_map_selection_client::check_executable_step in writer_map_selection::writer_executable_step_contract
}

pub fn check_executable_layout() {
    let data = WriterMapRow { path: b"/", identity: (1, 2, 3), perms: [b'r', b'-', b'-', b'p'], start: 10, end: 15 };
    let wanted = WriterMapRow { path: b"/b", identity: (1, 2, 4), perms: [b'r', b'-', b'x', b'p'], start: 20, end: 25 };
    let later = WriterMapRow { start: 30, end: 35, ..wanted };
    proof { reveal_byteslit(b"/"); reveal_byteslit(b"/b"); }
    let own = writer_executable_layout(Some(wanted), wanted.identity);
    let foreign = writer_executable_layout(Some(wanted), data.identity);
    let empty = writer_executable_layout(None, data.identity);
    assert(own is OwnFirst && foreign is InterpreterFirst && empty is Refuse); // checks writer_executable_layout_rule as selection-executable-layout with writer_map_selection_client::check_executable_layout in writer_map_selection::writer_executable_layout_contract
}

pub fn check_prefixed_image() {
    let data = WriterMapRow { path: b"/", identity: (1, 2, 3), perms: [b'r', b'-', b'-', b'p'], start: 10, end: 15 };
    let wanted = WriterMapRow { path: b"/b", identity: (1, 2, 4), perms: [b'r', b'-', b'x', b'p'], start: 20, end: 25 };
    let later = WriterMapRow { start: 30, end: 35, ..wanted };
    proof { reveal_byteslit(b"/"); reveal_byteslit(b"/b"); }
    let rows = [data, wanted, later];
    let rows = rows.as_slice();
    let no_candidate = [data];
    let no_candidate = no_candidate.as_slice();
    proof {
        assert(same_bytes(wanted.path@, wanted.path@));
        assert(writer_read_only_mapping_rule(wanted.identity, wanted.perms, wanted.path, true));
        assert(writer_prefixed_eligible_at(rows@, data.identity, None, 1));
        assert forall|j: int| #[trigger] writer_prefixed_eligible_at(rows@, data.identity, None, j)
            implies 1 <= j && writer_prefixed_compatible(rows@[j], rows@[1]) by {
            assert(j == 0 || j == 1 || j == 2);
            assert(j != 0);
        }
        assert(writer_prefixed_eligible_image(rows@, data.identity, None, 1));
        assert forall|at: int| #[trigger] writer_prefixed_eligible_image(rows@, data.identity, None, at)
            implies at == 1 by {
            assert(writer_prefixed_eligible_at(rows@, data.identity, None, 1));
            assert(writer_prefixed_eligible_at(rows@, data.identity, None, at));
            assert(at <= 1);
        }
        assert(!(exists|j: int| #[trigger] writer_prefixed_eligible_at(no_candidate@, data.identity, None, j)));
    }
    let found = writer_prefixed_image(rows, data.identity, None);
    let absent = writer_prefixed_image(no_candidate, data.identity, None);
    assert(found == Some(1usize) && absent is None); // checks writer_prefixed_image_rule as selection-prefixed-image with writer_map_selection_client::check_prefixed_image in writer_map_selection::writer_prefixed_image_contract
}

pub fn check_ocf_image() {
    let data = WriterMapRow { path: b"/", identity: (1, 2, 3), perms: [b'r', b'-', b'-', b'p'], start: 10, end: 15 };
    let wanted = WriterMapRow { path: b"/b", identity: (1, 2, 4), perms: [b'r', b'-', b'x', b'p'], start: 20, end: 25 };
    let later = WriterMapRow { start: 30, end: 35, ..wanted };
    proof { reveal_byteslit(b"/"); reveal_byteslit(b"/b"); }
    let found = writer_ocf_image(&[data, wanted, later], data, (wanted.path, wanted.identity), None);
    let absent = writer_ocf_image(&[data], data, (wanted.path, wanted.identity), None);
    assert(found && !absent); // checks writer_ocf_image_rule as selection-ocf-image with writer_map_selection_client::check_ocf_image in writer_map_selection::writer_ocf_image_contract
}

pub fn check_unique_executable() {
    let data = WriterMapRow { path: b"/", identity: (1, 2, 3), perms: [b'r', b'-', b'-', b'p'], start: 10, end: 15 };
    let wanted = WriterMapRow { path: b"/b", identity: (1, 2, 4), perms: [b'r', b'-', b'x', b'p'], start: 20, end: 25 };
    let later = WriterMapRow { start: 30, end: 35, ..wanted };
    proof { reveal_byteslit(b"/"); reveal_byteslit(b"/b"); }
    let single = [data, wanted];
    let single = single.as_slice();
    let duplicate = [data, wanted, later];
    let duplicate = duplicate.as_slice();
    proof {
        assert(writer_exact_executable(single@[1], wanted.identity));
        assert(writer_exact_executable(duplicate@[1], wanted.identity));
        assert(writer_exact_executable(duplicate@[2], wanted.identity));
        assert forall|j: int| 0 <= j < single@.len()
            && writer_exact_executable(#[trigger] single@[j], wanted.identity)
            implies j == 1 by {
            assert(j == 0 || j == 1);
        }
        assert(writer_unique_match(single@, wanted.identity, 1));
        assert forall|at: int| #[trigger] writer_unique_match(single@, wanted.identity, at)
            implies at == 1 by {
            assert(at == 0 || at == 1);
        }
        assert forall|at: int| #[trigger] writer_unique_match(duplicate@, wanted.identity, at)
            implies false by {
            assert(duplicate@[1].identity == wanted.identity);
            assert(duplicate@[2].identity == wanted.identity);
            assert(at == 1 && at == 2);
        }
    }
    let unique = writer_unique_executable(single, wanted.identity);
    let multiple = writer_unique_executable(duplicate, wanted.identity);
    assert(unique == Some(1usize) && multiple is None); // checks writer_unique_executable_rule as selection-unique-executable with writer_map_selection_client::check_unique_executable in writer_map_selection::writer_unique_executable_contract
}

pub fn check_known_cache() {
    let cache = writer_known_cache(&[(10, 20), (30, 40)], 10, 20);
    let changed = writer_known_cache(&[(10, 20), (30, 40)], 10, 21);
    assert(cache && !changed); // checks writer_known_cache_rule as selection-known-cache with writer_map_selection_client::check_known_cache in writer_map_selection::writer_known_cache_contract
}

pub fn check_split_choice() {
    let data = WriterMapRow { path: b"/", identity: (1, 2, 3), perms: [b'r', b'-', b'-', b'p'], start: 10, end: 15 };
    let wanted = WriterMapRow { path: b"/b", identity: (1, 2, 4), perms: [b'r', b'-', b'x', b'p'], start: 20, end: 25 };
    let later = WriterMapRow { start: 30, end: 35, ..wanted };
    proof { reveal_byteslit(b"/"); reveal_byteslit(b"/b"); }
    let rows = [data, wanted];
    let rows = rows.as_slice();
    proof {
        assert(same_bytes(data.path@, data.path@));
        assert(wanted.path@.len() != data.path@.len());
        assert(writer_read_only_mapping_rule(wanted.identity, wanted.perms, wanted.path, true));
        assert(writer_exact_executable(rows@[1], wanted.identity));
        assert forall|j: int| 0 <= j < rows@.len() && writer_exact_executable(#[trigger] rows@[j], wanted.identity)
            implies j == 1 by {
            assert(j == 0 || j == 1);
        }
        assert(writer_unique_match(rows@, wanted.identity, 1));
        assert(writer_is_split_choice(rows@, data, (data.path, wanted.identity), None, Some(data.path), 1));
        assert forall|at: int| #[trigger] writer_is_split_choice(rows@, data, (data.path, wanted.identity), None, Some(data.path), at)
            implies at == 1 by {
            assert(at == 0 || at == 1);
        }
    }
    let found = writer_split_choice(rows, data, (data.path, wanted.identity), None, Some(data.path));
    let absent = writer_split_choice(rows, data, (data.path, wanted.identity), None, None);
    assert(found == Some(1usize) && absent is None); // checks writer_split_choice_rule as selection-split-choice with writer_map_selection_client::check_split_choice in writer_map_selection::writer_split_choice_contract
}

}
