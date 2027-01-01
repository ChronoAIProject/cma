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
    use cma_sandbox_contract::ingress_budget::{
        sizing::shared_owner_bytes, AllocationPlan, ClassBounds, IngressBudget, IngressClass,
        IngressOwnershipPolicy, IngressWorkScope,
    };

    let owner = SharedCustody::new(String::from("fixture"));
    let clone = owner.clone();
    let equal = SharedCustody::new(String::from("fixture"));
    assert!(SharedCustody::ptr_eq(&owner, &clone));
    assert!(!SharedCustody::ptr_eq(&owner, &equal));
    drop(owner);
    assert_eq!(&*clone, "fixture");
    assert_eq!(format!("{clone:?}"), "\"fixture\"");

    let root = IngressBudget::new(32 * 1024);
    let floor = AllocationPlan::checked("fixture floor", &[1024]).unwrap();
    let bounds = ClassBounds::new(root.capacity_bytes(), floor, floor)
        .unwrap()
        .with_attachment_limit(1)
        .unwrap();
    let policy = IngressOwnershipPolicy::new_admitted(root, bounds).unwrap();
    let other_root = IngressBudget::new(bounds.total_bytes());
    let foreign = IngressOwnershipPolicy::new_admitted(other_root, bounds).unwrap();
    let attachment = policy.admit_attachment().unwrap();
    let attached = attachment.policy();
    assert!(policy.shares_root(attached));
    assert!(!policy.shares_root(&foreign));

    let plan = AllocationPlan::checked("fixture payload", &[shared_owner_bytes::<u8>()]).unwrap();
    let scope = IngressWorkScope::new(attached.admit(IngressClass::Data, plan).unwrap());
    let shared = scope.initialize(|| 7u8);
    let separate = attached
        .admit(IngressClass::Data, plan)
        .unwrap()
        .initialize(|| 7u8);
    assert!(shared.ptr_eq(&shared.clone()));
    assert!(!shared.ptr_eq(&separate));
    assert!(shared.belongs_to(&policy));
    assert!(!shared.shares_custody_domain(&policy));
    assert!(scope.belongs_to(&policy));
    assert!(scope.shares_custody_domain(attached));
    assert!(!scope.shares_custody_domain(&foreign));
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
