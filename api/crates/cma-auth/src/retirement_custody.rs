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
    requires forall |suffix: &'a [u8]| #[trigger] parse.requires((suffix,)),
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
