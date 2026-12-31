//! Admission of retained generation descriptors and publication intent records.

use crate::enforcement::{decode_fence, exact_bytes};
use cma_runtime_wire::runtime_ledger_maintenance::valid_sha256;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("ledger_descriptor_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const LEGACY_VERSION: u8 = 2;
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const LIVE_VERSION: u8 = 4;
#[cfg_attr(verus_keep_ghost, verus_verify)]
/// One GiB logical/page ceiling for new retained homes, plus the physical reserve.
/// This is not an import budget or a claim about any exhausted legacy home.
pub const PAGES: u32 = 262_144;
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const BARRIER: &str = "mutation-ledger-v2.required.json";

// Rule — Admit the live descriptor envelope only at the fresh intent version and without a predecessor.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures result == sealed_fresh_intent_rule(envelope, target, predecessor, digest),
))]
pub fn sealed_fresh_intent(
    envelope: u8,
    target: u8,
    predecessor: Option<u64>,
    digest: &str,
) -> bool {
    envelope == 1 && target == LIVE_VERSION && predecessor.is_none() && valid_sha256(digest)
}

// Rule — Permit an unsealed descriptor only at the historical intent version.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures result == historical_fresh_intent_rule(target),
))]
pub fn historical_fresh_intent(target: u8) -> bool {
    target == LEGACY_VERSION
}

// Rule — Require conversion envelope version one, an original predecessor and a well-formed target digest.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures result == conversion_intent_rule(envelope, predecessor, digest),
))]
pub fn conversion_intent(envelope: u8, predecessor: Option<u64>, digest: &str) -> bool {
    envelope == 1 && predecessor.is_some() && valid_sha256(digest)
}

// Rule — Recognize precisely the legacy and live descriptor versions.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures result == descriptor_version_rule(version),
))]
pub fn descriptor_version(version: u8) -> bool {
    matches!(version, LEGACY_VERSION | LIVE_VERSION)
}

// Rule — A predecessor must belong to the live format and its generation must be within the retained lifetime.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures result == descriptor_predecessor_rule(version, born, current, generation, digest),
))]
pub fn descriptor_predecessor(
    version: u8,
    born: u64,
    current: u64,
    generation: u64,
    digest: &str,
) -> bool {
    version == LIVE_VERSION && born <= generation && generation <= current && valid_sha256(digest)
}

// Rule — Keep a retained intent only if its original bytes exactly match the encoded form.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures result == exact_intent_encoding_rule(observed@, encoded@),
))]
pub fn exact_intent_encoding(observed: &[u8], encoded: &[u8]) -> bool {
    exact_bytes(observed, encoded)
}

// Rule — Compare the generation of an unused historical ledger with its original descriptor birth.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures result == historical_generation_rule(observed, born),
))]
pub fn historical_generation_matches(observed: u64, born: u64) -> bool {
    observed == born
}

// Rule — Require the Runtime mutation ledger's retained SQLite application identity.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures result == descriptor_application_rule(observed),
))]
pub fn descriptor_application_matches(observed: i64) -> bool {
    observed == 0x434d4132
}

// Rule — Require the database format to carry the exact descriptor version.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures result == descriptor_database_version_rule(observed, version),
))]
pub fn descriptor_database_version_matches(observed: i64, version: u8) -> bool {
    observed == i64::from(version)
}

// Rule — Qualify readback only when its generation is at or after descriptor birth.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures result == descriptor_generation_floor_rule(observed, born),
))]
pub fn descriptor_generation_at_least_birth(observed: u64, born: u64) -> bool {
    observed >= born
}

// Rule — SQLite must supply exactly eight big-endian bytes at or after descriptor birth.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures descriptor_generation_bytes_rule(bytes@, born, result),
))]
pub fn descriptor_generation_bytes(bytes: &[u8], born: u64) -> Option<u64> {
    let generation = match decode_fence(bytes) {
        Some(value) => value,
        None if exact_bytes(bytes, &[0; 8]) => 0,
        None => return None,
    };
    if descriptor_generation_at_least_birth(generation, born) {
        Some(generation)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct DescriptorIdentity<'a> {
    pub sandbox: &'a str,
    pub home: &'a str,
    pub admission: &'a str,
    pub pages: u32,
}

// Rule — Require the installed Sandbox, Home, admission and capacity and a birth in the current lifetime.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures result == descriptor_identity_rule(observed, expected, born, current),
))]
pub fn descriptor_identity_matches(
    observed: DescriptorIdentity<'_>,
    expected: DescriptorIdentity<'_>,
    born: u64,
    current: u64,
) -> bool {
    observed.sandbox == expected.sandbox
        && observed.home == expected.home
        && observed.admission == expected.admission
        && observed.pages == expected.pages
        && 0 < born
        && born <= current
}

// Rule — Require the original store text to match the canonical text returned by the UUID parser.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures result == descriptor_store_spelling_rule(original, rendered),
))]
pub fn descriptor_store_spelling_matches(original: &str, rendered: Option<&str>) -> bool {
    match rendered {
        Some(rendered) => original == rendered,
        None => false,
    }
}

// Rule — Match the same number of components and their exact values.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures result == descriptor_path_rule(observed@, expected@),
))]
pub fn descriptor_path_matches(
    observed: &[crate::filesystem_rules::PathPart<'_>],
    expected: &[crate::filesystem_rules::PathPart<'_>],
) -> bool {
    observed.len() == expected.len()
        && crate::filesystem_rules::path_components_equal(observed, 0, expected, 0, observed.len())
}

// Rule — Apply the exact retained schema field byte ceiling.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures result == historical_schema_field_rule(field),
))]
pub fn historical_schema_field_fits(field: &str) -> bool {
    field.as_bytes().len() <= 65_536
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct HistoricalAccounting {
    pub rows: i64,
    pub singleton: i64,
    pub revision: i64,
    pub reserved: i64,
    pub operations: i64,
    pub authority: i64,
    pub terminal: i64,
}

// Rule — An unused version-two ledger has one pristine accounting row and no effect rows.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures result == unused_historical_ledger_rule(&accounting, effect_tables@),
))]
pub fn unused_historical_ledger(
    accounting: HistoricalAccounting,
    effect_tables: [bool; 5],
) -> bool {
    accounting.rows == 1
        && accounting.singleton == 1
        && accounting.revision == 0
        && accounting.reserved == 0
        && accounting.operations == 0
        && accounting.authority == 0
        && accounting.terminal == 0
        && !effect_tables[0]
        && !effect_tables[1]
        && !effect_tables[2]
        && !effect_tables[3]
        && !effect_tables[4]
}

// Rule — Match the observed schema digest against the complete retained schema fingerprint.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures result == historical_schema_digest_rule(observed@),
))]
pub fn historical_schema_digest_matches(observed: &[u8]) -> bool {
    // Fingerprint of the retained version-two schema in ledger_format/descriptor.rs.
    exact_bytes(
        observed,
        b"891380e99f4c693476399b7b12b753c66ecd78a536208b5850a1df9e8fa873da",
    )
}

// Rule — Read the second directory entry only after matching the original marker name.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures result == barrier_entry_rule(name@),
))]
pub fn barrier_entry_matches(name: &[u8]) -> bool {
    exact_bytes(name, b"mutation-ledger-v2.required.json")
}

// Rule — Once the first entry is the original marker, the directory must have no second entry.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures result == barrier_inventory_rule(extra),
))]
pub fn barrier_inventory_matches(extra: bool) -> bool {
    !extra
}

// Rule — Select historical bytes only for an exact path from the retained list.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures result == barrier_contents_rule(path@, paths@, historical, current),
))]
pub fn barrier_contents<'a>(
    path: &[crate::filesystem_rules::PathPart<'_>],
    paths: &[&[crate::filesystem_rules::PathPart<'_>]],
    historical: &'a [u8],
    current: &'a [u8],
) -> &'a [u8] {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= paths.len(),
            forall |j: int| 0 <= j < index ==> !descriptor_path_rule(path@, #[trigger] paths@[j]@),
        decreases paths.len() - index,
    ))]
    while index < paths.len() {
        if descriptor_path_matches(path, paths[index]) {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(descriptor_path_rule(path@, paths@[index as int]@));
                assert(exists |j: int| 0 <= j < paths@.len()
                    && descriptor_path_rule(path@, #[trigger] paths@[j]@));
            }
            return historical;
        }
        index += 1;
    }
    current
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct SealedFreshEncoding<'a> {
    pub version: u8,
    pub digest: &'a str,
}

// Rule — No retained digest selects a historical descriptor. Otherwise encode the original digest at version one.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures fresh_encoding_rule(digest, result),
))]
pub fn fresh_intent_encoding(digest: Option<&str>) -> Option<SealedFreshEncoding<'_>> {
    match digest {
        Some(digest) => Some(SealedFreshEncoding { version: 1, digest }),
        None => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct FreshDescriptor<'a, Path, Predecessor> {
    pub version: u8,
    pub store: String,
    pub sandbox: &'a str,
    pub home: &'a str,
    pub state_root: Path,
    pub home_root: Path,
    pub transfer_root: Path,
    pub born: u64,
    pub admission: &'static str,
    pub pages: u32,
    pub predecessor: Option<Predecessor>,
}

// Rule — A fresh descriptor needs a configured Home and carries the complete original allocation identity.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures fresh_descriptor_rule(store, sandbox, home, roots, generation, result),
))]
pub fn fresh_descriptor<'a, Path, Predecessor>(
    store: String,
    sandbox: &'a str,
    home: Option<&'a str>,
    roots: (Path, Path, Path),
    generation: u64,
) -> Option<FreshDescriptor<'a, Path, Predecessor>> {
    let home = home?;
    Some(FreshDescriptor {
        version: LIVE_VERSION,
        store,
        sandbox,
        home,
        state_root: roots.0,
        home_root: roots.1,
        transfer_root: roots.2,
        born: generation,
        admission: "fresh",
        pages: PAGES,
        predecessor: None,
    })
}

// Rule — An empty parent admits directory creation followed by writing the marker at the requested path.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures barrier_publication_rule(parent, destination, empty, result),
))]
pub fn barrier_publication<T>(parent: T, destination: T, empty: bool) -> Option<(T, T)> {
    if empty {
        Some((parent, destination))
    } else {
        None
    }
}

// Rule — Re-encode the live record as version two without carrying a predecessor.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures historical_descriptor_header_rule::<Predecessor>(result),
))]
pub fn historical_descriptor_header<Predecessor>() -> (u8, Option<Predecessor>) {
    (LEGACY_VERSION, None)
}

// Rule — Retained installation barriers always live under the transfer root's runtime state.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures descriptor_install_parts_rule(result),
))]
pub fn descriptor_install_parts() -> (&'static str, &'static str) {
    ("runtime-state", BARRIER)
}

// Rule — Each runtime generation and the base layout use authority before mutation state.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures descriptor_marker_parts_rule(generation, result),
))]
pub fn descriptor_marker_parts(generation: u64) -> (u64, [&'static str; 2], &'static str) {
    (
        generation,
        ["mutation-authority", "runtime-mutations"],
        BARRIER,
    )
}
