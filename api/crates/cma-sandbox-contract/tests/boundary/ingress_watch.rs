use cma_sandbox_contract::ingress_budget::{
    failure::AdmissionRefusal,
    watch_layout::{watch_backing_bytes, WatchLayout},
};

#[test]
fn watch_backing_charges_the_complete_layout_and_keeps_refusal_order() {
    let layout = || WatchLayout {
        value_size: 16,
        value_align: 8,
        notify_size: 24,
        notify_align: 8,
        word_size: 8,
        word_align: 8,
        lock_backing: 9 * 64,
        reservation_size: 48,
        reservation_align: 8,
    };
    assert_eq!(watch_backing_bytes(true, layout()), Ok(1056));
    let mut oversized = layout();
    oversized.lock_backing = usize::MAX;
    assert_eq!(
        watch_backing_bytes(false, oversized),
        Err(AdmissionRefusal::InvalidPlan {
            phase: "unsupported watch platform layout",
        }),
    );
    let mut oversized = layout();
    oversized.lock_backing = usize::MAX;
    assert_eq!(
        watch_backing_bytes(true, oversized),
        Err(AdmissionRefusal::InvalidPlan {
            phase: "watch backing storage",
        }),
    );
    let mut maximum = layout();
    maximum.lock_backing += u32::MAX as usize - 1056;
    assert_eq!(watch_backing_bytes(true, maximum), Ok(u32::MAX as usize));
}
