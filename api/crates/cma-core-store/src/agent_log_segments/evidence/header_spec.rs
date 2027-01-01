verus! {
    pub open spec fn writer_evidence_wire_header_rule(
        kind: &str,
        turn: SeekField,
        ordinal: SeekField,
        allowed: bool,
    ) -> bool {
        let indexed = kind@ == "output_change"@;
        allowed == ((indexed && turn is Int64 && ordinal is Int64)
            || (!indexed && turn is Absent && ordinal is Absent))
    }

    pub open spec fn writer_evidence_record_header_rule(
        stored: EvidenceHeader<'_>,
        expected: EvidenceIdentity<'_>,
        head: (i64, i64),
        allowed: bool,
    ) -> bool {
        let exact_row = (stored.identity.row_id@, stored.identity.agent@, stored.identity.incarnation@,
            stored.identity.generation@, stored.identity.kind@, stored.identity.key@)
            == (expected.row_id@, expected.agent@, expected.incarnation@,
                expected.generation@, expected.kind@, expected.key@);
        allowed == (stored.format == 1 && exact_row
            && 1 <= stored.through <= head.0 && 1 <= stored.revision <= head.1)
    }
}
