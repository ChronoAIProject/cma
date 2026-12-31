use std::sync::Arc;

use cma_kit_telemetry::diagnostic_context::DiagnosticContext;

use super::diagnostic_context_support::{fields, request_context, same_context, DEFAULT_CONTEXT};

#[test]
fn context_construction_preserves_labels_and_sharing() {
    let default: DiagnosticContext = Default::default();
    assert_eq!(fields(&default), DEFAULT_CONTEXT);
    assert!(!Arc::ptr_eq(&default.route, &default.request_hash));
    let another = DiagnosticContext::default();
    assert!(!Arc::ptr_eq(&default.route, &another.route));
    assert!(!Arc::ptr_eq(&default.request_hash, &another.request_hash));
    for worker in ["", "none", "unattributed", "  MiXeD λ  "] {
        let background = DiagnosticContext::background(worker);
        assert_eq!(fields(&background), ("none", "none", worker, "unspecified"));
        assert!(!Arc::ptr_eq(&background.route, &background.request_hash));
        assert!(!Arc::ptr_eq(&background.route, &default.route));
        assert!(!Arc::ptr_eq(
            &background.request_hash,
            &default.request_hash
        ));
        let another = DiagnosticContext::background(worker);
        assert!(!Arc::ptr_eq(&background.route, &another.route));
        assert!(!Arc::ptr_eq(
            &background.request_hash,
            &another.request_hash
        ));
    }

    let request = request_context();
    let updated = request.clone().with_phase("").with_worker("  MiXeD  ");
    assert_eq!(
        fields(&updated),
        ("/example/{record}", "Opaque-MiXed", "  MiXeD  ", "")
    );
    let reversed = request.clone().with_worker("  MiXeD  ").with_phase("");
    assert!(same_context(&updated, &reversed));
    assert!(Arc::ptr_eq(&updated.route, &request.route));
    assert!(Arc::ptr_eq(&updated.request_hash, &request.request_hash));
    request.sync_scope(|| {
        assert!(same_context(&DiagnosticContext::current(), &request));
        assert_eq!(
            fields(&DiagnosticContext::background("reader")),
            ("none", "none", "reader", "unspecified")
        );
        assert_eq!(fields(&DiagnosticContext::default()), DEFAULT_CONTEXT);
        assert!(same_context(&DiagnosticContext::current(), &request));
    });
    assert_eq!(fields(&DiagnosticContext::current()), DEFAULT_CONTEXT);
}

#[test]
fn current_distinguishes_active_context_from_a_fresh_default() {
    let unscoped = DiagnosticContext::current();
    assert_eq!(fields(&unscoped), DEFAULT_CONTEXT);
    assert!(!Arc::ptr_eq(&unscoped.route, &unscoped.request_hash));

    let active = DiagnosticContext::default();
    active.sync_scope(|| {
        let seen = DiagnosticContext::current();
        assert_eq!(fields(&seen), DEFAULT_CONTEXT);
        assert!(same_context(&seen, &active));

        let empty = DiagnosticContext {
            route: "".into(),
            request_hash: "".into(),
            worker: "",
            phase: "",
        };
        empty.sync_scope(|| {
            let seen = DiagnosticContext::current();
            assert_eq!(fields(&seen), ("", "", "", ""));
            assert!(same_context(&seen, &empty));
        });
        assert!(same_context(&DiagnosticContext::current(), &active));
    });

    let restored = DiagnosticContext::current();
    assert_eq!(fields(&restored), DEFAULT_CONTEXT);
    assert!(!Arc::ptr_eq(&restored.route, &restored.request_hash));
    for previous in [&unscoped, &active] {
        assert!(!Arc::ptr_eq(&restored.route, &previous.route));
        assert!(!Arc::ptr_eq(&restored.request_hash, &previous.request_hash));
    }
}


#[tokio::test(flavor = "current_thread")]
async fn scope_forwards_original_labels_and_work() {
    let request = request_context();
    let outer = request.clone();
    let wrapped = request.scope(async move {
        let active = DiagnosticContext::current();
        assert!(same_context(&active, &outer));
        let worker = DiagnosticContext::background("scope-child").with_phase("capture");
        let work = Box::new(79u64);
        let original = &*work as *const u64;
        let returned = worker.sync_scope(move || {
            assert_eq!(
                fields(&DiagnosticContext::current()),
                ("none", "none", "scope-child", "capture")
            );
            work
        });
        assert_eq!(&*returned as *const u64, original);
        assert_eq!(*returned, 79);
        assert!(same_context(&DiagnosticContext::current(), &outer));
        returned
    });
    assert_eq!(*wrapped.await, 79);
    assert_eq!(fields(&DiagnosticContext::current()), DEFAULT_CONTEXT);
}
