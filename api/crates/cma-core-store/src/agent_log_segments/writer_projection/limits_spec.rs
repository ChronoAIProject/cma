verus! {
    pub open spec fn writer_projection_bytes_rule(encoded: Option<usize>, allowed: bool) -> bool {
        allowed <==> (encoded matches Some(bytes) && bytes <= 262_144)
    }

    pub open spec fn writer_projection_evidence_rows_rule(rows: usize, allowed: bool) -> bool {
        allowed <==> rows <= 320
    }
}
