use crate::enforcement::{fence_value, same_bytes};
use crate::filesystem_rules::{path_window, PathPart};
use cma_runtime_wire::runtime_ledger_maintenance::ledger_hex_sha256_rule;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn sealed_fresh_intent_rule(
    envelope: u8, target: u8, predecessor: Option<u64>, digest: &str,
) -> bool {
    &&& (envelope, target) == (1u8, 4u8)
    &&& predecessor.is_none()
    &&& ledger_hex_sha256_rule(digest.spec_bytes())
}

pub open spec fn historical_fresh_intent_rule(target: u8) -> bool {
    target == 2
}

pub open spec fn conversion_intent_rule(envelope: u8, predecessor: Option<u64>, digest: &str) -> bool {
    &&& envelope == 1
    &&& predecessor.is_some()
    &&& ledger_hex_sha256_rule(digest.spec_bytes())
}

pub open spec fn descriptor_version_rule(version: u8) -> bool {
    set![2u8, 4u8].contains(version)
}

pub open spec fn descriptor_predecessor_rule(
    version: u8, born: u64, current: u64, generation: u64, digest: &str,
) -> bool {
    &&& version == 4
    &&& born <= generation <= current
    &&& ledger_hex_sha256_rule(digest.spec_bytes())
}

pub open spec fn exact_intent_encoding_rule(observed: Seq<u8>, encoded: Seq<u8>) -> bool {
    same_bytes(observed, encoded)
}


pub open spec fn historical_generation_rule(observed: u64, born: u64) -> bool {
    observed == born
}

pub open spec fn descriptor_application_rule(observed: i64) -> bool {
    observed == 1_129_136_434
}

pub open spec fn descriptor_database_version_rule(observed: i64, version: u8) -> bool {
    0 <= observed <= u8::MAX && observed as u8 == version
}

pub open spec fn descriptor_generation_floor_rule(observed: u64, born: u64) -> bool {
    born <= observed
}


pub open spec fn descriptor_generation_bytes_rule(bytes: Seq<u8>, born: u64, result: Option<u64>) -> bool {
    &&& result.is_some() == (bytes.len() == 8 && fence_value(bytes) >= born)
    &&& result.is_some() ==> result.unwrap() == fence_value(bytes)
}

pub open spec fn descriptor_identity_rule(
    observed: DescriptorIdentity<'_>, expected: DescriptorIdentity<'_>, born: u64, current: u64,
) -> bool {
    &&& (observed.sandbox@, observed.home@, observed.admission@, observed.pages)
        == (expected.sandbox@, expected.home@, expected.admission@, expected.pages)
    &&& 1 <= born <= current
}

pub open spec fn descriptor_store_spelling_rule(original: &str, rendered: Option<&str>) -> bool {
    match rendered {
        Some(rendered) => original@ == rendered@,
        None => false,
    }
}

pub open spec fn descriptor_path_rule(
    observed: Seq<PathPart<'_>>, expected: Seq<PathPart<'_>>,
) -> bool {
    &&& observed.len() == expected.len()
    &&& path_window(observed, 0, expected, 0, observed.len() as int)
}


pub open spec fn historical_schema_field_rule(field: &str) -> bool {
    field.spec_bytes().len() <= 65_536
}

pub open spec fn unused_historical_ledger_rule(
    accounting: &HistoricalAccounting, effect_tables: Seq<bool>,
) -> bool {
    &&& (accounting.rows, accounting.singleton) == (1i64, 1i64)
    &&& (accounting.revision, accounting.reserved, accounting.operations, accounting.authority, accounting.terminal)
        == (0i64, 0i64, 0i64, 0i64, 0i64)
    &&& forall |i: int| 0 <= i < 5 ==> !#[trigger] effect_tables[i]
}

pub open spec fn historical_schema_digest_rule(observed: Seq<u8>) -> bool {
    same_bytes(observed, b"891380e99f4c693476399b7b12b753c66ecd78a536208b5850a1df9e8fa873da"@)
}

pub open spec fn barrier_entry_rule(name: Seq<u8>) -> bool {
    same_bytes(name, b"mutation-ledger-v2.required.json"@)
}

pub open spec fn barrier_inventory_rule(extra: bool) -> bool {
    extra == false
}

pub open spec fn barrier_contents_rule<'a>(
    path: Seq<PathPart<'_>>, paths: Seq<&[PathPart<'_>]>, historical: &'a [u8], current: &'a [u8],
) -> &'a [u8] {
    if exists |j: int| 0 <= j < paths.len() && descriptor_path_rule(path, #[trigger] paths[j]@) {
        historical
    } else {
        current
    }
}

pub open spec fn fresh_encoding_rule(
    digest: Option<&str>, result: Option<SealedFreshEncoding<'_>>,
) -> bool {
    match result {
        Some(encoding) => encoding.version == 1 && digest == Some(encoding.digest),
        None => digest.is_none(),
    }
}

pub open spec fn fresh_descriptor_rule<Path, Predecessor>(
    store: String, sandbox: &str, home: Option<&str>, roots: (Path, Path, Path), generation: u64,
    result: Option<FreshDescriptor<'_, Path, Predecessor>>,
) -> bool {
    match result {
        Some(descriptor) => {
            &&& (descriptor.store, descriptor.sandbox, Some(descriptor.home)) == (store, sandbox, home)
            &&& (descriptor.state_root, descriptor.home_root, descriptor.transfer_root) == roots
            &&& (descriptor.version, descriptor.born, descriptor.admission@, descriptor.pages)
                == (4u8, generation, "fresh"@, 262_144u32)
            &&& descriptor.predecessor.is_none()
        },
        None => home.is_none(),
    }
}

pub open spec fn barrier_publication_rule<T>(
    parent: T, destination: T, empty: bool, result: Option<(T, T)>,
) -> bool {
    &&& result.is_some() == empty
    &&& result.is_some() ==> result == Some((parent, destination))
}

pub open spec fn historical_descriptor_header_rule<Predecessor>(result: (u8, Option<Predecessor>)) -> bool {
    result == (2u8, None)
}

pub open spec fn descriptor_install_parts_rule(result: (&str, &str)) -> bool {
    result.0@ == "runtime-state"@ && result.1@ == "mutation-ledger-v2.required.json"@
}

pub open spec fn descriptor_marker_parts_rule(generation: u64, result: (u64, [&str; 2], &str)) -> bool {
    &&& result.0 == generation
    &&& result.1@[0]@ == "mutation-authority"@
    &&& result.1@[1]@ == "runtime-mutations"@
    &&& result.2@ == "mutation-ledger-v2.required.json"@
}

}
