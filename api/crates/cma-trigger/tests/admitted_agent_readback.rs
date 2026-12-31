use cma_trigger::admitted_agent_readback_rules::*;

#[test]
fn admitted_agent_readback_requires_exact_receipt_and_hierarchy() {
    let expected = || AdmissionKeyIdentity {
        id: "receipt",
        owner: "owner",
        key: "key",
    };
    let fingerprint = [b'a'; 64];
    let uppercase = [b'A'; 64];
    for (id, owner, key, bytes, accepted) in [
        (
            Some("receipt"),
            Some("owner"),
            Some("key"),
            &fingerprint[..],
            true,
        ),
        (
            Some("other"),
            Some("owner"),
            Some("key"),
            &fingerprint[..],
            false,
        ),
        (
            Some("receipt"),
            Some("other"),
            Some("key"),
            &fingerprint[..],
            false,
        ),
        (
            Some("receipt"),
            Some("owner"),
            None,
            &fingerprint[..],
            false,
        ),
        (
            Some("receipt"),
            Some("owner"),
            Some("key"),
            &fingerprint[..63],
            false,
        ),
        (
            Some("receipt"),
            Some("owner"),
            Some("key"),
            &uppercase[..],
            false,
        ),
    ] {
        assert_eq!(
            admitted_agent_receipt(
                expected(),
                StoredAdmissionKeyIdentity {
                    id,
                    owner,
                    key,
                    fingerprint: bytes
                },
            ),
            accepted,
        );
    }
    use AdmissionAgentOrigin::*;
    for (origin, retained, accepted) in [
        (Manual, Manual, true),
        (Manual, WorkspaceProfile(1), false),
        (Lifecycle("one"), Lifecycle("two"), false),
        (WorkspaceProfile(1), WorkspaceProfile(1), true),
        (WorkspaceProfile(1), WorkspaceProfile(2), false),
        (Trigger("a", "b"), Trigger("a", "b"), true),
        (Trigger("a", "b"), Trigger("a", "c"), false),
        (Trigger("a", "b"), Trigger("z", "b"), false),
    ] {
        assert_eq!(
            admitted_agent_lineage(
                AdmissionAgentParent {
                    owner: "owner",
                    sandbox: Some("sandbox"),
                    workspace: Some("workspace")
                },
                AdmissionAgentIdentity {
                    id: "agent",
                    owner: "owner",
                    sandbox: "sandbox",
                    workspace: "workspace",
                    key: "key",
                    origin: retained
                },
                None,
                origin,
                "key",
            ),
            accepted
        );
    }

    let agent = || AdmissionAgentIdentity {
        id: "agent",
        owner: "owner",
        sandbox: "sandbox",
        workspace: "workspace",
        key: "key",
        origin: Manual,
    };
    for (owner, sandbox, workspace, receipt, origin, key, expected) in [
        (
            "owner",
            Some("sandbox"),
            Some("workspace"),
            None,
            Manual,
            "key",
            true,
        ),
        (
            "other",
            Some("sandbox"),
            Some("workspace"),
            None,
            Manual,
            "key",
            false,
        ),
        (
            "owner",
            Some("other"),
            Some("workspace"),
            None,
            Manual,
            "key",
            false,
        ),
        ("owner", Some("sandbox"), None, None, Manual, "key", false),
        (
            "owner",
            Some("sandbox"),
            Some("workspace"),
            None,
            Manual,
            "other",
            false,
        ),
        (
            "owner",
            Some("sandbox"),
            Some("workspace"),
            Some((Some("agent"), None)),
            Manual,
            "key",
            false,
        ),
        (
            "owner",
            Some("sandbox"),
            Some("workspace"),
            Some((Some("agent"), Some("sandbox"))),
            WorkspaceProfile(1),
            "other",
            true,
        ),
    ] {
        assert_eq!(
            admitted_agent_lineage(
                AdmissionAgentParent {
                    owner,
                    sandbox,
                    workspace
                },
                agent(),
                receipt.map(|(agent, sandbox)| AdmissionAgentReceipt { agent, sandbox }),
                origin,
                key,
            ),
            expected,
        );
    }
    assert_eq!(
        require_admitted_agent(true, None::<u64>, "missing"),
        Err("missing")
    );
    assert_eq!(
        require_admitted_agent(false, None::<u64>, "missing"),
        Ok(None)
    );
    assert_eq!(
        require_admitted_agent(true, Some(12), "missing"),
        Ok(Some(12))
    );
}
