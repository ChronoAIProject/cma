use cma_sandbox_adapter::hydration_policy::hydration_publication_allowed;
use cma_sandbox_adapter::runtime_status_policy::AdoptedRuntimeFields;
use cma_sandbox_contract::native_authority::ClaimField::{Count, Present, Text};

#[test]
fn publication_requires_exact_replay_or_successor() {
    let current = AdoptedRuntimeFields {
        own_credential: false,
        home_directory: "/home/fixture",
        sandbox: "sandbox",
        generation: 7,
        image: "last-image",
        spec: "last-spec",
        contract: "last-contract",
    };
    let home = [Present, Count(2), Text("native-claim"), Text("first-disk")];
    let replaced = [
        Present,
        Count(2),
        Text("native-claim"),
        Text("another-disk"),
    ];
    assert!(hydration_publication_allowed((current, &home), None));
    assert!(hydration_publication_allowed(
        (current, &home),
        Some((current, &home))
    ));
    assert!(!hydration_publication_allowed(
        (current, &replaced),
        Some((current, &home))
    ));

    let same_generation_new_image = AdoptedRuntimeFields {
        image: "new-image",
        ..current
    };
    assert!(!hydration_publication_allowed(
        (same_generation_new_image, &home),
        Some((current, &home))
    ));
    let successor = AdoptedRuntimeFields {
        generation: 8,
        image: "new-image",
        spec: "new-spec",
        contract: "new-contract",
        ..current
    };
    assert!(hydration_publication_allowed(
        (successor, &home),
        Some((current, &home))
    ));
    assert!(!hydration_publication_allowed(
        (successor, &replaced),
        Some((current, &home))
    ));
    for changed in [
        AdoptedRuntimeFields {
            sandbox: "foreign",
            ..successor
        },
        AdoptedRuntimeFields {
            home_directory: "/home/another",
            ..successor
        },
        AdoptedRuntimeFields {
            own_credential: true,
            ..successor
        },
        AdoptedRuntimeFields {
            generation: 6,
            ..successor
        },
    ] {
        assert!(!hydration_publication_allowed(
            (changed, &home),
            Some((current, &home))
        ));
    }
}

#[test]
fn publications_retain_live_fences_only() {
    use cma_sandbox_adapter::hydration_policy::keep_publication_fence;

    assert!(!keep_publication_fence(0));
    assert!(keep_publication_fence(1));
    assert!(keep_publication_fence(usize::MAX));
}

#[tokio::test]
async fn provider_publishes_under_the_original_state_lock() {
    use std::{
        collections::BTreeMap,
        sync::{
            atomic::{AtomicBool, Ordering},
            Arc,
        },
    };

    use cma_runtime_wire::runtime::RuntimeHandle;
    use cma_sandbox_adapter::hosted_context::{publish_runtime_hydration, RuntimePublications};
    use tokio::sync::Mutex;

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    struct State {
        generation: u64,
        home: &'static str,
    }

    fn fields(
        state: &State,
    ) -> (
        AdoptedRuntimeFields<'_>,
        Vec<cma_sandbox_contract::native_authority::ClaimField<'_>>,
    ) {
        (
            AdoptedRuntimeFields {
                own_credential: false,
                home_directory: "/home/fixture",
                sandbox: "sandbox",
                generation: state.generation,
                image: "image",
                spec: "spec",
                contract: "contract",
            },
            vec![Text(state.home)],
        )
    }

    let original = State {
        generation: 7,
        home: "claim-a",
    };
    let successor = State {
        generation: 8,
        ..original
    };
    let changed_home = State {
        home: "claim-b",
        ..successor
    };
    let handle = RuntimeHandle::new("runtime");
    let stale_handle = RuntimeHandle::new("idle");
    let states = Mutex::new(BTreeMap::from([(handle.clone(), original)]));
    let fences = RuntimePublications::default();
    let stale_fence = Arc::new(Mutex::new(()));
    fences
        .lock()
        .unwrap()
        .insert(stale_handle.clone(), Arc::downgrade(&stale_fence));
    drop(stale_fence);

    for (next, accept, expected) in [
        (changed_home, true, Err("superseded")),
        (successor, false, Err("provider refused")),
        (successor, true, Ok(())),
        (successor, true, Ok(())),
    ] {
        let prior = states.lock().await[&handle];
        let reached_authority = AtomicBool::new(false);
        let authority = (&states, &reached_authority, accept);
        assert_eq!(
            publish_runtime_hydration(
                &handle,
                &fences,
                &states,
                &authority,
                async {
                    let fences = fences.lock().unwrap();
                    assert!(!fences.contains_key(&stale_handle));
                    let held = fences[&handle].upgrade().unwrap();
                    assert!(held.try_lock().is_err());
                    assert!(states.try_lock().is_ok());
                    Ok(next)
                },
                |observed| Ok(*observed),
                fields,
                |(states, reached_authority, accept), _, write| {
                    Box::pin(async move {
                        assert!(states.try_lock().is_err());
                        reached_authority.store(true, Ordering::Relaxed);
                        if !*accept {
                            return Err("provider refused");
                        }
                        write();
                        assert!(states.try_lock().is_err());
                        Ok(())
                    })
                },
                || "superseded",
            )
            .await,
            expected,
        );
        assert_eq!(
            reached_authority.load(Ordering::Relaxed),
            expected != Err("superseded"),
        );
        assert_eq!(
            states.lock().await[&handle],
            if expected.is_ok() { next } else { prior }
        );
    }
}
