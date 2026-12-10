use super::RecordingRetirementProvider;

impl RecordingRetirementProvider {
    pub(crate) fn original_resources_absent(&self) -> bool {
        let state = self.native.api.state.lock().unwrap();
        self.original
            .iter()
            .all(|(path, _)| !state.rows.contains_key(path))
    }

    pub(crate) fn delete_count(&self) -> usize {
        self.native
            .api
            .state
            .lock()
            .unwrap()
            .calls
            .iter()
            .filter(|(method, _)| method == "DELETE")
            .count()
    }
}
