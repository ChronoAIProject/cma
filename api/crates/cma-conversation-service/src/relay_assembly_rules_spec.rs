verus! {

pub open spec fn relay_member_admission_rule(
    addressed: &str, instance: &str, now_ms: i64, expires_at_ms: i64, draining: bool, admitted: bool,
) -> bool {
    admitted <==> (addressed@ == instance@ && now_ms < expires_at_ms && !draining)
}

pub open spec fn relay_live_member_entry(addressed: &str, now_ms: i64, member: (&str, i64, bool)) -> bool {
    relay_member_admission_rule(addressed, member.0, now_ms, member.1, member.2, true)
}

pub open spec fn relay_first_live_member_rule(
    addressed: &str, now_ms: i64, members: Seq<(&str, i64, bool)>, selected: Option<usize>,
) -> bool {
    match selected {
        Some(index) => index < members.len()
            && relay_live_member_entry(addressed, now_ms, members[index as int])
            && (forall |i: int| 0 <= i < index ==> !relay_live_member_entry(addressed, now_ms, #[trigger] members[i])),
        None => forall |i: int| 0 <= i < members.len() ==> !relay_live_member_entry(addressed, now_ms, #[trigger] members[i]),
    }
}

pub open spec fn relay_owner_expiry_rule(owner: i64, member: i64, expiry: i64) -> bool {
    expiry <= owner && expiry <= member && (expiry == owner || expiry == member)
}

pub open spec fn relay_owner_lifetime_rule(remaining_ms: i64, lifetime: Option<u64>) -> bool {
    match lifetime {
        Some(ms) => ms > 0 && ms as int == remaining_ms as int,
        None => remaining_ms <= 0,
    }
}

pub open spec fn relay_sample_clock_rule(sample_ms: i64, elapsed_ms: u128, projected: i64) -> bool {
    let elapsed = if elapsed_ms as int <= i64::MAX as int { elapsed_ms as int } else { i64::MAX as int };
    let advanced = sample_ms as int + elapsed;
    (advanced <= i64::MAX as int && projected as int == advanced)
        || (advanced > i64::MAX as int && projected == i64::MAX)
}

pub open spec fn relay_owner_diagnostic_rule<Request>(peer: Option<Request>, enabled: bool, hash: Option<Request>) -> bool {
    hash == if enabled { peer } else { None }
}

pub open spec fn relay_resolved_authority_rule(
    current: bool, authority: (&str, &str, u64, u32), owner: (&str, &str, u64, u32),
    resolved: ResolvedAuthority,
) -> bool {
    let exact = (authority.0@, authority.1@, authority.2, authority.3)
        == (owner.0@, owner.1@, owner.2, owner.3);
    match resolved {
        ResolvedAuthority::Stale => !current,
        ResolvedAuthority::WrongToken => current && !exact,
        ResolvedAuthority::Use => current && exact,
    }
}

pub open spec fn relay_owner_read_rule<Sample>(ready: bool, sampled: Option<Sample>, next: OwnerRead<Sample>) -> bool {
    match next {
        OwnerRead::Refuse => !ready,
        OwnerRead::UseMembership(sample) => ready && sampled == Some(sample),
        OwnerRead::ReadMembership => ready && sampled is None,
    }
}


}
