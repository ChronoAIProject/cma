use cma_sandbox_adapter::hosted_acp_mutex_policy::*;

#[test]
fn mutex_backing_preserves_legacy_unsupported_and_zero_byte_reserve() {
    use MutexBackingRoute::*;
    assert_eq!(mutex_backing_route(false,None),Legacy);
    assert_eq!(mutex_backing_route(false,Some(64)),Legacy);
    assert_eq!(mutex_backing_route(true,None),Unsupported);
    assert_eq!(mutex_backing_route(true,Some(0)),Reserve(0));
    assert_eq!(mutex_backing_route(true,Some(64)),Reserve(64));
    assert!(mutex_backing_initialize(true));
    assert!(!mutex_backing_initialize(false));
}

#[test]
fn actual_mutex_keeps_backing_through_drop() {
    use cma_sandbox_adapter::hosted_acp_mutex::{BridgeMutex, MutexBackingAdmission};
    use std::sync::{Arc,atomic::{AtomicUsize,Ordering}};
    struct Backing(Arc<AtomicUsize>);
    impl Drop for Backing {
        fn drop(&mut self) { self.0.fetch_sub(1,Ordering::SeqCst); }
    }
    impl MutexBackingAdmission for Backing {
        type Policy = Arc<AtomicUsize>;
        type Error = ();
        fn platform_bytes() -> Option<usize> {
            if cfg!(target_vendor = "apple") {
                Some(size_of::<libc::pthread_mutex_t>())
            } else if cfg!(target_os = "linux") {
                Some(0)
            } else {
                None
            }
        }
        fn reserve_backing(policy: &Self::Policy, _: usize) -> Result<Self,()> {
            policy.fetch_add(1,Ordering::SeqCst);
            Ok(Self(policy.clone()))
        }
        fn unsupported_layout() -> () {}
    }
    let policy = Arc::new(AtomicUsize::new(0));
    let legacy = BridgeMutex::<_,Backing>::new(7,None).unwrap();
    assert_eq!(*legacy.try_lock().unwrap(),7);
    assert_eq!(policy.load(Ordering::SeqCst),0);
    let admitted = BridgeMutex::<_,Backing>::new(8,Some(&policy));
    if cfg!(any(target_os="linux",target_vendor="apple")) {
        let admitted = admitted.unwrap();
        assert_eq!(*admitted.try_lock().unwrap(),8);
        assert_eq!(policy.load(Ordering::SeqCst),1);
        drop(admitted);
        assert_eq!(policy.load(Ordering::SeqCst),0);
    } else {
        assert!(admitted.is_err());
    }
}
