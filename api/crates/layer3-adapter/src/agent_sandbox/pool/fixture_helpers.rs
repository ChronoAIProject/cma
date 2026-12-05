//! Test controls on the pool API fixture: lost writes, response gates and row edits.
use serde_json::Value;
use std::sync::Arc;

use super::{prefix, Fixture, ResponseGate};

impl Fixture {
    pub fn lost(&self, method: &str, resource: &str) {
        self.state
            .lock()
            .unwrap()
            .lose
            .push(format!("{method} {}/{}", prefix(), resource));
    }

    pub fn gate(&self, call: String, after_call: Option<String>) -> ResponseGate {
        let gate = ResponseGate {
            call,
            after_call,
            entered: Arc::default(),
            release: Arc::default(),
            disconnect: Arc::default(),
        };
        self.state
            .lock()
            .unwrap()
            .response_gates
            .push_back(gate.clone());
        gate
    }

    pub fn edit(&self, resource: &str, name: &str, mutate: impl FnOnce(&mut Value)) {
        let mut state = self.state.lock().unwrap();
        mutate(
            state
                .rows
                .get_mut(&format!("{}/{resource}/{name}", prefix()))
                .unwrap(),
        );
    }

    pub fn row(&self, resource: &str, name: &str) -> Value {
        self.state.lock().unwrap().rows[&format!("{}/{resource}/{name}", prefix())].clone()
    }
}
