use vstd::string::StringSliceAdditionalSpecFns;

verus! {
pub open spec fn startup_control_scalar(scalar: char) -> bool {
    (scalar as u32) < 32 || (127 <= scalar as u32 <= 159)
}
pub open spec fn startup_alias_valid(value: &str) -> bool {
    0 < value.spec_bytes().len() <= 8192
        && (forall|i: int| 0 <= i < value@.len() ==> !startup_control_scalar(#[trigger] value@[i]))
}
pub open spec fn startup_target_alias_valid_rule(value: &str, result: bool) -> bool {
    result <==> startup_alias_valid(value)
}
pub open spec fn startup_alias_eq(left: StartupTargetAlias<'_>, right: StartupTargetAlias<'_>) -> bool {
    left.kind == right.kind && left.value@ == right.value@
}
pub open spec fn startup_target_claim_aliases_rule(
    name: &str, uid: &str, member: Option<&str>, result: Option<[StartupTargetAlias<'_>; 3]>,
) -> bool {
    let complete = startup_alias_valid(name) && startup_alias_valid(uid) && member.is_some()
        && startup_alias_valid(member.unwrap());
    match result {
        None => !complete,
        Some(aliases) => complete && aliases@.len() == 3
            && aliases@[0].kind == StartupAliasKind::NativeClaim && aliases@[0].value@ == name@
            && aliases@[1].kind == StartupAliasKind::NativeClaimUid && aliases@[1].value@ == uid@
            && aliases@[2].kind == StartupAliasKind::NativeMember && aliases@[2].value@ == member.unwrap()@,
    }
}
pub open spec fn startup_alias_occurs(aliases: Seq<StartupTargetAlias<'_>>, observed: StartupTargetAlias<'_>) -> bool {
    exists|i: int| 0 <= i < aliases.len() && startup_alias_eq(#[trigger] aliases[i], observed)
}
pub open spec fn startup_target_alias_conflict_rule(
    prior: &[StartupTargetAlias<'_>], observed: StartupTargetAlias<'_>, result: bool,
) -> bool {
    result <==> startup_alias_occurs(prior@, observed)
}
pub open spec fn startup_targets_disjoint_rule(
    prior: &[StartupTargetAlias<'_>], current: &[StartupTargetAlias<'_>], result: bool,
) -> bool {
    result <==> forall|i: int| 0 <= i < current@.len()
        ==> !startup_alias_occurs(prior@, #[trigger] current@[i])
}

pub open spec fn startup_runtime_is_native(runtime: Option<StartupRuntime<'_>>) -> bool {
    match runtime {
        Some(runtime) => match runtime.member { Ok(Some(_)) => true, _ => false },
        None => false,
    }
}

pub open spec fn startup_alias_at(alias: Option<StartupTargetAlias<'_>>, kind: StartupAliasKind, value: &str) -> bool {
    alias.is_some() && alias.unwrap().kind == kind && alias.unwrap().value@ == value@
}

pub open spec fn startup_runtime_valid(runtime: StartupRuntime<'_>) -> bool {
    startup_alias_valid(runtime.handle) && match runtime.member {
        Err(AmbiguousStartupTarget) => false,
        Ok(None) => true,
        Ok(Some((name, uid))) => startup_alias_valid(name) && startup_alias_valid(uid),
    }
}

pub open spec fn startup_target_runtime_rule(
    runtime: Option<StartupRuntime<'_>>, result: Result<[Option<StartupTargetAlias<'_>>; 3], AmbiguousStartupTarget>,
) -> bool {
    match (runtime, result) {
        (None, Ok(aliases)) => aliases@[0].is_none() && aliases@[1].is_none() && aliases@[2].is_none(),
        (Some(runtime), Ok(aliases)) => startup_runtime_valid(runtime)
            && startup_alias_at(aliases@[0], StartupAliasKind::Runtime, runtime.handle)
            && match runtime.member {
                Ok(None) => aliases@[1].is_none() && aliases@[2].is_none(),
                Ok(Some((name, uid))) => startup_alias_at(aliases@[1], StartupAliasKind::NativeMember, name)
                    && startup_alias_at(aliases@[2], StartupAliasKind::NativeMemberUid, uid),
                Err(AmbiguousStartupTarget) => false,
            },
        (Some(runtime), Err(AmbiguousStartupTarget)) => !startup_runtime_valid(runtime),
        (None, Err(AmbiguousStartupTarget)) => false,
    }
}

pub open spec fn startup_claim_valid(claim: StartupClaim<'_>) -> bool {
    startup_alias_valid(claim.name) && startup_alias_valid(claim.uid)
        && claim.member.is_some() && startup_alias_valid(claim.member.unwrap())
}

pub open spec fn startup_claim_at(
    name: Option<StartupTargetAlias<'_>>, uid: Option<StartupTargetAlias<'_>>,
    member: Option<StartupTargetAlias<'_>>, claim: StartupClaim<'_>,
) -> bool {
    startup_alias_at(name, StartupAliasKind::NativeClaim, claim.name)
        && startup_alias_at(uid, StartupAliasKind::NativeClaimUid, claim.uid)
        && startup_alias_at(member, StartupAliasKind::NativeMember, claim.member.unwrap())
}

pub open spec fn startup_home_valid(home: Option<StartupHome<'_>>, native: bool) -> bool {
    match home {
        None => !native,
        Some(home) => startup_alias_valid(home.volume)
            && (match home.receipt {
                None => !native,
                Some(receipt) => startup_alias_valid(receipt.storage)
                    && startup_alias_valid(receipt.generation)
                    && (match receipt.native {
                        None => true,
                        Some(origin) => startup_claim_valid(origin.claim)
                            && startup_alias_valid(origin.member_uid) && startup_alias_valid(origin.pvc_uid),
                    }),
            })
            && (match home.pool {
                None => true,
                Some(pool) => !pool.cleanup && pool.assigned.is_some() && startup_claim_valid(pool.assigned.unwrap()),
            }),
    }
}

pub open spec fn startup_home_aliases(
    aliases: Seq<Option<StartupTargetAlias<'_>>>, home: Option<StartupHome<'_>>,
) -> bool {
    match home {
        None => forall|i: int| 0 <= i < 11 ==> (#[trigger] aliases[i]).is_none(),
        Some(home) => startup_alias_at(aliases[0], StartupAliasKind::HomeVolume, home.volume)
            && (match home.receipt {
                Some(receipt) => startup_alias_at(aliases[1], StartupAliasKind::HomeStorage, receipt.storage)
                    && startup_alias_at(aliases[2], StartupAliasKind::HomeStorageUid, receipt.generation)
                    && (match receipt.native {
                        Some(origin) => startup_claim_at(aliases[3], aliases[4], aliases[5], origin.claim)
                            && startup_alias_at(aliases[6], StartupAliasKind::NativeMemberUid, origin.member_uid)
                            && startup_alias_at(aliases[7], StartupAliasKind::HomeStorageUid, origin.pvc_uid),
                        None => aliases[3].is_none() && aliases[4].is_none() && aliases[5].is_none()
                            && aliases[6].is_none() && aliases[7].is_none(),
                    }),
                None => aliases[1].is_none() && aliases[2].is_none() && aliases[3].is_none()
                    && aliases[4].is_none() && aliases[5].is_none() && aliases[6].is_none() && aliases[7].is_none(),
            })
            && (match home.pool {
                Some(pool) => startup_claim_at(aliases[8], aliases[9], aliases[10], pool.assigned.unwrap()),
                None => aliases[8].is_none() && aliases[9].is_none() && aliases[10].is_none(),
            }),
    }
}

pub open spec fn startup_target_home_rule(
    current: Option<StartupRuntime<'_>>, suspended: Option<StartupRuntime<'_>>, home: Option<StartupHome<'_>>,
    result: Result<[Option<StartupTargetAlias<'_>>; 11], AmbiguousStartupTarget>,
) -> bool {
    let valid = startup_home_valid(home, startup_runtime_is_native(current) || startup_runtime_is_native(suspended));
    match result {
        Err(AmbiguousStartupTarget) => !valid,
        Ok(aliases) => valid && startup_home_aliases(aliases@, home),
    }
}
}
