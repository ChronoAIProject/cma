use cma_documents::deliverable_integrity::{
    deliverable_bytes_agree, deliverable_length_agrees, deliverable_media_agrees,
    deliverable_metadata_agrees, deliverable_payload_agrees, DeliverableIdentity,
};

#[test]
fn deliverable_metadata_binds_every_field() {
    let expected = DeliverableIdentity {
        name: "result.txt",
        media_type: "text/plain",
        size_bytes: 3,
        sha256: "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
    };
    assert!(deliverable_metadata_agrees(expected, expected));
    for observed in [
        DeliverableIdentity {
            name: "other.txt",
            ..expected
        },
        DeliverableIdentity {
            media_type: "application/pdf",
            ..expected
        },
        DeliverableIdentity {
            size_bytes: 2,
            ..expected
        },
        DeliverableIdentity {
            sha256: "cb8379ac2098aa165029e3938a51da0bcecfc008fd6795f401178647f96c5b34",
            ..expected
        },
    ] {
        assert!(!deliverable_metadata_agrees(expected, observed));
    }
}

#[test]
fn deliverable_payload_binds_length_and_digest() {
    assert!(deliverable_length_agrees(0, 0));
    assert!(deliverable_length_agrees(3, 3));
    assert!(!deliverable_length_agrees(3, 2));
    assert!(!deliverable_length_agrees(3, 4));
    let sha256 = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
    assert!(deliverable_payload_agrees(sha256, sha256));
    assert!(!deliverable_payload_agrees(sha256, &sha256.to_uppercase()));
}

#[test]
fn deliverable_download_hashes_only_after_the_exact_length() {
    use sha2::{Digest, Sha256};

    let recorded = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
    assert!(!deliverable_bytes_agree(4, recorded, b"abc", |_| {
        panic!("a wrong length must refuse before hashing, even when the digest would agree")
    }));

    for (bytes, accepted) in [(b"abc", true), (b"abd", false)] {
        let mut hashed = false;
        let result = deliverable_bytes_agree(3, recorded, bytes, |supplied| {
            assert_eq!(supplied, bytes);
            hashed = true;
            format!("{:x}", Sha256::digest(supplied))
        });
        assert!(hashed);
        assert_eq!(result, accepted);
    }
}

#[test]
fn deliverable_live_media_allows_the_legacy_opaque_declaration() {
    assert!(deliverable_media_agrees(
        "application/octet-stream",
        "application/pdf"
    ));
    assert!(deliverable_media_agrees("text/plain", "text/plain"));
    assert!(!deliverable_media_agrees(
        "text/plain",
        "application/octet-stream"
    ));
    assert!(!deliverable_media_agrees("text/plain", "application/pdf"));
}
