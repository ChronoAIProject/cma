use cma_sandbox_domain::{
    sandbox_credential_state::*,
    sandbox_credential_validation::{CredentialSource, RecordedCredential},
};

#[test]
fn credential_state_checks_the_original_selected_connection_and_last_debt() {
    let current = RecordedCredential {
        generation: 1,
        provider_key: "current",
        provider_version: 1,
        expiry: "expiry",
        grant_fingerprint: "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
    };
    let reaches = ["calendar", "git"];
    let check = |service, connection, delivered, debts: &[&'static str]| {
        sandbox_credential_state::<(), (), _>(
            CredentialState {
                source: CredentialSource::Managed,
                initial: Some(InitialCredentialScope {
                    service,
                    connection,
                    reaches: &reaches,
                }),
                grants: &[],
                revision: None,
                reserved_generation: 1,
                current: Some(current),
                pending: None,
                delivered,
                debts,
            },
            |key| *key,
        )
    };
    assert!(check("git", "original_id", true, &["older", "oldest"]));
    assert!(!check("ungranted", "original_id", true, &[]));
    assert!(!check("git", "invalid id", true, &[]));
    assert!(!check("git", "original_id", false, &[]));
    assert!(!check("git", "original_id", true, &["old", "current"]));
    assert!(!check("git", "original_id", true, &["old", "\u{2003}"]));
}
