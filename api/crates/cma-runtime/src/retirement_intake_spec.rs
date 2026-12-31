use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn active_revision_rule(revision: i64, result: bool) -> bool {
    result <==> (!(revision <= 0))
}

pub open spec fn inventory_width_rule(bytes: i64, result: bool) -> bool {
    result <==> (0 <= bytes < 200001)
}

pub open spec fn inventory_header_rule(store: usize, generation: u64, requested: u64, result: bool) -> bool {
    result <==> (15 < store < 17 && generation == requested)
}

pub open spec fn inventory_counts_rule(values: [i64; 5], result: bool) -> bool {
    result <==> ((forall|i: int| 0 <= i < 5 ==> #[trigger] values@[i] >= 0) && values@[4] <= values@[2])
}

pub open spec fn inventory_geometry_rule(pages: [i64; 4], result: bool) -> bool {
    result <==> (pages@[0] == 4096 && 1 <= pages@[1] <= pages@[3] && 0 <= pages@[2] <= pages@[1])
}

pub open spec fn inventory_key_width_rule(length: usize, result: bool) -> bool {
    result <==> (length < 65537)
}

pub open spec fn inventory_full_rule(buffered: usize, result: bool) -> bool {
    result <==> (63 < buffered < 65)
}

pub open spec fn inventory_source_bytes_rule(length: i64, result: bool) -> bool {
    result <==> (0 <= length <= 2 * 1024 * 1024)
}

pub open spec fn inventory_flag_rule(value: i64, result: Option<bool>) -> bool {
    (result is Some <==> 0 <= value <= 1) && (result is Some ==> result->Some_0 == (value == 1))
}

pub open spec fn page_charge_rule(used: usize, row: usize, limit: usize, result: Option<Option<usize>>) -> bool {
    (result is None <==> row > limit) && (result is Some ==> (result->Some_0 is Some <==> used as int + row <= limit)) && (result is Some && result->Some_0 is Some ==> result->Some_0->Some_0 == used as int + row)
}

pub open spec fn inventory_generation_rule(source: u64, current: u64, result: Option<u64>) -> bool {
    (result is Some <==> source <= current) && (result is Some ==> result->Some_0 == if source == 0 { current } else { source })
}

pub open spec fn indexed_source_identity_rule(id: &str, observed: &str, saved: [u8; 8], computed: [u8; 8], result: bool) -> bool {
    result <==> (id@ == observed@ && crate::enforcement::same_bytes(saved@, computed@))
}

pub open spec fn auxiliary_generation_rule(generation: u64, process: bool, home: Option<&str>, result: bool) -> bool {
    result <==> ((generation > 0 <==> process && home is Some))
}

pub open spec fn scope_inventory_rule(pending: i64, processes: i64, generation: u64, home: Option<&str>, result: bool) -> bool {
    result <==> (pending >= 0 && processes >= 0 && (generation > 0 ==> home is Some))
}
}
