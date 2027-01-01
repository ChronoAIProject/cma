verus! {
    pub open spec fn writer_evidence_key_projection_rule<Text>(
        source: KeySource<Text>, result: (&str, KeyValue<Text>),
    ) -> bool {
        match source {
            KeySource::Turn(n) => result.0@ == "turn"@ && result.1 == KeyValue::Sequence(n),
            KeySource::Message(n) => result.0@ == "message"@ && result.1 == KeyValue::Sequence(n),
            KeySource::Queued(n) => result.0@ == "queued"@ && result.1 == KeyValue::Sequence(n),
            KeySource::Approval(id) => result.0@ == "approval"@ && result.1 == KeyValue::Text(id),
            KeySource::Operation(n) => result.0@ == "operation"@ && result.1 == KeyValue::Sequence(n),
        }
    }

    pub open spec fn writer_evidence_key_match_rule(
        stored: (&str, &str), expected: (&str, &str), allowed: bool,
    ) -> bool {
        allowed == ((stored.0@, stored.1@) == (expected.0@, expected.1@))
    }
}
