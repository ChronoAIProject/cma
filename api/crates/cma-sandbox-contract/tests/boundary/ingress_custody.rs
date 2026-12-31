use cma_sandbox_contract::ingress_budget::custody::{release_slot, SharedCustody};
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc, Barrier,
};

#[test]
fn a_custody_slot_releases_the_original_value_once() {
    let mut slot = Some(42u64);
    assert_eq!(release_slot(&mut slot), Some(42));
    assert_eq!(slot, None);
    assert_eq!(release_slot(&mut slot), None);
}

#[test]
fn shared_custody_tracks_allocation_identity_and_keeps_the_original_payload() {
    let owner = SharedCustody::new(String::from("fixture"));
    let clone = owner.clone();
    let equal = SharedCustody::new(String::from("fixture"));
    assert!(SharedCustody::ptr_eq(&owner, &clone));
    assert!(!SharedCustody::ptr_eq(&owner, &equal));
    drop(owner);
    assert_eq!(&*clone, "fixture");
    assert_eq!(format!("{clone:?}"), "\"fixture\"");
}

#[test]
fn racing_final_owners_destroy_the_payload_once() {
    struct CountDrop(Arc<AtomicUsize>);
    impl Drop for CountDrop {
        fn drop(&mut self) {
            self.0.fetch_add(1, Ordering::SeqCst);
        }
    }
    let count = Arc::new(AtomicUsize::new(0));
    let owner = SharedCustody::new(CountDrop(count.clone()));
    let peers = [owner.clone(), owner.clone(), owner.clone(), owner];
    let gate = Arc::new(Barrier::new(peers.len()));
    std::thread::scope(|scope| {
        for peer in peers {
            let gate = gate.clone();
            scope.spawn(move || {
                gate.wait();
                drop(peer);
            });
        }
    });
    assert_eq!(count.load(Ordering::SeqCst), 1);
}
