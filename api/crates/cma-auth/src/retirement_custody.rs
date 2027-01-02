//! Which key the retiring Sandbox names, in custody read order.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("retirement_custody_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct Local<'a> {
    pub current: Option<&'a str>,
    pub pending: Option<&'a str>,
    pub debt: &'a [&'a str],
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct Row<'a> {
    pub owner: &'a str,
    pub sandbox: &'a str,
    pub id: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct Material<'a> {
    pub row: Row<'a>,
    pub same_source: bool,
    pub matches_source: Option<bool>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct Inventory<'a> {
    pub owner: &'a str,
    pub sandbox: &'a str,
    pub materials: &'a [Material<'a>],
    pub revocations: Option<&'a [Row<'a>]>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum Custody {
    Named,
    Displaced,
    ReadMaterials,
    CheckSource(usize),
    ReadRevocations,
    BadMaterial,
    BadRevocation,
    Missing,
}

// Rule — Local keys precede materials and then revocations. The first foreign or invalid row stops the search before its key can match.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures custody_rule(id, local, inventory, result)))]
pub fn custody(id: &str, local: Local<'_>, inventory: Option<Inventory<'_>>) -> Custody {
    use Custody::*;
    if local.current == Some(id) || local.pending == Some(id) {
        return Named;
    }
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant i <= local.debt.len(), !local_hit(id, local),
            forall |j: int| 0 <= j < i ==> (#[trigger] local.debt@[j])@ != id@,
        decreases local.debt.len() - i,
    ))]
    while i < local.debt.len() {
        if local.debt[i] == id {
            return Displaced;
        }
        i += 1;
    }
    let Some(list) = inventory else {
        return ReadMaterials;
    };
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant i <= list.materials.len(), clear_materials(list, id, i as int),
            inventory == Some(list), !local_hit(id, local), !displaced_key(id, local),
        decreases list.materials.len() - i,
    ))]
    while i < list.materials.len() {
        let material = &list.materials[i];
        let row = &material.row;
        if row.sandbox != list.sandbox || row.owner != list.owner || !material.same_source {
            return BadMaterial;
        }
        match material.matches_source {
            None => return CheckSource(i),
            Some(false) => return BadMaterial,
            Some(true) => {}
        }
        if row.id == id {
            return Named;
        }
        i += 1;
    }
    let Some(rows) = list.revocations else {
        return ReadRevocations;
    };
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant i <= rows.len(), clear_revocations(list, id, rows@, i as int),
            inventory == Some(list), !local_hit(id, local), !displaced_key(id, local),
            list.revocations == Some(rows), clear_materials(list, id, list.materials@.len() as int),
        decreases rows.len() - i,
    ))]
    while i < rows.len() {
        let row = &rows[i];
        if row.owner != list.owner || row.sandbox != list.sandbox {
            return BadRevocation;
        }
        if row.id == id {
            return Named;
        }
        i += 1;
    }
    Missing
}

// Rule — An issuance digest has exactly 64 bytes, each a decimal digit or a lowercase letter a through f.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures issuance_digest_rule(bytes@, result)))]
pub fn issuance_digest(bytes: &[u8]) -> bool {
    bytes.len() == 64 && bytes.iter().all(
        #[cfg_attr(verus_keep_ghost, verus_spec(ok: bool => ensures ok == issuance_digit(*byte)))]
        |byte| byte.is_ascii_digit() || matches!(*byte, b'a'..=b'f'),
    )
}

// Rule — Accept a mint_ prefix with a UUID suffix or a complete issuance digest.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires one_mint_answer(bytes@, parse),
    ensures issuance_mint_rule(bytes@, parse, result),
))]
pub fn issuance_mint_id<'a>(bytes: &'a [u8], parse: impl FnOnce(&'a [u8]) -> bool) -> bool {
    let prefix = [b'm', b'i', b'n', b't', b'_'];
    if bytes.starts_with(&prefix) {
        parse(&bytes[5..])
    } else {
        issuance_digest(bytes)
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MaterialKind {
    Managed,
    ManagedConnection,
    Binding,
    Provided,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SourceCheck {
    Accept,
    Reject,
    CheckRoute,
    CompareProviderId,
    CompareSuppliedDigest,
}

// Rule — Require source authority first. Only managed sources admit a valid route. Otherwise compare a binding with its provider ID or a supplied value with its source digest.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures material_matches_rule(authority, has_route, valid_route, digest_matches, result),
))]
pub fn material_matches(
    authority: Option<MaterialKind>,
    has_route: bool,
    valid_route: Option<bool>,
    digest_matches: Option<bool>,
) -> SourceCheck {
    use MaterialKind::*;
    use SourceCheck::*;
    let Some(kind) = authority else {
        return Reject;
    };
    if has_route {
        if !matches!(kind, Managed | ManagedConnection) {
            return Reject;
        }
        return match valid_route {
            None => CheckRoute,
            Some(false) => Reject,
            Some(true) => Accept,
        };
    }
    match kind {
        Managed | ManagedConnection => Accept,
        Binding | Provided => match digest_matches {
            Some(true) => Accept,
            Some(false) => Reject,
            None if matches!(kind, Binding) => CompareProviderId,
            None => CompareSuppliedDigest,
        },
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum MaterialSource<'a> {
    Managed,
    ManagedConnection,
    Binding {
        valid_id: bool,
        endpoint: Option<(usize, bool, bool)>,
    },
    Provided(&'a [u8]),
}

// Rule — Managed keys require expiry. Other keys require version one, no expiry and a provided- identity with a lowercase digest, matching the supplied digest or a valid binding.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures material_authority_rule(source, provider_id@, version, expiry, result),
))]
pub fn material_authority(
    source: MaterialSource<'_>,
    provider_id: &[u8],
    version: i64,
    expiry: &str,
) -> Option<MaterialKind> {
    let prefix = [b'p', b'r', b'o', b'v', b'i', b'd', b'e', b'd', b'-'];
    let kind = match source {
        MaterialSource::Managed => MaterialKind::Managed,
        MaterialSource::ManagedConnection => MaterialKind::ManagedConnection,
        MaterialSource::Binding { valid_id, endpoint } => {
            if !valid_id {
                return None;
            }
            if let Some((bytes, whitespace, control)) = endpoint {
                if bytes == 0 || bytes > 4096 || whitespace || control {
                    return None;
                }
            }
            if !provider_id.starts_with(&prefix) || !issuance_digest(&provider_id[9..]) {
                return None;
            }
            MaterialKind::Binding
        }
        MaterialSource::Provided(hash) => {
            if !issuance_digest(hash)
                || !provider_id.starts_with(&prefix)
                || &provider_id[9..] != hash
            {
                return None;
            }
            #[cfg(verus_keep_ghost)]
            proof! { assert(provider_id@.skip(9) == hash@); }
            MaterialKind::Provided
        }
    };
    let accepted = match kind {
        MaterialKind::Managed | MaterialKind::ManagedConnection => !expiry.is_empty(),
        MaterialKind::Binding | MaterialKind::Provided => version == 1 && expiry.is_empty(),
    };
    if accepted {
        Some(kind)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ownership {
    Refuse,
    CompareSources,
    CheckSource,
    CheckConnection,
    Accept,
}

// Rule — Require the same owner and Sandbox before comparing sources, then check the source before the connection.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures owned_material_rule(actual, expected, same_source, source_ok, connection_ok, result),
))]
pub fn owned_material(
    actual: (&str, &str),
    expected: (&str, &str),
    same_source: Option<bool>,
    source_ok: Option<bool>,
    connection_ok: Option<bool>,
) -> Ownership {
    use Ownership::*;
    if actual.0 != expected.0 || actual.1 != expected.1 {
        return Refuse;
    }
    match (same_source, source_ok, connection_ok) {
        (None, _, _) => CompareSources,
        (Some(true), None, _) => CheckSource,
        (Some(true), Some(true), None) => CheckConnection,
        (Some(true), Some(true), Some(true)) => Accept,
        _ => Refuse,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RepositoryAccess {
    Public,
    Private,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct Connection<'a> {
    pub github: &'a str,
    pub selected: Option<(&'a str, &'a str)>,
    pub route_id: Option<&'a str>,
    pub required: Option<(&'a str, RepositoryAccess)>,
    pub attached: Option<(&'a str, RepositoryAccess)>,
}

// Rule — Pair selection and route. Only the selected GitHub ID reaches route validation, then repository name and access must match exactly.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures connection_rule(facts, valid, result)))]
pub fn connection_matches(facts: Connection<'_>, valid: Option<bool>) -> Option<bool> {
    match (facts.selected, facts.route_id) {
        (None, None) => Some(true),
        (Some((service, id)), Some(actual)) => {
            if service != facts.github || id != actual {
                return Some(false);
            }
            let Some(ok) = valid else {
                return None;
            };
            if !ok {
                return Some(false);
            }
            Some(match (facts.required, facts.attached) {
                (None, None) => true,
                (Some((repo, need)), Some((name, access))) => {
                    repo == name
                        && matches!(
                            (need, access),
                            (RepositoryAccess::Public, RepositoryAccess::Public)
                                | (RepositoryAccess::Private, RepositoryAccess::Private)
                        )
                }
                _ => false,
            })
        }
        _ => Some(false),
    }
}

// Rule — A revision supplies its own generation floor. Without one take the last grant or zero.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures generation_floor_rule(revision, last_grant, result)))]
pub fn generation_floor(revision: Option<u64>, last_grant: Option<u64>) -> u64 {
    match revision {
        Some(floor) => floor,
        None => last_grant.unwrap_or(0),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reference<'a> {
    Absent,
    HashConsent,
    Selected(&'a str),
}

// Rule — Hash only for an owned selection strictly above the effective floor and return its exact ID only on a matching consent digest.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures issuance_reference_rule(selected, original, revision, last_grant, generation, consent, result),
))]
pub fn issuance_reference<'a>(
    selected: Option<&'a str>,
    original: Option<&[u8; 32]>,
    revision: Option<u64>,
    last_grant: Option<u64>,
    generation: u64,
    consent: Option<&[u8; 32]>,
) -> Reference<'a> {
    use Reference::*;
    let (Some(id), Some(scope)) = (selected, original) else {
        return Absent;
    };
    let floor = generation_floor(revision, last_grant);
    if generation <= floor {
        return Absent;
    }
    match consent {
        None => HashConsent,
        Some(current) => {
            if current == scope {
                Selected(id)
            } else {
                Absent
            }
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct Revival<'a, S, T, C> {
    pub scope: (&'a S, &'a [T], Option<&'a C>, u64),
    pub generation: u64,
}

// Rule — Bind the exact generation to the ordered digest input of original source, untranslated services, exact selection and effective floor.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures revival_rule(source, services, selection, revision, last_grant, generation, result),
))]
pub fn revival<'a, S, T, C>(
    source: &'a S,
    services: &'a [T],
    selection: Option<&'a C>,
    revision: Option<u64>,
    last_grant: Option<u64>,
    generation: u64,
) -> Revival<'a, S, T, C> {
    Revival {
        scope: (
            source,
            services,
            selection,
            generation_floor(revision, last_grant),
        ),
        generation,
    }
}
