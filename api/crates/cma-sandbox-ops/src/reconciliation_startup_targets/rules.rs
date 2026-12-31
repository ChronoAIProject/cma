//! Exact alias namespaces for startup binding admission.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StartupAliasKind {
    Runtime,
    NativeMember,
    NativeMemberUid,
    HomeVolume,
    HomeStorage,
    HomeStorageUid,
    NativeClaim,
    NativeClaimUid,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StartupTargetAlias<'a> {
    pub kind: StartupAliasKind,
    pub value: &'a str,
}

// Rule — An alias is nonempty, no longer than 8192 UTF-8 bytes, and contains no Unicode control scalar.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_target_alias_valid_rule(value, result)))]
#[allow(clippy::needless_as_bytes)]
pub fn startup_target_alias_valid(value: &str) -> bool {
    let bytes = value.as_bytes();
    !bytes.is_empty()
        && bytes.len() <= 8192
        && !value.chars().any(
            #[cfg_attr(verus_keep_ghost, verus_spec(found: bool => ensures found == startup_control_scalar(scalar)))]
            |scalar: char| {
                // Unicode General Category Cc, UnicodeData.txt. https://www.unicode.org/Public/UCD/latest/ucd/UnicodeData.txt
                scalar <= '\u{1f}' || ('\u{7f}' <= scalar && scalar <= '\u{9f}')
            },
        )
}

// Rule — A claim needs its own name and UID and its assigned member name. Each value occupies its own alias namespace.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_target_claim_aliases_rule(name, uid, member, result)))]
pub fn startup_target_claim_aliases<'a>(
    name: &'a str,
    uid: &'a str,
    member: Option<&'a str>,
) -> Option<[StartupTargetAlias<'a>; 3]> {
    let member = member?;
    if !startup_target_alias_valid(name)
        || !startup_target_alias_valid(uid)
        || !startup_target_alias_valid(member)
    {
        return None;
    }
    Some([
        StartupTargetAlias {
            kind: StartupAliasKind::NativeClaim,
            value: name,
        },
        StartupTargetAlias {
            kind: StartupAliasKind::NativeClaimUid,
            value: uid,
        },
        StartupTargetAlias {
            kind: StartupAliasKind::NativeMember,
            value: member,
        },
    ])
}

// Rule — An alias overlaps only an identical value in its own namespace.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_target_alias_conflict_rule(prior, observed, result)))]
pub fn startup_target_alias_conflict(
    prior: &[StartupTargetAlias<'_>],
    observed: StartupTargetAlias<'_>,
) -> bool {
    use StartupAliasKind::*;

    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        index <= prior.len(),
        forall|i: int| 0 <= i < index ==> !startup_alias_eq(#[trigger] prior@[i], observed),
        decreases prior.len() - index,
    ))]
    while index < prior.len() {
        let earlier = prior[index];
        let same_kind = matches!(
            (earlier.kind, observed.kind),
            (Runtime, Runtime)
                | (NativeMember, NativeMember)
                | (NativeMemberUid, NativeMemberUid)
                | (HomeVolume, HomeVolume)
                | (HomeStorage, HomeStorage)
                | (HomeStorageUid, HomeStorageUid)
                | (NativeClaim, NativeClaim)
                | (NativeClaimUid, NativeClaimUid)
        );
        if same_kind && earlier.value == observed.value {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                if same_kind {
                    assert(startup_alias_eq(prior@[index as int], observed));
                    assert(startup_alias_occurs(prior@, observed));
                }
            }
            return true;
        }
        index += 1;
    }
    false
}

// Rule — Only an alias shared with an earlier Sandbox forces overlap. Repetition within this Sandbox does not.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_targets_disjoint_rule(prior, current, result)))]
pub fn startup_targets_disjoint(
    prior: &[StartupTargetAlias<'_>],
    current: &[StartupTargetAlias<'_>],
) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        index <= current.len(),
        forall|i: int| 0 <= i < index
            ==> !startup_alias_occurs(prior@, #[trigger] current@[i]),
        decreases current.len() - index,
    ))]
    while index < current.len() {
        if startup_target_alias_conflict(prior, current[index]) {
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct StartupClaim<'a> {
    pub name: &'a str,
    pub uid: &'a str,
    pub member: Option<&'a str>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct StartupNativeHome<'a> {
    pub claim: StartupClaim<'a>,
    pub member_uid: &'a str,
    pub pvc_uid: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct StartupHomeReceipt<'a> {
    pub storage: &'a str,
    pub generation: &'a str,
    pub native: Option<StartupNativeHome<'a>>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct StartupPool<'a> {
    pub cleanup: bool,
    pub assigned: Option<StartupClaim<'a>>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct StartupHome<'a> {
    pub volume: &'a str,
    pub receipt: Option<StartupHomeReceipt<'a>>,
    pub pool: Option<StartupPool<'a>>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct StartupRuntime<'a> {
    pub handle: &'a str,
    pub member: Result<Option<(&'a str, &'a str)>, AmbiguousStartupTarget>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AmbiguousStartupTarget;

// Rule — A present runtime supplies the exact handle and both parsed native member aliases, or refuses an invalid handle or parse.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_target_runtime_rule(runtime, result)))]
pub fn startup_target_runtime<'a>(
    runtime: Option<StartupRuntime<'a>>,
) -> Result<[Option<StartupTargetAlias<'a>>; 3], AmbiguousStartupTarget> {
    let Some(runtime) = runtime else {
        return Ok([None, None, None]);
    };
    if !startup_target_alias_valid(runtime.handle) {
        return Err(AmbiguousStartupTarget);
    }
    let handle = Some(StartupTargetAlias {
        kind: StartupAliasKind::Runtime,
        value: runtime.handle,
    });
    let Some((name, uid)) = runtime.member? else {
        return Ok([handle, None, None]);
    };
    if !startup_target_alias_valid(name) || !startup_target_alias_valid(uid) {
        return Err(AmbiguousStartupTarget);
    }
    Ok([
        handle,
        Some(StartupTargetAlias {
            kind: StartupAliasKind::NativeMember,
            value: name,
        }),
        Some(StartupTargetAlias {
            kind: StartupAliasKind::NativeMemberUid,
            value: uid,
        }),
    ])
}

// Rule — Preserve every Home, storage, native member and claim alias. A native binding requires a Home receipt. A retained pool must have an assigned claim and no incomplete cleanup.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_target_home_rule(current, suspended, home, result)))]
pub fn startup_target_home<'a>(
    current: Option<StartupRuntime<'_>>,
    suspended: Option<StartupRuntime<'_>>,
    home: Option<StartupHome<'a>>,
) -> Result<[Option<StartupTargetAlias<'a>>; 11], AmbiguousStartupTarget> {
    use StartupAliasKind::*;
    let native = matches!(
        current,
        Some(StartupRuntime {
            member: Ok(Some(_)),
            ..
        })
    ) || matches!(
        suspended,
        Some(StartupRuntime {
            member: Ok(Some(_)),
            ..
        })
    );
    let Some(home) = home else {
        return if native {
            Err(AmbiguousStartupTarget)
        } else {
            Ok([None; 11])
        };
    };
    if !startup_target_alias_valid(home.volume) {
        return Err(AmbiguousStartupTarget);
    }
    let volume = Some(StartupTargetAlias {
        kind: HomeVolume,
        value: home.volume,
    });
    let mut storage = None;
    let mut generation = None;
    let mut origin_aliases = [None; 3];
    let mut native_uid = None;
    let mut pvc = None;
    let mut assigned_aliases = [None; 3];
    if let Some(receipt) = home.receipt {
        if !startup_target_alias_valid(receipt.storage)
            || !startup_target_alias_valid(receipt.generation)
        {
            return Err(AmbiguousStartupTarget);
        }
        storage = Some(StartupTargetAlias {
            kind: HomeStorage,
            value: receipt.storage,
        });
        generation = Some(StartupTargetAlias {
            kind: HomeStorageUid,
            value: receipt.generation,
        });
        if let Some(origin) = receipt.native {
            let [name, uid, member] = startup_target_claim_aliases(
                origin.claim.name,
                origin.claim.uid,
                origin.claim.member,
            )
            .ok_or(AmbiguousStartupTarget)?;
            origin_aliases = [Some(name), Some(uid), Some(member)];
            if !startup_target_alias_valid(origin.member_uid)
                || !startup_target_alias_valid(origin.pvc_uid)
            {
                return Err(AmbiguousStartupTarget);
            }
            native_uid = Some(StartupTargetAlias {
                kind: NativeMemberUid,
                value: origin.member_uid,
            });
            pvc = Some(StartupTargetAlias {
                kind: HomeStorageUid,
                value: origin.pvc_uid,
            });
        }
    } else if native {
        return Err(AmbiguousStartupTarget);
    }
    if let Some(pool) = home.pool {
        if pool.cleanup {
            return Err(AmbiguousStartupTarget);
        }
        let claim = pool.assigned.ok_or(AmbiguousStartupTarget)?;
        let [name, uid, member] = startup_target_claim_aliases(claim.name, claim.uid, claim.member)
            .ok_or(AmbiguousStartupTarget)?;
        assigned_aliases = [Some(name), Some(uid), Some(member)];
    }
    let [origin_name, origin_uid, origin_member] = origin_aliases;
    let [assigned_name, assigned_uid, assigned_member] = assigned_aliases;
    Ok([
        volume,
        storage,
        generation,
        origin_name,
        origin_uid,
        origin_member,
        native_uid,
        pvc,
        assigned_name,
        assigned_uid,
        assigned_member,
    ])
}
