use cma_sandbox_contract::runtime_request_audit::{
    record_remove_workspace_attempt, STARTUP_MARKER, TARGET,
};
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
};
use tracing::{
    field::{Field, Visit},
    span::{Attributes, Id, Record},
    Event, Level, Metadata, Subscriber,
};

mod workspace_audit_matrix;

#[derive(Debug, PartialEq, Eq)]
struct CapturedEvent {
    level: Level,
    target: String,
    root: bool,
    fields: BTreeMap<String, String>,
}

struct Capture(Arc<Mutex<Vec<CapturedEvent>>>);

impl Subscriber for Capture {
    fn enabled(&self, _: &Metadata<'_>) -> bool {
        true
    }

    fn event(&self, event: &Event<'_>) {
        #[derive(Default)]
        struct Fields(BTreeMap<String, String>);
        impl Visit for Fields {
            fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
                self.0.insert(field.name().into(), format!("{value:?}"));
            }
        }
        let mut fields = Fields::default();
        event.record(&mut fields);
        self.0.lock().unwrap().push(CapturedEvent {
            level: *event.metadata().level(),
            target: event.metadata().target().into(),
            root: event.is_root(),
            fields: fields.0,
        });
    }

    fn new_span(&self, _: &Attributes<'_>) -> Id {
        panic!("the audit function must emit only an event")
    }
    fn record(&self, _: &Id, _: &Record<'_>) {
        panic!("unexpected span record")
    }
    fn record_follows_from(&self, _: &Id, _: &Id) {
        panic!("unexpected span relationship")
    }
    fn enter(&self, _: &Id) {
        panic!("unexpected span entry")
    }
    fn exit(&self, _: &Id) {
        panic!("unexpected span exit")
    }
}

#[test]
fn workspace_removal_audit_keeps_the_exact_optional_fields() {
    assert_eq!(TARGET, "cma::runtime_request_audit");
    assert_eq!(STARTUP_MARKER, "runtime_request_audit_started");
    let capture = Arc::new(Mutex::new(Vec::new()));
    tracing::subscriber::with_default(Capture(capture.clone()), || {
        record_remove_workspace_attempt(" workspace-fixture ", Some("sandbox-fixture"), Some(""));
        record_remove_workspace_attempt("workspace-fixture", None, Some("op-fixture"));
        record_remove_workspace_attempt("workspace-fixture", Some(""), None);
    });

    let events = capture.lock().unwrap();
    assert_eq!(events.len(), 3);
    for (event, fields) in events.iter().zip([
        vec![
            ("workspace_id", " workspace-fixture "),
            ("sandbox_id", "sandbox-fixture"),
        ],
        vec![
            ("workspace_id", "workspace-fixture"),
            ("rt_op_id", "op-fixture"),
        ],
        vec![("workspace_id", "workspace-fixture")],
    ]) {
        let fields = fields
            .into_iter()
            .chain([(
                "message",
                "runtime_request_attempt POST /runtime/workspaces/remove",
            )])
            .map(|(key, value)| (key.to_owned(), value.to_owned()))
            .collect();
        assert_eq!(
            *event,
            CapturedEvent {
                level: Level::INFO,
                target: "cma::runtime_request_audit".into(),
                root: true,
                fields
            }
        );
    }
}

#[test]
fn dispatch_emits_only_selected_removal_and_preserves_original_ids() {
    use cma_sandbox_contract::runtime_request_audit::record_mutation_attempt;
    let capture = Arc::new(Mutex::new(Vec::new()));
    tracing::subscriber::with_default(Capture(capture.clone()), || {
        record_mutation_attempt(None, "unrelated-sandbox");
        record_mutation_attempt(Some(("workspace-fixture", "op-fixture")), "sandbox-fixture");
    });
    let fields = [
        ("workspace_id", "workspace-fixture"),
        ("sandbox_id", "sandbox-fixture"),
        ("rt_op_id", "op-fixture"),
        (
            "message",
            "runtime_request_attempt POST /runtime/workspaces/remove",
        ),
    ]
    .into_iter()
    .map(|(key, value)| (key.to_owned(), value.to_owned()))
    .collect();
    assert_eq!(
        *capture.lock().unwrap(),
        [CapturedEvent {
            level: Level::INFO,
            target: "cma::runtime_request_audit".into(),
            root: true,
            fields,
        }],
    );
}
