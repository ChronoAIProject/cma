use cma_operation_runner::fenced_timeout::revive_caller_rules::{
    retained_successor_bridge, scoped_reaches,
};
use cma_types::ServiceId;

fn service(text: &str) -> ServiceId {
    ServiceId::new(text)
}

#[test]
fn stored_scope_keeps_duplicates_and_empty_text() {
    let scope = [service("b"), service("a"), service("b"), service("")];
    assert_eq!(
        scoped_reaches(&scope),
        vec![
            "b".to_owned(),
            "a".to_owned(),
            "b".to_owned(),
            "".to_owned()
        ]
    );
    assert_eq!(scoped_reaches(&[]), Vec::<String>::new());
}

#[test]
fn successor_keeps_the_supplied_request() {
    let request = "original-request".to_owned();
    let scope = [service("b"), service("a"), service("b"), service("")];
    let reaches = scoped_reaches(&scope);
    let successor = retained_successor_bridge(request.clone(), 9, reaches);
    assert_eq!(successor.request, request);
    assert_eq!(successor.generation, 9);
    assert_eq!(
        successor.reaches,
        vec![
            "b".to_owned(),
            "a".to_owned(),
            "b".to_owned(),
            "".to_owned()
        ]
    );
}
