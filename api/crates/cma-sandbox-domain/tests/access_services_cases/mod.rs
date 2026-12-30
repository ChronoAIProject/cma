use cma_sandbox_domain::validate_access_services;

#[test]
fn access_service_selection_bounds() {
    let upper_boundary = (0..32)
        .map(|index| format!("Svc_{index:02}-{}", "a".repeat(121)))
        .collect::<Vec<_>>();
    assert_eq!(upper_boundary[0].len(), 128);
    assert_eq!(validate_access_services(&upper_boundary, "refused"), Ok(()));
    assert_eq!(validate_access_services(&["A".into()], "refused"), Ok(()));

    assert_eq!(
        validate_access_services(&["api-scope".into(), "api-scope".into()], "refused"),
        Ok(())
    );

    let mut too_many = upper_boundary;
    too_many.push("extra".into());
    for services in [
        vec![],
        too_many,
        vec![String::new()],
        vec!["b".repeat(129)],
        vec!["é".into()],
        vec!["a/b".into()],
        vec!["first".into(), "bad/second".into()],
    ] {
        assert_eq!(
            validate_access_services(&services, "refused"),
            Err("refused")
        );
    }

    let alphabet = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    for byte in 0..=127u8 {
        let name = String::from(char::from(byte));
        let expected = if alphabet.contains(char::from(byte)) {
            Ok(())
        } else {
            Err(17u8)
        };
        assert_eq!(validate_access_services(&[name], 17u8), expected);
    }
}
