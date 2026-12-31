use std::cell::RefCell;

use cma_runtime_wire::home_volume::HomeVolumeMode::{self, *};
use cma_sandbox_adapter::hosted_home::render;

#[test]
fn layout_retains_the_original_mount_locations_and_order() {
    for (mode, expected) in [
        (LegacySnapshot, "/home/fixture"),
        (NativeVctEmptyV1, "/home/fixture"),
        (NativeVctFullHomeV2, "/home"),
    ] {
        let home = (mode, "original-claim");
        let planned = render(
            Some(&home),
            "sandbox",
            "/home/fixture",
            |_, _| Ok::<_, ()>(()),
            |_| Ok("home-identity".into()),
            |home| *home,
        )
        .unwrap()
        .unwrap();
        assert_eq!(planned.identity, "home-identity");
        assert_eq!(planned.claim_name, "original-claim");
        assert_eq!(
            planned
                .mounts
                .map(|mount| (mount.name, mount.mount_path, mount.sub_path)),
            [
                ("cma-home", expected, "home"),
                ("cma-state", "/var/lib/cma-runtime", "state"),
                ("cma-transfer", "/var/lib/cma-transfer", "transfer"),
            ],
        );
    }
}

#[test]
fn render_requires_attachment_validation_before_identity() {
    let calls = RefCell::new(Vec::new());
    let home = NativeVctFullHomeV2;
    for (present, valid, identified, expected) in [
        (false, true, true, [].as_slice()),
        (true, false, true, ["validate"].as_slice()),
        (true, true, false, ["validate", "identity"].as_slice()),
        (
            true,
            true,
            true,
            ["validate", "identity", "storage"].as_slice(),
        ),
    ] {
        calls.borrow_mut().clear();
        let result = render(
            present.then_some(&home),
            "sandbox",
            "/home/fixture",
            |home, sandbox| {
                assert_eq!((*home, sandbox), (NativeVctFullHomeV2, "sandbox"));
                calls.borrow_mut().push("validate");
                valid.then_some(()).ok_or("invalid")
            },
            |home| {
                assert_eq!(*home, NativeVctFullHomeV2);
                calls.borrow_mut().push("identity");
                identified
                    .then(|| "identity".into())
                    .ok_or("missing identity")
            },
            |home: &HomeVolumeMode| {
                calls.borrow_mut().push("storage");
                (*home, "original-claim")
            },
        );
        match (present, valid, identified) {
            (false, _, _) => assert!(result.unwrap().is_none()),
            (true, false, _) => assert_eq!(result.err(), Some("invalid")),
            (true, true, false) => assert_eq!(result.err(), Some("missing identity")),
            (true, true, true) => assert!(result.unwrap().is_some()),
        }
        assert_eq!(calls.borrow().as_slice(), expected);
    }
}
