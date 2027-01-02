use cma_core_store::operation_rules::lifecycle_renewal_rules::{renewal_readback, RenewalCommit};

#[test]
fn renewal_readback_keeps_the_empty_list_only_after_acknowledgement() {
    assert_eq!(
        renewal_readback::<u32, _>(RenewalCommit::Unknown, &[], "unconfirmed"),
        Err("unconfirmed")
    );
    assert_eq!(
        renewal_readback::<u32, _>(RenewalCommit::AcknowledgedPartial, &[], "unconfirmed"),
        Ok(())
    );
    assert_eq!(
        renewal_readback(RenewalCommit::Unknown, &[7u32], "unconfirmed"),
        Ok(())
    );
    assert_eq!(
        renewal_readback(RenewalCommit::AcknowledgedPartial, &[7u32], "unconfirmed"),
        Ok(())
    );
}
