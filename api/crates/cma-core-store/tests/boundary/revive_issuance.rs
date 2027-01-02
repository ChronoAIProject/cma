use cma_core_store::retained_provider_readback::revive_issuance_rules::*;
use cma_sandbox_domain::{lease::MajorOpKind, OpExecPhase};

#[test]
fn a_revive_reads_a_key_only_for_its_accepted_issuance() {
    use ReviveIssuanceAction::{Conflict, NoDispatch, ReadCredential, Unknown};
    assert_eq!(issued_row(Some(3), "missing"), Ok(3));
    assert_eq!(issued_row(None::<u8>, "missing"), Err("missing"));
    assert_eq!(after_revive_issuance(None, false, None), NoDispatch);
    assert_eq!(after_revive_issuance(None, true, Some(0)), NoDispatch);
    assert_eq!(after_revive_issuance(None, true, Some(-1)), Conflict);
    assert_eq!(after_revive_issuance(None, true, Some(1)), Conflict);
    assert_eq!(after_revive_issuance(None, true, None), Conflict);
    let provider = String::from("provider");
    let request = String::from("request");
    let mint = StoredReviveMint {
        sandboxes: ("sandbox", "sandbox"),
        owners: ("owner", "owner"),
        generations: (2, 2),
        operations: ("operation", "operation"),
        fences: (1, 1),
        request: Some((&provider, &request)),
        accepted: true,
    };
    let read = |mint| after_revive_issuance(Some(mint), true, Some(1));
    assert_eq!(
        read(mint),
        ReadCredential {
            provider_identity: &provider
        }
    );
    assert_eq!(
        read(StoredReviveMint {
            accepted: false,
            ..mint
        }),
        Unknown {
            operation: "operation",
            provider_identity: &provider,
            request_digest: &request,
        }
    );
    assert_eq!(
        read(StoredReviveMint {
            generations: (1, 2),
            operations: ("older", "operation"),
            ..mint
        }),
        NoDispatch
    );
    for conflict in [
        StoredReviveMint {
            owners: ("foreign", "owner"),
            generations: (1, 2),
            ..mint
        },
        StoredReviveMint {
            sandboxes: ("foreign", "sandbox"),
            ..mint
        },
        StoredReviveMint {
            fences: (4, 1),
            ..mint
        },
        StoredReviveMint {
            operations: ("foreign", "operation"),
            ..mint
        },
        StoredReviveMint {
            request: None,
            ..mint
        },
        StoredReviveMint {
            generations: (3, 2),
            ..mint
        },
    ] {
        assert_eq!(read(conflict), Conflict);
    }
}

#[test]
fn a_revive_checks_every_stored_source_field() {
    use IssuedCredentialSource::{Binding, Managed, ManagedConnection, Provided};
    use IssuedRepositoryAccess::{PrivateRead, PublicWrite};
    let connected = |service, connection, access, repository| ManagedConnection {
        service,
        connection,
        access,
        repository,
    };
    let own = connected("forge", "original", PublicWrite, "account/repo");
    let check = |sources| {
        sealed_mint_custody(
            ("sandbox", "sandbox"),
            ("owner", "owner"),
            (2, 2),
            sources,
            true,
        )
    };
    assert!(check((own, own)));
    for foreign in [
        connected("other", "original", PublicWrite, "account/repo"),
        connected("forge", "other", PublicWrite, "account/repo"),
        connected("forge", "original", PrivateRead, "account/repo"),
        connected("forge", "original", PublicWrite, "account/other"),
        Managed,
    ] {
        assert!(!check((own, foreign)));
    }
    assert!(check((Provided("owner-key"), Provided("owner-key"))));
    assert!(!check((Provided("owner-key"), Provided("other-key"))));
    let binding = |id, tool_endpoint| Binding { id, tool_endpoint };
    let own = binding("binding", Some("https://auth.example"));
    assert!(check((own, own)));
    assert!(!check((
        own,
        binding("other", Some("https://auth.example"))
    )));
    assert!(!check((
        own,
        binding("binding", Some("https://other.example"))
    )));
    assert!(!check((own, binding("binding", None))));
}

#[test]
fn only_the_rollback_of_a_revive_reads_its_credential() {
    const REVIVE: RolledBackRevive<'static> = RolledBackRevive {
        kind: MajorOpKind::ReviveSandbox,
        phase: OpExecPhase::FencingRollback,
        sandboxes: ("sbx_one", "sbx_one"),
        generations: (1, 2),
        source: IssuedCredentialSource::Managed,
    };
    assert!(rollback_reads_mint(REVIVE));
    assert!(rollback_reads_mint(RolledBackRevive {
        source: IssuedCredentialSource::ManagedConnection {
            service: "source-control",
            connection: "connection",
            access: IssuedRepositoryAccess::PrivateRead,
            repository: "owner/project",
        },
        ..REVIVE
    }));
    assert!(rollback_reads_mint(RolledBackRevive {
        generations: (u64::MAX - 1, u64::MAX),
        ..REVIVE
    }));
    let changes: [fn(&mut RolledBackRevive<'_>); 8] = [
        |revive| revive.kind = MajorOpKind::ProvisionSandbox,
        |revive| revive.phase = OpExecPhase::Executing,
        |revive| revive.sandboxes.0 = "sbx_two",
        |revive| revive.generations.1 = 3,
        |revive| revive.generations.1 = 1,
        |revive| revive.generations = (u64::MAX, 0),
        |revive| revive.source = IssuedCredentialSource::Provided("provided"),
        |revive| {
            revive.source = IssuedCredentialSource::Binding {
                id: "binding",
                tool_endpoint: None,
            }
        },
    ];
    for (place, change) in changes.into_iter().enumerate() {
        let mut revive = REVIVE;
        change(&mut revive);
        assert!(!rollback_reads_mint(revive), "{place}");
    }
}
