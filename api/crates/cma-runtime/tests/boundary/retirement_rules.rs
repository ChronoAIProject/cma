use cma_runtime::retirement_rules::*;

#[test]
fn archive_transfer_contract() {
    assert!(transfer_version_allowed(Version::Legacy));
    assert!(transfer_version_allowed(Version::Indexed));
    assert!(!transfer_version_allowed(Version::Collection));
    assert!(!transfer_version_allowed(Version::Bounded));
    let digest = &[b'a'; 64];
    assert!(valid_transfer_proof(digest, digest, digest, 65_536));
    for records in [0, 65_537] {
        assert!(!valid_transfer_proof(digest, digest, digest, records));
    }
    assert!(!valid_transfer_proof(digest, &[b'A'; 64], digest, 1));
    assert!(!valid_transfer_proof(digest, digest, &[b'g'; 64], 1));
}
