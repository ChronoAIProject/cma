use cma_runtime::retirement_intake::*;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn check_active_revision(revision: i64) {
    let result = active_revision(revision);
    let ok = active_revision(1);
    let no = active_revision(0);
    assert(ok && !no && (result <==> (!(revision <= 0)))); // checks active_revision_rule with retirement_intake_client::check_active_revision in retirement_intake::retirement_intake_boundaries
}

pub fn check_inventory_width(bytes: i64) {
    let result = inventory_width(bytes);
    let ok = inventory_width(200000);
    let no = inventory_width(-1);
    assert(ok && !no && (result <==> (0 <= bytes < 200001))); // checks inventory_width_rule with retirement_intake_client::check_inventory_width in retirement_intake::retirement_intake_boundaries
}

pub fn check_inventory_header(store: usize, generation: u64, requested: u64) {
    let result = inventory_header(store, generation, requested);
    let ok = inventory_header(16, 7, 7);
    let no = inventory_header(16, 6, 7);
    assert(ok && !no && (result <==> (15 < store < 17 && generation == requested))); // checks inventory_header_rule with retirement_intake_client::check_inventory_header in retirement_intake::retirement_intake_boundaries
}

pub fn check_inventory_counts(values: [i64; 5]) {
    let result = inventory_counts(values);
    let ok = inventory_counts([0,0,7,2,7]);
    let no = inventory_counts([1,0,4,1,5]);
    assert(ok && !no && (result <==> ((forall|i: int| 0 <= i < 5 ==> #[trigger] values@[i] >= 0) && values@[4] <= values@[2]))); // checks inventory_counts_rule with retirement_intake_client::check_inventory_counts in retirement_intake::retirement_intake_boundaries
}

pub fn check_inventory_geometry(pages: [i64; 4]) {
    let result = inventory_geometry(pages);
    let ok = inventory_geometry([4096,1,1,1]);
    let no = inventory_geometry([4096,3,4,5]);
    assert(ok && !no && (result <==> (pages@[0] == 4096 && 1 <= pages@[1] <= pages@[3] && 0 <= pages@[2] <= pages@[1]))); // checks inventory_geometry_rule with retirement_intake_client::check_inventory_geometry in retirement_intake::retirement_intake_boundaries
}

pub fn check_inventory_key_width(length: usize) {
    let result = inventory_key_width(length);
    let ok = inventory_key_width(65536);
    let no = inventory_key_width(65537);
    assert(ok && !no && (result <==> (length < 65537))); // checks inventory_key_width_rule with retirement_intake_client::check_inventory_key_width in retirement_intake::retirement_intake_boundaries
}

pub fn check_inventory_full(buffered: usize) {
    let result = inventory_full(buffered);
    let ok = inventory_full(64);
    let no = inventory_full(63);
    assert(ok && !no && (result <==> (63 < buffered < 65))); // checks inventory_full_rule with retirement_intake_client::check_inventory_full in retirement_intake::retirement_intake_boundaries
}

pub fn check_inventory_source_bytes(length: i64) {
    let result = inventory_source_bytes(length);
    let ok = inventory_source_bytes(2097152);
    let no = inventory_source_bytes(-1);
    assert(ok && !no && (result <==> (0 <= length <= 2 * 1024 * 1024))); // checks inventory_source_bytes_rule with retirement_intake_client::check_inventory_source_bytes in retirement_intake::retirement_intake_boundaries
}

pub fn check_inventory_flag(value: i64) {
    let result = inventory_flag(value);
    let ok = inventory_flag(1);
    let no = inventory_flag(2);
    assert(ok == Some(true) && no == None && (result is Some ==> result->Some_0 == (value == 1))); // checks inventory_flag_rule with retirement_intake_client::check_inventory_flag in retirement_intake::retirement_intake_boundaries
}

pub fn check_page_charge(used: usize, row: usize, limit: usize) {
    let result = page_charge(used, row, limit);
    let ok = page_charge(6, 4, 10);
    let no = page_charge(6, 5, 10);
    assert(ok == Some(Some(10usize)) && no == Some(None) && (result is Some && result->Some_0 is Some ==> result->Some_0->Some_0 == used as int + row)); // checks page_charge_rule with retirement_intake_client::check_page_charge in retirement_intake::retirement_intake_boundaries
}

pub fn check_inventory_generation(source: u64, current: u64) {
    let result = inventory_generation(source, current);
    let ok = inventory_generation(0, 7);
    let no = inventory_generation(8, 7);
    assert(ok == Some(7u64) && no == None && (source == 0 ==> result == Some(current))); // checks inventory_generation_rule with retirement_intake_client::check_inventory_generation in retirement_intake::retirement_intake_boundaries
}

pub fn check_indexed_source_identity(id: &str, observed: &str, saved: [u8; 8], computed: [u8; 8]) {
    let result = indexed_source_identity(id, observed, saved, computed);
    let ok = indexed_source_identity(id, id, saved, saved);
    proof { reveal_strlit("x"); reveal_strlit("y"); }
    let no = indexed_source_identity("x", "y", saved, saved);
    assert(ok && !no && (result <==> (id@ == observed@ && cma_runtime::enforcement::same_bytes(saved@, computed@)))); // checks indexed_source_identity_rule with retirement_intake_client::check_indexed_source_identity in retirement_intake::retirement_intake_boundaries
}

pub fn check_auxiliary_generation(generation: u64, process: bool, home: Option<&str>) {
    let result = auxiliary_generation(generation, process, home);
    let ok = auxiliary_generation(1, true, Some("h"));
    let no = auxiliary_generation(0, true, Some("h"));
    assert(ok && !no && (result <==> ((generation > 0 <==> process && home is Some)))); // checks auxiliary_generation_rule with retirement_intake_client::check_auxiliary_generation in retirement_intake::retirement_intake_boundaries
}

pub fn check_scope_inventory(pending: i64, processes: i64, generation: u64, home: Option<&str>) {
    let result = scope_inventory(pending, processes, generation, home);
    let ok = scope_inventory(0, 1, 0, None);
    let no = scope_inventory(0, 1, 1, None);
    assert(ok && !no && (result <==> (pending >= 0 && processes >= 0 && (generation > 0 ==> home is Some)))); // checks scope_inventory_rule with retirement_intake_client::check_scope_inventory in retirement_intake::retirement_intake_boundaries
}
}
