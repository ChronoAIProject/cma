use crate::enforcement::same_bytes;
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

}
