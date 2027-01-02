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
                            material_matches(kind, accepts, route, valid, digest),
                            expected
                        );
                    }
                }
            }
        }
    }
}
