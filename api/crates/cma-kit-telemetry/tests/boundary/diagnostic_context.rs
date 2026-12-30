use std::sync::Arc;

use cma_kit_telemetry::diagnostic_context::DiagnosticContext;

#[test]
fn request_and_background_labels_are_exact() {
    let defaults = DiagnosticContext::current();
    assert_eq!(
        (&*defaults.route, &*defaults.request_hash),
        ("none", "none")
    );
    assert_eq!(
        (defaults.worker, defaults.phase),
        ("unattributed", "unspecified")
    );

    let background = DiagnosticContext::background("worker-a").with_phase("waiting");
    assert_eq!(
        (&*background.route, &*background.request_hash),
        ("none", "none")
    );
    assert_eq!(
        (background.worker, background.phase),
        ("worker-a", "waiting")
    );

    let hash: Arc<str> = "synthetic-correlation".into();
    for (method, template, route) in [
        ("GET", Some("/records/{id}"), "GET /records/{id}"),
        ("POST", None, "POST unmatched"),
        ("PUT", None, "PUT unmatched"),
        ("PATCH", None, "PATCH unmatched"),
        ("DELETE", None, "DELETE unmatched"),
        ("HEAD", None, "HEAD unmatched"),
        ("OPTIONS", None, "OPTIONS unmatched"),
        ("get", Some("/records/{id}"), "OTHER /records/{id}"),
        ("TRACE", None, "OTHER unmatched"),
        ("", Some(""), "OTHER "),
    ] {
        let request = DiagnosticContext::request(method, template, hash.clone());
        assert_eq!(&*request.route, route);
        assert_eq!((request.worker, request.phase), ("request", "request"));
        assert!(Arc::ptr_eq(&request.request_hash, &hash));
        request.sync_scope(|| {
            let context = DiagnosticContext::current();
            assert_eq!(&*context.route, route);
            assert_eq!((context.worker, context.phase), ("request", "request"));
            assert!(Arc::ptr_eq(&context.request_hash, &hash));
        });
        assert_eq!(DiagnosticContext::current().worker, "unattributed");
    }
}

#[tokio::test]
async fn cancellation_and_background_scopes_restore_the_outer_context() {
    let context = DiagnosticContext::background("scheduler");
    context
        .scope(async {
            assert!(tokio::time::timeout(
                std::time::Duration::from_millis(1),
                DiagnosticContext::background("metrics").scope(std::future::pending::<()>())
            )
            .await
            .is_err());
            assert_eq!(DiagnosticContext::current().worker, "scheduler");
            let child = tokio::spawn(
                DiagnosticContext::background("recovery_assessment")
                    .scope(async { DiagnosticContext::current().worker }),
            )
            .await
            .unwrap();
            assert_eq!(child, "recovery_assessment");
        })
        .await;
    assert_eq!(DiagnosticContext::current().worker, "unattributed");
}
