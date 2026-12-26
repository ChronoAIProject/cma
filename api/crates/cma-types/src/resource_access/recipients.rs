//! Compare exact identifier bytes. Audience names have stricter spelling
//! rules than accepted subjects on public and organization links.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("recipients_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum Audience {
    Public,
    Organization,
    Users,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct IdFacts<'a> {
    pub bytes: &'a [u8],
    pub trimmed: usize,
}

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures r == same_bytes(a, b)))]
pub fn same_id(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant a.len() == b.len(), i <= a.len(), forall |j:int| 0 <= j < i ==> a@[j] == b@[j], decreases a.len() - i))]
    while i < a.len() {
        if a[i] != b[i] {
            return false;
        }
        i += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures r == distinct_ids(ids@)))]
pub fn distinct(ids: &[IdFacts<'_>]) -> bool {
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant i <= ids.len(), unique_prefix(ids@, i as int), decreases ids.len() - i))]
    while i < ids.len() {
        let mut j = 0;
        #[cfg_attr(verus_keep_ghost, verus_spec(invariant j <= i < ids.len(), unique_prefix(ids@, i as int), forall |k:int| 0 <= k < j ==> !same_bytes((#[trigger] ids@[k]).bytes, ids@[i as int].bytes), decreases i - j))]
        while j < i {
            if same_id(ids[j].bytes, ids[i].bytes) {
                return false;
            }
            j += 1;
        }
        i += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures r == audience_rule(kind, ids@)))]
pub fn audience(kind: Audience, ids: &[IdFacts<'_>]) -> bool {
    match kind {
        Audience::Public => return true,
        Audience::Organization if ids.len() != 1 => return false,
        Audience::Users if ids.is_empty() || ids.len() > 100 => return false,
        _ => {}
    }
    ids.iter().all(
        #[cfg_attr(verus_keep_ghost, verus_spec(r: bool => ensures r == clean_id(*id)))]
        |id| {
            id.trimmed != 0
                && id.trimmed == id.bytes.len()
                && id.bytes.len() <= 128
                && id.bytes.iter().all(
                    #[cfg_attr(verus_keep_ghost, verus_spec(r: bool => ensures r == (*byte > 31 && *byte != 127)))]
                    |byte| *byte >= 32 && *byte != 127,
                )
        },
    ) && distinct(ids)
}

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures r == digest_rule(bytes@)))]
pub fn lower_hex64(bytes: &[u8]) -> bool {
    bytes.len() == 64
        && bytes.iter().all(
            #[cfg_attr(verus_keep_ghost, verus_spec(r: bool => ensures r == (48 <= *byte <= 57 || 97 <= *byte <= 102)))]
            |byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(byte),
        )
}

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures r == link_rule(kind, ids@, digest@, accepted@)))]
pub fn link(kind: Audience, ids: &[IdFacts<'_>], digest: &[u8], accepted: &[IdFacts<'_>]) -> bool {
    audience(kind, ids)
        && lower_hex64(digest)
        && accepted.len() <= 1000
        && accepted.iter().all(
            #[cfg_attr(verus_keep_ghost, verus_spec(r: bool => ensures r == accepted_id(kind, ids@, *who)))]
            |who| {
                !who.bytes.is_empty()
                    && who.bytes.len() <= 128
                    && (!matches!(kind, Audience::Users)
                        || ids.iter().any(
                            #[cfg_attr(verus_keep_ghost, verus_spec(r: bool => ensures r == same_bytes(id.bytes, who.bytes)))]
                            |id| same_id(id.bytes, who.bytes),
                        ))
            },
        )
        && distinct(accepted)
}

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures r == incoming_rule(link, accepted, org_member, legacy_member)))]
pub fn incoming(link: bool, accepted: bool, org_member: Option<bool>, legacy_member: bool) -> bool {
    if link {
        accepted && !matches!(org_member, Some(false))
    } else {
        legacy_member
    }
}
