verus! {
    pub open spec fn queued_promotion_sidecar_rule<R, B>(request: Option<R>, retained: Option<B>, result: Sidecar<R, B>) -> bool {
        match result {
            Sidecar::Plain => request.is_none() && retained.is_none(),
            Sidecar::Check(input, saved) => request == Some(input) && retained == Some(saved),
            Sidecar::Conflict => request.is_some() != retained.is_some(),
        }
    }

    pub open spec fn queued_promotion_identity_rule(expected: ExpectedSource, retained: RetainedSource, result: bool) -> bool {
        result == ((expected.0.response@, expected.0.command@, expected.0.revision)
            == (retained.0.response@, retained.0.command@, retained.0.revision))
    }

    pub open spec fn queued_promotion_source_rule<T>(read: Option<T>, retained: bool, result: SourceRead<T>) -> bool {
        let (value, replay) = match result {
            SourceRead::Retained(row) => (Some(row), true),
            SourceRead::Fresh(row) => (Some(row), false),
            SourceRead::MissingRetained => (None, true),
            SourceRead::MissingFresh => (None, false),
        };
        value == read && replay == retained
    }
}
