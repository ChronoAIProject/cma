verus! {
    pub open spec fn palette_write_rule(revision: u64, plan: PaletteWrite) -> bool {
        match plan {
            PaletteWrite::Create { next } => revision == 0 && next == 1,
            PaletteWrite::Advance { expected, next } => {
                revision > 0 && expected as int == revision as int && next as int == revision as int + 1
            }
            PaletteWrite::InvalidRevision => revision as int >= i64::MAX as int,
        }
    }

    pub open spec fn palette_update_rule(matched: u64, confirmed: bool) -> bool {
        confirmed == (matched > 0)
    }

    pub open spec fn palette_header_rule(
        schema: i64, revision: i64, stored_owner: &str, owner: &str,
        result: Result<u64, PaletteHeaderError>,
    ) -> bool {
        let current = schema == DOCUMENT_SCHEMA_VERSION;
        let positive = revision > 0;
        match result {
            Ok(value) => current && positive && stored_owner@ == owner@ && value as int == revision as int,
            Err(PaletteHeaderError::Schema) => !current,
            Err(PaletteHeaderError::Revision) => current && !positive,
            Err(PaletteHeaderError::Owner) => current && positive && stored_owner@ != owner@,
        }
    }

    pub open spec fn fresh_palette_assignment_rule<T>(previous: Option<&T>, fresh: bool) -> bool {
        fresh == (previous is None)
    }
}
