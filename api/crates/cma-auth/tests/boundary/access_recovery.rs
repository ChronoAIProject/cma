use cma_auth::retirement_custody::Local;
use cma_auth::{access_retirement::*, person_access::StoredAccess};
use Action::*;

#[test]
fn each_condition_is_required_even_with_a_live_claim() {
    let expected = Scope {
        owner: "owner",
        sandbox: "box",
        issuer: "issuer",
    };
    let access = Some(StoredAccess::Absent);
    for retiring in [false, true] {
        for owns_work in [false, true] {
            for managed in [false, true] {
                let recovery = Recovery {
                    retiring,
                    owns_work,
                    managed,
                };
                let allowed = retiring && owns_work && managed;
                let location = retirement(Observation::Locate {
                    id: "key",
                    local: Local {
                        current: None,
                        pending: None,
                        debt: &[],
                    },
                    recovery,
                });
                assert_eq!(
                    location,
                    if allowed {
                        InspectCustody
                    } else {
                        Located {
                            displaced: false,
                            named: false,
                        }
                    }
                );
                let sealed = retirement(Observation::Debt {
                    owner: OwnerAttempt::Hold {
                        reauthorization: true,
                    },
                    expected,
                    actual: expected,
                    recovery,
                    id: "key",
                    access,
                    claim: true,
                });
                assert_eq!(sealed, if allowed { EndKey } else { Keep });
                for displaced in [false, true] {
                    let action = retirement(Observation::Managed {
                        owner: OwnerAttempt::Managed {
                            approval_needed: true,
                        },
                        expected,
                        issuance: Some(Some(expected)),
                        recovery,
                        displaced,
                        named: true,
                        access,
                        claim: true,
                    });
                    assert_eq!(
                        action,
                        if allowed || (managed && displaced) {
                            EndKey
                        } else {
                            Keep
                        }
                    );
                }
            }
        }
    }
}

#[test]
fn the_first_decisive_custody_row_wins() {
    use cma_auth::retirement_custody::{custody, Custody::*, Inventory, Material, Row};
    let empty = Local {
        current: None,
        pending: None,
        debt: &[],
    };
    let row = Row {
        owner: "owner",
        sandbox: "box",
        id: "key",
    };
    let good = Material {
        row,
        same_source: true,
        matches_source: Some(true),
    };
    let other = Row { id: "other", ..row };
    let miss = Material { row: other, ..good };
    let foreign = Row {
        owner: "foreign",
        ..row
    };
    let elsewhere = Row {
        sandbox: "elsewhere",
        ..row
    };
    let bad = Material {
        row: foreign,
        ..good
    };
    let tail = [bad];
    let loaded = Inventory {
        owner: "owner",
        sandbox: "box",
        materials: &tail,
        revocations: None,
    };
    for local in [
        Local {
            current: Some("key"),
            ..empty
        },
        Local {
            pending: Some("key"),
            ..empty
        },
        Local {
            current: Some("key"),
            debt: &["key"],
            ..empty
        },
        Local {
            pending: Some("key"),
            debt: &["key"],
            ..empty
        },
    ] {
        assert_eq!(custody("key", local, None), Named);
        assert_eq!(custody("key", local, Some(loaded)), Named);
    }
    let former = Local {
        current: Some("other"),
        debt: &["other", "key"],
        ..empty
    };
    assert_eq!(custody("key", former, Some(loaded)), Displaced);
    assert_eq!(custody("key", empty, None), ReadMaterials);

    fn search(
        materials: &[Material<'_>],
        revocations: Option<&[Row<'_>]>,
    ) -> cma_auth::retirement_custody::Custody {
        custody(
            "key",
            Local {
                current: Some("other"),
                pending: None,
                debt: &["other"],
            },
            Some(Inventory {
                owner: "owner",
                sandbox: "box",
                materials,
                revocations,
            }),
        )
    }
    assert_eq!(search(&[], None), ReadRevocations);
    assert_eq!(search(&[], Some(&[])), Missing);
    assert_eq!(search(&[miss], Some(&[other])), Missing);
    assert_eq!(search(&[miss, good], None), Named);
    for invalid in [
        bad,
        Material {
            row: elsewhere,
            ..good
        },
        Material {
            same_source: false,
            ..good
        },
        Material {
            matches_source: Some(false),
            ..good
        },
        Material {
            row: Row {
                owner: "foreign",
                ..other
            },
            ..good
        },
    ] {
        assert_eq!(search(&[invalid, good], Some(&[row])), BadMaterial);
        assert_eq!(search(&[miss, invalid, good], None), BadMaterial);
        assert_eq!(search(&[good, invalid], Some(&[foreign])), Named);
    }
    for invalid in [
        foreign,
        elsewhere,
        Row {
            owner: "foreign",
            ..other
        },
    ] {
        assert_eq!(search(&[miss], Some(&[invalid, row])), BadRevocation);
        assert_eq!(search(&[miss], Some(&[other, row, invalid])), Named);
    }
}

#[test]
fn only_the_next_in_scope_row_can_request_source_validation() {
    use cma_auth::retirement_custody::{custody, Custody::*, Inventory, Material, Row};
    fn step(materials: &[Material<'_>]) -> cma_auth::retirement_custody::Custody {
        custody(
            "key",
            Local {
                current: None,
                pending: None,
                debt: &[],
            },
            Some(Inventory {
                owner: "owner",
                sandbox: "box",
                materials,
                revocations: None,
            }),
        )
    }
    let row = Row {
        owner: "owner",
        sandbox: "box",
        id: "key",
    };
    let hit = Material {
        row,
        same_source: true,
        matches_source: None,
    };
    let miss = Material {
        row: Row { id: "other", ..row },
        ..hit
    };
    let foreign = Material {
        row: Row {
            owner: "foreign",
            ..row
        },
        ..hit
    };
    let elsewhere = Material {
        row: Row {
            sandbox: "other",
            ..row
        },
        ..hit
    };
    let changed = Material {
        same_source: false,
        ..hit
    };
    for bad in [foreign, elsewhere, changed] {
        assert_eq!(step(&[bad, hit]), BadMaterial);
        let mut first = [hit, bad, miss];
        assert_eq!(step(&first), CheckSource(0));
        first[0].matches_source = Some(true);
        assert_eq!(step(&first), Named);
        first[0].matches_source = Some(false);
        assert_eq!(step(&first), BadMaterial);
        assert_eq!(
            step(&[
                Material {
                    matches_source: Some(true),
                    ..miss
                },
                bad
            ]),
            BadMaterial
        );
    }
    let mut last = [miss, miss, hit];
    for index in 0..last.len() {
        assert_eq!(step(&last), CheckSource(index));
        last[index].matches_source = Some(true);
    }
    assert_eq!(step(&last), Named);
    assert_eq!(step(&last[..2]), ReadRevocations);
}

#[test]
fn issuance_seal_checks_every_byte_and_only_parses_the_suffix() {
    use cma_auth::retirement_custody::{issuance_digest, issuance_mint_id};
    for n in [0, 63, 64, 65] {
        let value = vec![b'0'; n];
        assert_eq!(issuance_digest(&value), n == 64);
        assert_eq!(issuance_mint_id(&value, |_| panic!("no prefix")), n == 64);
    }
    for index in 0..64 {
        for byte in u8::MIN..=u8::MAX {
            let mut bytes = [b'0'; 64];
            bytes[index] = byte;
            let ok = byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase();
            assert_eq!(issuance_digest(&bytes), ok);
            assert_eq!(issuance_mint_id(&bytes, |_| panic!("no prefix")), ok);
        }
    }
    for suffix in [b"".as_slice(), b"id", b"mint_id", b"\xff"] {
        let value = [b"mint_".as_slice(), suffix].concat();
        for observed in [false, true] {
            let mut called = false;
            let accepted = issuance_mint_id(&value, |input| {
                called = true;
                assert_eq!(input, suffix);
                observed
            });
            assert!(called);
            assert_eq!(accepted, observed);
        }
    }
    for wrong in [b"Mint_id".as_slice(), b"mint-id", b"mint", b" mint_id"] {
        assert!(!issuance_mint_id(wrong, |_| panic!("wrong prefix")));
    }
}

#[test]
fn source_validation_requests_only_the_next_comparison() {
    use cma_auth::retirement_custody::{material_matches, MaterialKind::*, SourceCheck::*};
    for kind in [Managed, ManagedConnection, Binding, Provided] {
        for accepts in [false, true] {
            for route in [false, true] {
                for valid in [None, Some(false), Some(true)] {
                    for digest in [None, Some(false), Some(true)] {
                        let managed = matches!(kind, Managed | ManagedConnection);
                        let expected = match (accepts, route, managed, valid, digest) {
                            (false, ..) | (_, true, false, ..) => Reject,
                            (_, true, _, None, _) => CheckRoute,
                            (_, true, _, Some(false), _) => Reject,
                            (_, _, true, ..) => Accept,
                            (_, _, _, _, Some(ok)) => {
                                if ok {
                                    Accept
                                } else {
                                    Reject
                                }
                            }
                            _ if kind == Binding => CompareProviderId,
                            _ => CompareSuppliedDigest,
                        };
                        assert_eq!(
                            material_matches(accepts.then_some(kind), route, valid, digest),
                            expected
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn authority_checks_every_source_before_reading_material() {
    use cma_auth::retirement_custody::{
        material_authority, material_matches, MaterialKind, MaterialSource, SourceCheck,
    };
    let hash = [b'f'; 64];
    let id = [b"provided-".as_slice(), &hash].concat();
    for version in [0, 1, 2] {
        for expiry in ["", "present"] {
            for valid_id in [false, true] {
                for (endpoint, usable) in [
                    (None, true),
                    (Some((0, false, false)), false),
                    (Some((1, false, false)), true),
                    (Some((4096, false, false)), true),
                    (Some((4097, false, false)), false),
                    (Some((12, true, false)), false),
                    (Some((12, false, true)), false),
                    (Some((12, true, true)), false),
                ] {
                    let valid = version == 1 && expiry.is_empty();
                    for (source, expected) in [
                        (
                            MaterialSource::Managed,
                            (!expiry.is_empty()).then_some(MaterialKind::Managed),
                        ),
                        (
                            MaterialSource::ManagedConnection,
                            (!expiry.is_empty()).then_some(MaterialKind::ManagedConnection),
                        ),
                        (
                            MaterialSource::Binding { valid_id, endpoint },
                            (valid && valid_id && usable).then_some(MaterialKind::Binding),
                        ),
                        (
                            MaterialSource::Provided(&hash),
                            valid.then_some(MaterialKind::Provided),
                        ),
                        (MaterialSource::Provided(&[b'a'; 64]), None),
                    ] {
                        let kind = material_authority(source, &id, version, expiry);
                        assert_eq!(kind, expected);
                        if kind.is_none() {
                            assert_eq!(
                                material_matches(kind, false, None, None),
                                SourceCheck::Reject
                            );
                            assert_eq!(
                                material_matches(kind, true, Some(true), Some(true)),
                                SourceCheck::Reject
                            );
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn foreign_rows_stop_before_source_or_route() {
    use cma_auth::retirement_custody::{owned_material, Ownership::*};
    let owner = ("owner", "box");
    for actual in [owner, ("foreign", "box"), ("owner", "other")] {
        let step = |same, source, link| owned_material(actual, owner, same, source, link);
        if actual != owner {
            assert_eq!(step(None, None, None), Refuse);
            assert_eq!(step(Some(true), Some(true), Some(true)), Refuse);
            continue;
        }
        assert_eq!(step(None, None, None), CompareSources);
        assert_eq!(step(Some(false), None, None), Refuse);
        assert_eq!(step(Some(true), None, None), CheckSource);
        assert_eq!(step(Some(true), Some(false), None), Refuse);
        assert_eq!(step(Some(true), Some(true), None), CheckConnection);
        assert_eq!(step(Some(true), Some(true), Some(false)), Refuse);
        assert_eq!(step(Some(true), Some(true), Some(true)), Accept);
    }
}

#[test]
fn selection_and_repository_must_both_match() {
    use cma_auth::retirement_custody::{connection_matches, Connection, RepositoryAccess::*};
    let repos = [
        None,
        Some(("a", Public)),
        Some(("a", Private)),
        Some(("b", Public)),
    ];
    for selected in [
        None,
        Some(("git", "x")),
        Some(("model", "x")),
        Some(("git", "y")),
    ] {
        for route_id in [None, Some("x"), Some("y")] {
            for required in repos {
                for attached in repos {
                    let facts = Connection {
                        github: "git",
                        selected,
                        route_id,
                        required,
                        attached,
                    };
                    let pair = route_id.is_some_and(|id| selected == Some(("git", id)));
                    let empty = selected.is_none() && route_id.is_none();
                    assert_eq!(connection_matches(facts, None), (!pair).then_some(empty));
                    for valid in [false, true] {
                        assert_eq!(
                            connection_matches(facts, Some(valid)),
                            Some(empty || pair && valid && required == attached)
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn reference_and_revival_share_the_floor() {
    use cma_auth::retirement_custody::{
        generation_floor, issuance_reference, revival, Reference::*,
    };
    let source = "original";
    let services = ["git", "model"];
    let connection = ("git", "exact");
    let digest = [3; 32];
    for revision in [None, Some(0), Some(3), Some(10)] {
        for last in [None, Some(7)] {
            let floor = revision.or(last).unwrap_or(0);
            assert_eq!(generation_floor(revision, last), floor);
            for generation in [0, floor, floor + 1, u64::MAX] {
                for selected in [None, Some(&connection)] {
                    let guard = revival(&source, &services, selected, revision, last, generation);
                    assert_eq!(guard.scope, (&source, services.as_slice(), selected, floor));
                    assert_eq!(guard.generation, generation);
                    for original in [None, Some(&digest)] {
                        let check = |observed| {
                            issuance_reference(
                                selected.map(|p| p.1),
                                original,
                                revision,
                                last,
                                generation,
                                observed,
                            )
                        };
                        let eligible =
                            generation > floor && selected.is_some() && original.is_some();
                        assert_eq!(check(None), if eligible { HashConsent } else { Absent });
                        assert_eq!(
                            check(Some(&digest)),
                            if eligible { Selected("exact") } else { Absent }
                        );
                        assert_eq!(check(Some(&[4; 32])), Absent);
                    }
                }
            }
        }
    }
}
