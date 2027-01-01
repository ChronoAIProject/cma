use cma_core_store::sandbox_colors::rules::{
    fresh_palette_assignment, palette_store_write, palette_update_confirmed, palette_write,
    validate_palette_header, PaletteHeaderError, PaletteStoreWrite, PaletteWrite,
};
use vstd::prelude::*;

verus! {
    pub fn linked_palette_store_write(owner: &str, revision: u64) {
        let write = palette_store_write(owner, revision);
        let initial = palette_store_write("other", 0);
        let too_large = palette_store_write("other", 9_223_372_036_854_775_807);
        let ghost exact =
            ((&write) matches PaletteStoreWrite::Advance(plan) ==> plan.owner.0@ == "_id"@
                && plan.owner.1@ == owner@ && plan.previous.0@ == "revision"@
                && plan.previous.1 as int == revision as int
                && plan.exclude.0@ == "colors.sandbox_id"@ && plan.exclude.1@ == "$nin"@
                && plan.set.0@ == "$set"@ && plan.set.1@ == "revision"@
                && plan.set.2 as int == revision as int + 1
                && plan.append.0@ == "$push"@ && plan.append.1@ == "colors"@ && plan.append.2@ == "$each"@)
            && ((&write) matches PaletteStoreWrite::Advance(_) <==> 0 < revision < i64::MAX as u64)
            && (initial matches PaletteStoreWrite::Create { owner: subject, schema, revision: first }
                && subject@ == "other"@ && schema == 1 && first == 1)
            && too_large is InvalidRevision;
        assert(exact); // checks palette_store_write_rule with sandbox_colors_client::linked_palette_store_write in sandbox_colors::palette_append_preserves_owner_revision_and_no_overwrite
    }

    pub fn linked_palette_write(revision: u64) {
        let plan = palette_write(revision);
        let initial = palette_write(0);
        let last = palette_write(9_223_372_036_854_775_806);
        let too_large = palette_write(9_223_372_036_854_775_807);
        assert((plan matches PaletteWrite::Advance { expected, next } // checks palette_write_rule with sandbox_colors_client::linked_palette_write in sandbox_colors::palette_revision_uses_the_exact_signed_limit
                ==> expected as int == revision as int && next as int == revision as int + 1)
            && (initial matches PaletteWrite::Create { next } && next == 1)
            && (last matches PaletteWrite::Advance { expected, next }
                && expected == 9_223_372_036_854_775_806i64 && next == 9_223_372_036_854_775_807i64)
            && too_large is InvalidRevision);
    }

    pub fn linked_palette_update(matched: u64) {
        let confirmed = palette_update_confirmed(matched);
        let empty = palette_update_confirmed(0);
        let multiple = palette_update_confirmed(2);
        assert(confirmed == (matched >= 1) && !empty && multiple); // checks palette_update_rule with sandbox_colors_client::linked_palette_update in sandbox_colors::palette_update_and_assignment_acknowledgements_are_exact
    }

    pub fn linked_palette_header(schema: i64, revision: i64, stored: &str, owner: &str) {
        let decoded = validate_palette_header(schema, revision, stored, owner);
        let exact = validate_palette_header(1, 7, "owner", "owner");
        let wrong_schema = validate_palette_header(2, 0, "wrong", "owner");
        let wrong_revision = validate_palette_header(1, 0, "wrong", "owner");
        let wrong_owner = validate_palette_header(1, 7, "wrong", "owner");
        assert((decoded matches Ok(value) ==> revision > 0 && value as int == revision as int // checks palette_header_rule with sandbox_colors_client::linked_palette_header in sandbox_colors::palette_header_reports_the_first_corrupt_field
                && stored@ == owner@ && schema == 1)
            && exact == Ok(7)
            && (wrong_schema matches Err(error) && error is Schema)
            && (wrong_revision matches Err(error) && error is Revision)
            && (wrong_owner matches Err(error) && error is Owner));
    }

    pub fn linked_palette_assignment(previous: Option<&u8>) {
        let accepted = fresh_palette_assignment(previous);
        let first = fresh_palette_assignment::<u8>(None);
        let existing = fresh_palette_assignment(Some(&7u8));
        assert((previous matches Some(_) ==> !accepted) && first && !existing); // checks fresh_palette_assignment_rule with sandbox_colors_client::linked_palette_assignment in sandbox_colors::palette_update_and_assignment_acknowledgements_are_exact
    }
}
