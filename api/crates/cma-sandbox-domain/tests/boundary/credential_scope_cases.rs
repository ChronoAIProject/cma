use cma_sandbox_domain::credential_scope::{scope_generation_floor, selected_scope_connection};

#[test]
fn installed_scope_can_remove_an_original_connection() {
    let installed = "scope-connection";
    let original = "initial-connection";
    assert!(std::ptr::eq(
        selected_scope_connection(Some(Some(&installed)), |()| panic!("installed scope is final"))
            .unwrap(),
        &installed,
    ));
    assert_eq!(
        selected_scope_connection(Some(None), |()| -> Option<&&str> {
            panic!("an installed revision removed the connection")
        }),
        None,
    );
    assert!(std::ptr::eq(
        selected_scope_connection(None, |()| Some(&original)).unwrap(),
        &original,
    ));
    assert_eq!(selected_scope_connection::<&str>(None, |()| None), None);
}

#[test]
fn installed_floor_takes_priority_over_the_original_grant() {
    assert_eq!(scope_generation_floor(Some(17), |()| panic!("existing scope is final")), 17);
    assert_eq!(scope_generation_floor(Some(0), |()| panic!("installed zero is a floor")), 0);
    assert_eq!(scope_generation_floor(None, |()| Some(23)), 23);
    assert_eq!(scope_generation_floor(None, |()| None), 0);
}
