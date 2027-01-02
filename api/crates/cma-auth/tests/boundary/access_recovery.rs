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
                    current: false,
                    pending: false,
                    debt: false,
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
