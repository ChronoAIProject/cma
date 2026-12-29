verus! {
    #[verifier::prophetic]
    pub open spec fn record_error_renderer_ready<T, E, R: FnOnce(E) -> String>(
        serialized: Result<T, E>,
        render: R,
    ) -> bool {
        match serialized {
            Ok(_) => true,
            Err(error) => render.requires((error,)),
        }
    }

    #[verifier::prophetic]
    pub open spec fn record_serialization_result<T, E, R: FnOnce(E) -> String>(
        serialized: Result<T, E>,
        render: R,
        result: Result<T, String>,
    ) -> bool {
        match serialized {
            Ok(value) => result == Ok(value),
            Err(error) => match result {
                Ok(_) => false,
                Err(message) => render.ensures((error,), message),
            },
        }
    }
}
