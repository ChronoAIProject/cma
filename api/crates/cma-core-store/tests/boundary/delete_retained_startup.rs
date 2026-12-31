use cma_core_store::delete_publication::{
    retained_startup::offline_startup_provenance_matches, PurgeProvenance,
};

#[test]
fn offline_startup_requires_the_original_binding() {
    let saved = PurgeProvenance {
        origin_fence: 1,
        workspace: Some("workspace"),
        sandbox: "sandbox",
        generation: 1,
        boot: "boot",
        home: "retained-home",
    };
    assert!(offline_startup_provenance_matches(
        saved,
        "sandbox",
        "workspace",
        "retained-home"
    ));
    for changed in [
        PurgeProvenance {
            origin_fence: 0,
            ..saved
        },
        PurgeProvenance {
            origin_fence: 2,
            ..saved
        },
        PurgeProvenance {
            sandbox: "foreign",
            ..saved
        },
        PurgeProvenance {
            generation: 0,
            ..saved
        },
        PurgeProvenance { boot: "", ..saved },
        PurgeProvenance {
            home: "foreign-home",
            ..saved
        },
        PurgeProvenance {
            workspace: Some("foreign"),
            ..saved
        },
        PurgeProvenance {
            workspace: None,
            ..saved
        },
    ] {
        assert!(!offline_startup_provenance_matches(
            changed,
            "sandbox",
            "workspace",
            "retained-home"
        ));
    }
    let later_generation = PurgeProvenance {
        generation: u64::MAX,
        ..saved
    };
    assert!(offline_startup_provenance_matches(
        later_generation,
        "sandbox",
        "workspace",
        "retained-home"
    ));
}
