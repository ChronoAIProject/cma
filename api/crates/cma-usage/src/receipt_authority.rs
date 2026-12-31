use crate::sandbox_metrics::{MetricsError, Result};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("receipt_authority_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct AllocationReceiptKey<'a> {
    pub sandbox: &'a str,
    pub owner: Option<&'a str>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum LiveReceiptOwner<'a> {
    Absent,
    Unreadable,
    Owner(&'a str),
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures receipt_scope_rule(
    enabled, admin, principal, sandbox, &result,
)))]
pub fn allocation_receipt_key<'a>(
    enabled: bool,
    admin: bool,
    principal: &'a str,
    sandbox: &'a str,
) -> Result<AllocationReceiptKey<'a>> {
    if !enabled {
        return Err(MetricsError::ReceiptsDisabled);
    }
    Ok(AllocationReceiptKey {
        sandbox,
        owner: if admin { None } else { Some(principal) },
    })
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_receipt_owner_rule(
    retained, live, &result,
)))]
pub fn retained_receipt_owner<'a>(
    retained: &'a str,
    live: LiveReceiptOwner<'_>,
) -> Result<&'a str> {
    match live {
        LiveReceiptOwner::Absent => Ok(retained),
        LiveReceiptOwner::Owner(owner) if owner == retained => Ok(retained),
        _ => Err(MetricsError::NotFound),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn receipt_queries_follow_exact_retained_and_live_authority() {
        let regular = allocation_receipt_key(true, false, "retained", "sandbox").unwrap();
        assert_eq!(regular.owner, Some("retained"));
        assert_eq!(regular.sandbox, "sandbox");
        let admin = allocation_receipt_key(true, true, "operator", "sandbox").unwrap();
        assert_eq!(admin.owner, None);
        assert_eq!(admin.sandbox, "sandbox");
        assert!(matches!(
            allocation_receipt_key(false, true, "operator", "sandbox"),
            Err(MetricsError::ReceiptsDisabled)
        ));
        for live in [
            LiveReceiptOwner::Absent,
            LiveReceiptOwner::Owner("retained"),
        ] {
            assert_eq!(
                retained_receipt_owner("retained", live).unwrap(),
                "retained"
            );
        }
        for live in [
            LiveReceiptOwner::Unreadable,
            LiveReceiptOwner::Owner("changed"),
        ] {
            assert!(matches!(
                retained_receipt_owner("retained", live),
                Err(MetricsError::NotFound)
            ));
        }
    }
}
