use cma_sandbox_adapter::hosted_acp_shared_policy::*;

#[test]
fn owner_identity_and_requested_bytes_preserve_variant() {
    for admitted in [false,true] {
        for observed in [None,Some(false),Some(true)] {
            assert_eq!(shared_owner_belongs(admitted,observed),admitted && observed==Some(true));
            for other in [false,true] {
                assert_eq!(shared_owner_same(admitted,other,observed),admitted==other && observed==Some(true));
            }
        }
        assert_eq!(shared_owner_bytes(admitted,512),if admitted {512} else {0});
    }
}

#[test]
fn actual_shared_owner_routes_and_preserves_reference_identity() {
    use cma_sandbox_adapter::hosted_acp_shared::{Shared,SharedAdmission};
    use std::sync::Arc;

    #[derive(Clone)]
    struct Owner { value: Arc<u32>, policy: u8 }
    impl std::ops::Deref for Owner {
        type Target = u32;
        fn deref(&self) -> &u32 { &self.value }
    }
    impl SharedAdmission<u32> for Owner {
        type Policy = u8;
        type Error = ();
        fn reserve_shared(value: u32, policy: &u8, _: &'static str) -> Result<Self,()> {
            Ok(Self { value: Arc::new(value), policy: *policy })
        }
        fn belongs_to_policy(&self, policy: &u8) -> bool { self.policy == *policy }
        fn same_owner(&self, other: &Self) -> bool { Arc::ptr_eq(&self.value,&other.value) }
        fn admitted_bytes(&self) -> usize { 64 }
    }

    let legacy = Shared::<u32,Owner>::new(7,None,"fixture").unwrap();
    let admitted = Shared::<u32,Owner>::new(7,Some(&1),"fixture").unwrap();
    assert_eq!(*legacy,7);
    assert_eq!(*admitted,7);
    #[cfg(feature = "test-support")]
    {
        assert_eq!(legacy.requested_bytes(),0);
        assert_eq!(admitted.requested_bytes(),64);
    }
    assert!(!legacy.belongs_to(&1));
    assert!(admitted.belongs_to(&1));
    assert!(!admitted.belongs_to(&2));
    assert!(legacy.ptr_eq(&legacy.clone()));
    assert!(admitted.ptr_eq(&admitted.clone()));
    assert!(!legacy.ptr_eq(&admitted));
    assert!(!admitted.ptr_eq(&Shared::new(7,Some(&1),"other").unwrap()));
}
