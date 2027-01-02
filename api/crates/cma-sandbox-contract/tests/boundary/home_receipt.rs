use cma_sandbox_contract::home_receipt::{
    assigned_sandbox_name, home_receipt_decision, home_storage_reference_matches, HomeAllocation,
    HomeReceiptIdentity, HomeReceiptRefusal as Refusal, NativeHomeIdentity,
};

fn receipt() -> HomeReceiptIdentity<'static> {
    HomeReceiptIdentity {
        volume_id: "volume",
        request_sha256: "digest",
        storage_reference: "home-sandbox",
        storage_generation: "pvc",
    }
}

fn allocation(native: bool) -> HomeAllocation<'static, u8> {
    HomeAllocation {
        request: 1,
        volume_id: "volume",
        request_sha256: "digest",
        native,
    }
}

fn claim() -> NativeHomeIdentity<'static, u8> {
    NativeHomeIdentity {
        home: 1,
        pvc_uid: "pvc",
        sandbox_name: Some("sandbox"),
    }
}

fn decide(
    receipt: HomeReceiptIdentity<'_>,
    native: bool,
    claim: Option<NativeHomeIdentity<'_, u8>>,
) -> Result<(), Refusal> {
    home_receipt_decision(receipt, allocation(native), claim, |left, right| {
        left == right
    })
}

#[test]
fn a_receipt_names_its_own_volume_and_claim() {
    assert_eq!(decide(receipt(), true, Some(claim())), Ok(()));
    assert_eq!(decide(receipt(), false, None), Ok(()));
    assert_eq!(
        decide(receipt(), true, None),
        Err(Refusal::MissingAuthority)
    );
    assert_eq!(
        decide(receipt(), false, Some(claim())),
        Err(Refusal::LegacyAuthority)
    );
    type Change = fn(&mut HomeReceiptIdentity<'static>);
    let changes: [Change; 4] = [
        |receipt| receipt.volume_id = "other",
        |receipt| receipt.request_sha256 = "other",
        |receipt| receipt.storage_reference = " home-sandbox",
        |receipt| receipt.storage_generation = "",
    ];
    for change in changes {
        let mut changed = receipt();
        change(&mut changed);
        // The volume and digest are refused before a missing claim.
        assert_eq!(decide(changed, true, None), Err(Refusal::Allocation));
    }
}

#[test]
fn a_matching_request_with_another_claim_is_refused() {
    let mut other_volume = claim();
    other_volume.pvc_uid = "other-pvc";
    let mut other_request = claim();
    other_request.home = 2;
    let mut other_sandbox = claim();
    other_sandbox.sandbox_name = Some("another");
    for changed in [other_volume, other_request, other_sandbox] {
        assert_eq!(
            decide(receipt(), true, Some(changed)),
            Err(Refusal::Authority)
        );
    }
    let mut unassigned = claim();
    unassigned.sandbox_name = None;
    assert_eq!(
        decide(receipt(), true, Some(unassigned)),
        Err(Refusal::Unassigned)
    );
    let mut foreign_and_unassigned = claim();
    foreign_and_unassigned.home = 2;
    foreign_and_unassigned.sandbox_name = None;
    assert_eq!(
        decide(receipt(), true, Some(foreign_and_unassigned)),
        Err(Refusal::Authority)
    );
}

#[test]
fn only_a_named_sandbox_is_assigned() {
    assert_eq!(assigned_sandbox_name(None), None);
    assert_eq!(assigned_sandbox_name(Some("sandbox-1")), Some("sandbox-1"));
    for name in ["", "Sandbox", "-sandbox", "sandbox.1"] {
        assert_eq!(assigned_sandbox_name(Some(name)), None);
    }
}

#[test]
fn a_storage_reference_is_the_prefixed_sandbox_name() {
    assert!(home_storage_reference_matches(Some(b"one"), b"home-one"));
    assert!(!home_storage_reference_matches(None, b"home-one"));
    for storage in [&b"home-two"[..], b"home_one", b"home-one1", b"one", b""] {
        assert!(!home_storage_reference_matches(Some(b"one"), storage));
    }
}

#[test]
fn each_receipt_refusal_keeps_its_original_text() {
    use cma_sandbox_contract::home_receipt::home_receipt_refusal_detail;
    for (refusal, expected) in [
        (
            Refusal::Allocation,
            "home storage receipt does not match its allocation",
        ),
        (
            Refusal::MissingAuthority,
            "native home authority is missing",
        ),
        (
            Refusal::Authority,
            "native home authority does not match its allocation",
        ),
        (Refusal::Unassigned, "native home has no assigned Sandbox"),
        (
            Refusal::LegacyAuthority,
            "legacy home cannot change controller ownership mode",
        ),
    ] {
        assert_eq!(home_receipt_refusal_detail(refusal), expected);
    }
}
