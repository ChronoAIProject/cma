verus! {

pub open spec fn observation_lease_version_rule(version: i64, valid: bool) -> bool {
    valid == (version == 1)
}

pub open spec fn observation_lease_identity_rule(
    epoch: u64, expires: i64, next: i64, agent_bytes: usize, instance_bytes: usize, valid: bool,
) -> bool {
    valid == (
        (epoch == 0 ==> expires == 0 && next == 0)
        && 1 <= agent_bytes <= 256
        && 1 <= instance_bytes <= 256
    )
}

pub open spec fn observation_lease_refresh_rule(next: i64, expires: i64, valid: bool) -> bool {
    valid == (next <= expires)
}

}
