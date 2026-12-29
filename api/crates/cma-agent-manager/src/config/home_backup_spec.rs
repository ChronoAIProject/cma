verus! {

pub open spec fn backup_rule(
    class_valid: Option<bool>,
    enabled: bool,
    interval: u64,
    max_in_flight: u16,
    result: Option<&str>,
) -> bool {
    let valid = class_valid != Some(false);
    let present = class_valid.is_some() || !enabled;
    let bounded = 1 <= interval <= 1800;
    let positive = max_in_flight > 0;
    match result {
        None => valid && present && bounded && positive && !enabled,
        Some(reason) =>
            (reason@ == "CHRONO_HOME_BACKUP_SNAPSHOT_CLASS must be a DNS subdomain"@ && !valid)
            || (reason@ == "CHRONO_HOME_BACKUP_SNAPSHOT_CLASS is required when home backup is enabled"@
                && valid && !present)
            || (reason@ == "CHRONO_HOME_BACKUP_INTERVAL_SECONDS must be in 1..=1800"@
                && valid && present && !bounded)
            || (reason@ == "CHRONO_HOME_BACKUP_MAX_IN_FLIGHT must be in 1..=65535"@
                && valid && present && bounded && !positive)
            || (reason@ == "CHRONO_HOME_BACKUP_ENABLED requires a qualified capture and recovery worker; capture foundation cannot be enabled"@
                && valid && present && bounded && positive && enabled),
    }
}

pub open spec fn label_alnum(byte: u8) -> bool {
    b'a' <= byte <= b'z' || b'0' <= byte <= b'9'
}

pub open spec fn dns_label_rule(label: Seq<u8>, accepted: bool) -> bool {
    accepted == (
        1 <= label.len() <= 63
        && forall|index: int| 0 <= index < label.len()
            ==> (label_alnum(#[trigger] label[index])
                || (0 < index < label.len() - 1 && label[index] == b'-'))
    )
}

}
