use cma_operation_runner::fenced_timeout::revive_request_rules::revive_successor_request;

#[test]
fn successor_keeps_the_full_request() {
    let source = (3, "engine", ["home", "image", "environment"]);
    let scoped = revive_successor_request(source, 9, Some(&[]), || {
        panic!("a stored empty scope still suppresses the fallback")
    });
    assert_eq!(scoped.request, source);
    assert_eq!(scoped.generation, 9);
    assert!(scoped.reaches.is_empty());

    let legacy = revive_successor_request(source, 12, None, || vec!["a".into(), "b".into()]);
    assert_eq!(legacy.request, source);
    assert_eq!(legacy.generation, 12);
    assert_eq!(legacy.reaches, ["a", "b"]);
}
