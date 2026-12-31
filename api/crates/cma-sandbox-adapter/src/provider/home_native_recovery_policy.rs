#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("home_native_recovery_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const NATIVE_HOME_RECOVERY_PAGES: u32 = 64;

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum NativeHomeRecoveryPage<'a> {
    Complete,
    Repeated,
    Limit,
    Next { cursor: &'a str, remaining: u32 },
}

#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures native_home_recovery_claim_rule(
    previous, annotation, expected_label, observed_label, accepted
)))]
pub fn native_home_recovery_claim<T>(
    previous: Option<&T>,
    annotation: Option<&str>,
    expected_label: &str,
    observed_label: Option<&str>,
) -> bool {
    previous.is_none()
        && annotation.is_some()
        && match observed_label {
            Some(label) => label == expected_label,
            None => false,
        }
}

#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures native_home_recovery_page_rule(
    observed, seen@, remaining, step
)))]
pub fn native_home_recovery_page<'a>(
    observed: Option<&'a str>,
    seen: &[String],
    remaining: u32,
) -> NativeHomeRecoveryPage<'a> {
    let Some(cursor) = observed else {
        return NativeHomeRecoveryPage::Complete;
    };
    if cursor.is_empty() {
        return NativeHomeRecoveryPage::Complete;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= seen@.len(), observed == Some(cursor), cursor@.len() > 0,
            forall |prior: int| 0 <= prior < index ==> (#[trigger] seen@[prior]@) != cursor@,
        decreases seen@.len() - index,
    ))]
    while index < seen.len() {
        if seen[index].as_str() == cursor {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(seen@[index as int]@ == cursor@);
                assert(exists |prior: int| 0 <= prior < seen@.len() && (#[trigger] seen@[prior]@) == cursor@);
            }
            return NativeHomeRecoveryPage::Repeated;
        }
        index += 1;
    }
    if remaining <= 1 {
        return NativeHomeRecoveryPage::Limit;
    }
    NativeHomeRecoveryPage::Next {
        cursor,
        remaining: remaining - 1,
    }
}

// Retain the first 52 bytes of the existing canonical Home request digest for the label.
#[cfg_attr(verus_keep_ghost, verus_spec(label => ensures native_home_recovery_label_rule(digest@, label)))]
pub fn native_home_recovery_label(digest: &[u8]) -> Option<&[u8]> {
    if digest.len() < 52 {
        return None;
    }
    Some(&digest[..52])
}
