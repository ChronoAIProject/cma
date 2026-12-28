use super::{record_remove_workspace_attempt, Capture, CapturedEvent};
use std::sync::{Arc, Mutex};
use tracing::Level;

#[test]
fn workspace_removal_attempt_retains_only_nonempty_optional_ids() {
    let capture = Arc::new(Mutex::new(Vec::new()));
    let sandbox_ids = [(None, None), (Some(""), None), (Some(" "), Some(" "))];
    let operation_ids = [
        (None, None),
        (Some(""), None),
        (Some(" Öp-42 "), Some(" Öp-42 ")),
    ];
    let mut expected = Vec::new();

    tracing::subscriber::with_default(Capture(capture.clone()), || {
        for (sandbox, kept_sandbox) in sandbox_ids {
            for (operation, kept_operation) in operation_ids {
                record_remove_workspace_attempt(" Workspace-29 ", sandbox, operation);
                let fields = [
                    ("workspace_id", Some(" Workspace-29 ")),
                    (
                        "message",
                        Some("runtime_request_attempt POST /runtime/workspaces/remove"),
                    ),
                    ("sandbox_id", kept_sandbox),
                    ("rt_op_id", kept_operation),
                ]
                .into_iter()
                .filter_map(|(key, value)| value.map(|value| (key.to_owned(), value.to_owned())))
                .collect();
                expected.push(CapturedEvent {
                    level: Level::INFO,
                    target: "cma::runtime_request_audit".to_owned(),
                    root: true,
                    fields,
                });
            }
        }
        record_remove_workspace_attempt("", None, None);
    });
    expected.push(CapturedEvent {
        level: Level::INFO,
        target: "cma::runtime_request_audit".to_owned(),
        root: true,
        fields: [
            ("workspace_id", ""),
            (
                "message",
                "runtime_request_attempt POST /runtime/workspaces/remove",
            ),
        ]
        .map(|(key, value)| (key.to_owned(), value.to_owned()))
        .into(),
    });

    assert_eq!(*capture.lock().unwrap(), expected);
}
