use cma_runtime::writer_map_inventory::*;
use cma_runtime::writer_map_rules::TranslatorMode;
use cma_runtime::writer_map_selection::WriterMapRow;

use cma_runtime::writer_map_rules::MapIdentity;
use cma_runtime::writer_map_selection::{writer_first_exec_rule, writer_prefixed_eligible_at, writer_prefixed_eligible_image, writer_prefixed_image_rule};
use cma_runtime::enforcement::same_bytes;
use vstd::prelude::*;

verus! {

pub fn check_loader() {
    proof {
        reveal_byteslit(b"/a"); reveal_byteslit(b"/b"); reveal_byteslit(b"r-xp");
    }
    let first = WriterMapRow { path: b"/a", identity: (1, 2, 3), perms: *b"r-xp", start: 10, end: 11 };
    let target = WriterMapRow { path: b"/b", identity: (1, 2, 4), perms: *b"r-xp", start: 20, end: 21 };
    let rows = [first, target];
    let exact = writer_loader_identity(&rows, Some(20));
    let missing = writer_loader_identity(&rows, Some(19));
    let absent = writer_loader_identity(&rows, None);
    assert(exact == Some((1u64, 2u64, 4u64)) && missing.is_none() && absent.is_none()); // checks writer_loader_identity_rule as inventory-loader with writer_map_inventory_client::check_loader in writer_map_inventory::writer_loader_identity_contract
}

pub fn check_candidate() {
    proof {
        reveal_byteslit(b"/a"); reveal_byteslit(b"/b"); reveal_byteslit(b"r-xp");
    }
    let first = WriterMapRow { path: b"/a", identity: (1, 2, 3), perms: *b"r-xp", start: 10, end: 11 };
    let target = WriterMapRow { path: b"/b", identity: (1, 2, 4), perms: *b"r-xp", start: 20, end: 21 };
    let rows = [first, target];
    let orig = (first.path, first.identity);
    let chosen = (target.path, target.identity);
    proof { assert(same_bytes(target.path@, target.path@)); }
    let prefixed = writer_candidate_mode(&rows, first, orig, chosen, None, Some(b"/b"));
    let omitted = writer_candidate_mode(&rows, first, orig, chosen, None, None);
    assert(prefixed == Some(TranslatorMode::Prefixed) && omitted.is_none()); // checks writer_candidate_mode_rule as inventory-candidate with writer_map_inventory_client::check_candidate in writer_map_inventory::writer_candidate_mode_contract
}

pub fn check_original() {
    proof {
        reveal_byteslit(b"/a"); reveal_byteslit(b"/b"); reveal_byteslit(b"r-xp");
    }
    let first = WriterMapRow { path: b"/a", identity: (1, 2, 3), perms: *b"r-xp", start: 10, end: 11 };
    let target = WriterMapRow { path: b"/b", identity: (1, 2, 4), perms: *b"r-xp", start: 20, end: 21 };
    let rows = [first, target];
    let orig = (first.path, first.identity);
    proof { assert(same_bytes(target.path@, target.path@)); }
    let slice = rows.as_slice();
    proof {
        assert(writer_prefixed_eligible_at(rows@, first.identity, None, 1));
        assert(writer_prefixed_eligible_image(rows@, first.identity, None, 1));
        assert forall|s: Option<usize>| #[trigger] writer_prefixed_image_rule(slice, first.identity, None, s) implies s == Some(1usize) by {
            assert(writer_prefixed_eligible_image(rows@, first.identity, None, 1));
        }
        assert forall|s: Option<usize>| #[trigger] writer_first_exec_rule(slice, s) implies s == Some(0usize) by {}
        assert forall|loader: Option<MapIdentity>| #[trigger] writer_loader_identity_rule(slice, None, loader) implies loader is None by {}
        assert forall|at: int| #[trigger] writer_prefixed_eligible_image(rows@, first.identity, None, at) implies at == 1 by {
            assert(writer_prefixed_eligible_at(rows@, first.identity, None, at));
            assert(at != 0);
        }
    }
    let selected = writer_original_first(slice, first, orig, None, Some(target.path));
    let no_argv = writer_original_first(slice, first, orig, None, None);
    assert((selected matches Some(image) && image.0 @ == target.path @ && image.1 == (1u64, 2u64, 4u64) && image.2 == TranslatorMode::Prefixed) && no_argv.is_none()); // checks writer_original_first_rule as inventory-original with writer_map_inventory_client::check_original in writer_map_inventory::writer_original_first_contract
}

pub fn check_interpreter() {
    proof {
        reveal_byteslit(b"/a"); reveal_byteslit(b"/b"); reveal_byteslit(b"r-xp");
    }
    let first = WriterMapRow { path: b"/a", identity: (1, 2, 3), perms: *b"r-xp", start: 10, end: 11 };
    let target = WriterMapRow { path: b"/b", identity: (1, 2, 4), perms: *b"r-xp", start: 20, end: 21 };
    let rows = [first, target];
    let chosen = (target.path, target.identity);
    let selected = writer_interpreter_first(&rows, first, chosen, None, None);
    let absent = writer_interpreter_first(&[first], first, chosen, None, None);
    assert((selected matches Some(image) && image.0 @ == target.path @ && image.1 == (1u64, 2u64, 4u64) && image.2 == TranslatorMode::PreservesArgv0) && absent.is_none()); // checks writer_interpreter_first_rule as inventory-interpreter with writer_map_inventory_client::check_interpreter in writer_map_inventory::writer_interpreter_first_contract
}

pub fn check_program() {
    proof {
        reveal_byteslit(b"/a"); reveal_byteslit(b"/b"); reveal_byteslit(b"r-xp");
    }
    let first = WriterMapRow { path: b"/a", identity: (1, 2, 3), perms: *b"r-xp", start: 10, end: 11 };
    let target = WriterMapRow { path: b"/b", identity: (1, 2, 4), perms: *b"r-xp", start: 20, end: 21 };
    let rows = [first, target];
    let orig = (first.path, first.identity);
    proof { assert(same_bytes(target.path@, target.path@)); }
    let slice = rows.as_slice();
    proof {
        assert(writer_prefixed_eligible_at(rows@, first.identity, None, 1));
        assert(writer_prefixed_eligible_image(rows@, first.identity, None, 1));
        assert forall|s: Option<usize>| #[trigger] writer_prefixed_image_rule(slice, first.identity, None, s) implies s == Some(1usize) by {
            assert(writer_prefixed_eligible_image(rows@, first.identity, None, 1));
        }
        assert forall|s: Option<usize>| #[trigger] writer_first_exec_rule(slice, s) implies s == Some(0usize) by {}
        assert forall|loader: Option<MapIdentity>| #[trigger] writer_loader_identity_rule(slice, None, loader) implies loader is None by {}
        assert forall|at: int| #[trigger] writer_prefixed_eligible_image(rows@, first.identity, None, at) implies at == 1 by {
            assert(writer_prefixed_eligible_at(rows@, first.identity, None, at));
            assert(at != 0);
        }
    }
    let program = writer_program(slice, orig, None, Some(target.path));
    let empty = writer_program(&[], orig, None, None);
    assert((program matches Some((first_row, image)) && first_row.start == 10 && image.0 @ == target.path @ && image.1 == (1u64, 2u64, 4u64) && image.2 == TranslatorMode::Prefixed) && empty.is_none()); // checks writer_program_rule as inventory-program with writer_map_inventory_client::check_program in writer_map_inventory::writer_program_contract
}

pub fn check_base() {
    proof {
        reveal_byteslit(b"/a"); reveal_byteslit(b"/b"); reveal_byteslit(b"r-xp");
    }
    let target = WriterMapRow { path: b"/b", identity: (1, 2, 4), perms: *b"r-xp", start: 20, end: 21 };
    let kept = writer_program_base(&[target], 20, (target.path, target.identity, TranslatorMode::Prefixed));
    let refused = writer_program_base(&[target], 20, (target.path, target.identity, TranslatorMode::PreservesArgv0));
    assert(kept == Some(20u64) && refused.is_none()); // checks writer_program_base_rule as inventory-base with writer_map_inventory_client::check_base in writer_map_inventory::writer_program_base_contract
}

pub fn check_caches() {
    proof {
        reveal_byteslit(b"/a"); reveal_byteslit(b"/b"); reveal_byteslit(b"r-xp");
    }
    proof { reveal_byteslit(b""); }
    proof { reveal_with_fuel(writer_retained_cache_prefix, 5); }
    let reserved = WriterMapRow { path: b"", identity: (0, 0, 0), perms: *b"r-xp", start: 20, end: 21 };
    let later = WriterMapRow { start: 30, end: 31, ..reserved };
    let below = WriterMapRow { start: 10, end: 11, ..reserved };
    let rows = [later, below, reserved];
    let caches = writer_cache_ranges(&rows, 20);
    assert(caches@ =~= seq![(30u64, 31u64), (20u64, 21u64)]); // checks writer_cache_ranges_rule as inventory-caches with writer_map_inventory_client::check_caches in writer_map_inventory::writer_cache_ranges_contract
}

pub fn check_inventory() {
    proof {
        reveal_byteslit(b"/a"); reveal_byteslit(b"/b"); reveal_byteslit(b"r-xp");
    }
    let first = WriterMapRow { path: b"/a", identity: (1, 2, 3), perms: *b"r-xp", start: 10, end: 11 };
    let target = WriterMapRow { path: b"/b", identity: (1, 2, 4), perms: *b"r-xp", start: 20, end: 21 };
    let rows = [first, target];
    let orig = (first.path, first.identity);
    proof { assert(same_bytes(target.path@, target.path@)); }
    let slice = rows.as_slice();
    proof {
        assert(writer_prefixed_eligible_at(rows@, first.identity, None, 1));
        assert(writer_prefixed_eligible_image(rows@, first.identity, None, 1));
        assert forall|s: Option<usize>| #[trigger] writer_prefixed_image_rule(slice, first.identity, None, s) implies s == Some(1usize) by {
            assert(writer_prefixed_eligible_image(rows@, first.identity, None, 1));
        }
        assert forall|s: Option<usize>| #[trigger] writer_first_exec_rule(slice, s) implies s == Some(0usize) by {}
        assert forall|loader: Option<MapIdentity>| #[trigger] writer_loader_identity_rule(slice, None, loader) implies loader is None by {}
        assert forall|at: int| #[trigger] writer_prefixed_eligible_image(rows@, first.identity, None, at) implies at == 1 by {
            assert(writer_prefixed_eligible_at(rows@, first.identity, None, at));
            assert(at != 0);
        }
    }
    let selected = writer_translator_inventory(slice, orig, None, Some(target.path));
    let absent = writer_translator_inventory(&[], orig, None, None);
    assert((selected matches Some(inventory) && inventory.path @ == target.path @ && inventory.identity == (1u64, 2u64, 4u64) && inventory.base == 20 && inventory.mode == TranslatorMode::Prefixed) && absent.is_none()); // checks writer_translator_inventory_rule as inventory-inventory with writer_map_inventory_client::check_inventory in writer_map_inventory::writer_translator_inventory_contract
}

pub fn check_pinned() {
    proof {
        reveal_byteslit(b"/a"); reveal_byteslit(b"/b"); reveal_byteslit(b"r-xp");
    }
    let first = WriterMapRow { path: b"/a", identity: (1, 2, 3), perms: *b"r-xp", start: 10, end: 11 };
    let valid = writer_inventory_first(Some(first), (first.path, first.identity));
    let wrong = writer_inventory_first(Some(first), (first.path, (0, 0, 99)));
    let absent = writer_inventory_first(None, (first.path, first.identity));
    assert(valid && !wrong && !absent); // checks writer_inventory_first_rule as inventory-pinned with writer_map_inventory_client::check_pinned in writer_map_inventory::writer_inventory_first_contract
}

pub fn check_malformed() {
    proof {
        reveal_byteslit(b"/a"); reveal_byteslit(b"/b"); reveal_byteslit(b"r-xp");
    }
    let valid = writer_supervisor_maps(Some(7u64));
    let invalid = writer_supervisor_maps(None::<u64>);
    assert((invalid matches Err(reason) && reason @ == "malformed supervisor mappings" @  ) && valid == Ok(7u64)); // checks writer_supervisor_maps_rule as inventory-malformed with writer_map_inventory_client::check_malformed in writer_map_inventory::writer_supervisor_maps_contract
}

pub fn check_library() {
    proof {
        reveal_byteslit(b"/a"); reveal_byteslit(b"/b"); reveal_byteslit(b"r-xp");
    }
    let allowed = writer_library_outcome::<u64>(Ok(true));
    let denied = writer_library_outcome::<u64>(Ok(false));
    let error = writer_library_outcome(Err(7u64));
    assert(allowed == WriterLibraryOutcome::Retain && denied == WriterLibraryOutcome::Refuse && error == WriterLibraryOutcome::Error(7u64)); // checks writer_library_outcome_rule as inventory-library with writer_map_inventory_client::check_library in writer_map_inventory::writer_library_outcome_contract
}

pub fn check_translator() {
    proof {
        reveal_byteslit(b"/a"); reveal_byteslit(b"/b"); reveal_byteslit(b"r-xp");
    }
    let first = WriterMapRow { path: b"/a", identity: (1, 2, 3), perms: *b"r-xp", start: 10, end: 11 };
    let target = WriterMapRow { path: b"/b", identity: (1, 2, 4), perms: *b"r-xp", start: 20, end: 21 };
    let rows = [first, target];
    let chosen = (target.path, target.identity);
    let found = writer_contains_translator(&rows, chosen);
    let wrong = writer_contains_translator(&rows, (target.path, (7, 7, 7)));
    assert(found && !wrong); // checks writer_contains_translator_rule as inventory-translator with writer_map_inventory_client::check_translator in writer_map_inventory::writer_contains_translator_contract
}

pub fn check_separator() {
    proof {
        reveal_byteslit(b"/a"); reveal_byteslit(b"/b"); reveal_byteslit(b"r-xp");
    }
    proof { reveal_byteslit(b"a:b:c"); }
    proof { reveal_byteslit(b"abc"); }
    let found = writer_first_separator(b"a:b:c", b':');
    let missing = writer_first_separator(b"abc", b':');
    assert(found == Some(1usize) && missing.is_none()); // checks writer_first_separator_rule as inventory-separator with writer_map_inventory_client::check_separator in writer_map_inventory::writer_first_separator_contract
}

pub fn check_perms() {
    proof {
        reveal_byteslit(b"/a"); reveal_byteslit(b"/b"); reveal_byteslit(b"r-xp");
    }
    proof { reveal_byteslit(b"rwxa"); }
    proof { reveal_byteslit(b"r-x"); }
    let valid = writer_perms_field(b"r-xp");
    let invalid = writer_perms_field(b"rwxa");
    let short = writer_perms_field(b"r-x");
    assert(valid == Some(*b"r-xp") && invalid.is_none() && short.is_none()); // checks writer_perms_field_rule as inventory-perms with writer_map_inventory_client::check_perms in writer_map_inventory::writer_perms_field_contract
}

pub fn check_records() {
    proof {
        reveal_byteslit(b"/a"); reveal_byteslit(b"/b"); reveal_byteslit(b"r-xp");
    }
    proof { reveal_byteslit(b"x\n"); }
    proof { reveal_byteslit(b"\n"); }
    proof { reveal_byteslit(b"x\n\n"); }
    let body = writer_records_boundary(b"x\n");
    let empty = writer_records_boundary(b"\n");
    let double_ending = writer_records_boundary(b"x\n\n");
    assert(body == Some(1usize) && empty.is_none() && double_ending == Some(2usize)); // checks writer_records_boundary_rule as inventory-records with writer_map_inventory_client::check_records in writer_map_inventory::writer_records_boundary_contract
}

}
