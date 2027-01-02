use cma_core_store::delete_publication::retained_checkout_read::*;
use cma_sandbox_domain::agent_transition::AgentRuntimeEffects;

#[test]
fn keyless_checkout_reads_only_an_unopened_lifecycle_journal() {
    let runtime = AgentRuntimeEffects {
        work_receipts: false,
        cleanup_debt: false,
        resolved_skills: false,
        warm_conversation_id: false,
        live_skills: false,
        conversation_id: false,
        runtime_generation: false,
        active_turn: false,
        operation: false,
        queued_messages: false,
        ready_at: false,
    };
    let markers = [false; 10];
    let full = [Some(0usize), Some(0usize)];
    let incomplete = [Some(0usize), None];
    assert_eq!(
        removed_checkout_no_open(true, runtime, None),
        RemovedCheckoutNoOpen::ReadJournal
    );
    assert_eq!(
        removed_checkout_no_open(false, runtime, None),
        RemovedCheckoutNoOpen::Refuse
    );
    assert_eq!(
        removed_checkout_no_open(true, runtime, Some((&markers, &full))),
        RemovedCheckoutNoOpen::Accept
    );
    assert_eq!(
        removed_checkout_no_open(true, runtime, Some((&markers, &incomplete))),
        RemovedCheckoutNoOpen::Refuse
    );
}

#[test]
fn kept_open_preserves_absence_and_the_exact_value() {
    assert_eq!(
        removed_checkout_kept_open(None, &7u8, <u8 as PartialEq>::eq),
        None
    );
    assert_eq!(
        removed_checkout_kept_open(Some(&7u8), &7u8, <u8 as PartialEq>::eq),
        Some(true)
    );
    assert_eq!(
        removed_checkout_kept_open(Some(&8u8), &7u8, <u8 as PartialEq>::eq),
        Some(false)
    );
}

#[test]
fn pending_open_needs_the_exact_computed_digest() {
    assert!(removed_checkout_pending_digest::<()>(
        "original",
        Ok("original")
    ));
    assert!(!removed_checkout_pending_digest::<()>(
        "original",
        Ok("other")
    ));
    assert!(!removed_checkout_pending_digest("original", Err(())));
}
