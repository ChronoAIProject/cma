verus! {

pub open spec fn native_home_recovery_claim_rule<T>(
    previous: Option<&T>, annotation: Option<&str>, expected: &str, observed: Option<&str>,
    accepted: bool,
) -> bool {
    accepted <==> (previous is None && annotation is Some && (match observed {
        Some(value) => value@ == expected@,
        None => false,
    }))
}

pub open spec fn native_home_recovery_page_rule<'a>(
    observed: Option<&'a str>, seen: Seq<String>, remaining: u32, step: NativeHomeRecoveryPage<'a>,
) -> bool {
    match observed {
        None => step is Complete,
        Some(token) => {
            let repeated = exists |prior: int| 0 <= prior < seen.len() && (#[trigger] seen[prior]@) == token@;
            match step {
                NativeHomeRecoveryPage::Complete => token@.len() == 0,
                NativeHomeRecoveryPage::Repeated => token@.len() > 0 && repeated,
                NativeHomeRecoveryPage::Limit => token@.len() > 0 && !repeated && remaining <= 1,
                NativeHomeRecoveryPage::Next { cursor, remaining: next } =>
                    token@.len() > 0 && !repeated && cursor == token && 1 < remaining && next + 1 == remaining,
            }
        },
    }
}

pub open spec fn native_home_recovery_label_rule(digest: Seq<u8>, label: Option<&[u8]>) -> bool {
    match label {
        Some(prefix) => digest.len() >= 52 && prefix@ == digest.take(52),
        None => digest.len() < 52,
    }
}

}
