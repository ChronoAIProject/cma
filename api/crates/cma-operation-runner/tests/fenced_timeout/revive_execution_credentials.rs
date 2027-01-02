use cma_operation_runner::fenced_timeout::revive_execution_credentials::*;

#[test]
fn exact_material_or_original_refusal() {
    use ReviveMaterialRead::*;
    use RevivePreparationFailure::*;

    let issued = qualify_revive_execution_credentials(
        Issued { generation: 9, material: Ok(40) },
        |(generation, material)| (*material == 40 && generation == 9).then_some(50),
        |_: (u8, &u8)| unreachable!("issue cannot reuse"),
    )
    .unwrap();
    assert_eq!((issued.material, issued.renewed), (40, Some(50)));
    let retained = qualify_revive_execution_credentials(
        Retained { authority: 70, material: Ok(Some(41)) },
        |_| -> Option<u8> { unreachable!("reuse cannot issue") },
        |(authority, material)| authority == 70 && *material == 41,
    )
    .unwrap();
    assert_eq!((retained.material, retained.renewed), (41, None));
    let refused = qualify_revive_execution_credentials(
        Retained { authority: 70, material: Ok(Some(42)) },
        |_| -> Option<u8> { unreachable!() },
        |(authority, material)| authority == 70 && *material == 41,
    );
    assert_eq!(refused.err(), Some(Fatal));
    let unavailable = qualify_revive_execution_credentials(
        Issued::<u8, u8> { generation: 9, material: Err(Retry) },
        |_| -> Option<u8> { unreachable!("read failure precedes material validation") },
        |_| unreachable!(),
    );
    assert_eq!(unavailable.err(), Some(Retry));
}

#[test]
fn funding_precedes_the_exact_home() {
    use RevivePreparationFailure::*;
    let failed = revive_funded_home(Err::<u8, _>(()), |()| -> Option<u8> {
        unreachable!("funding refusal suppresses the Home read")
    });
    assert_eq!(failed, Err(Retry));
    assert_eq!(revive_funded_home(Ok(91), |()| None::<u8>), Err(Fatal));
    assert_eq!(revive_funded_home(Ok(91), |()| Some(92)), Ok((91, 92)));
}

#[test]
fn material_custody_requires_complete_original_records() {
    use std::cell::RefCell;

    let reached = RefCell::new(Vec::new());
    let source = 3;
    let authority = 8;
    let wrong = 9;
    for (observed_owner, connection, expected_authority, accepted, calls) in [
        ("foreign", true, &authority, false, vec![]),
        ("owner", false, &authority, false, vec!["source", "source validity", "connection"]),
        ("owner", true, &wrong, false, vec!["source", "source validity", "connection", "authority"]),
        ("owner", true, &authority, true, vec!["source", "source validity", "connection", "authority"]),
    ] {
        let matches = revive_material_custody(
            ReviveMaterialCustody { sandbox: "sandbox", owner: observed_owner, source: &source, authority: &authority },
            ReviveMaterialCustody { sandbox: "sandbox", owner: "owner", source: &source, authority: expected_authority },
            |(actual, expected)| {
                reached.borrow_mut().push("source");
                actual == expected
            },
            |()| {
                reached.borrow_mut().push("source validity");
                true
            },
            |()| {
                reached.borrow_mut().push("connection");
                connection
            },
            |(actual, expected)| {
                reached.borrow_mut().push("authority");
                actual == expected
            },
        );
        assert_eq!(matches, accepted);
        assert_eq!(reached.take(), calls);
    }
}
