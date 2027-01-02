use cma_usage::sandbox_metrics::Range;
use cma_usage::sandbox_usage_evidence::measured_rules::{
    binding_row_issue, binding_validation, BindingIssue, BindingObservation, MeasuredBindingClaim,
};
use vstd::prelude::*;

verus! {

fn fixture() -> (result: BindingObservation<'static>)
    ensures
        result.claim == (MeasuredBindingClaim {
            id: "one", sandbox: "scope", physical_key: "device", range: Range { from: 0, to: 60 },
        }),
        result.revision == 1, result.schema_version == 1, result.proof_version == 1,
        result.valid_from == 0, result.valid_until == Some(60), result.owner == "owner",
        result.previous_equal is None,
{
    BindingObservation {
        claim: MeasuredBindingClaim {
            id: "one", sandbox: "scope", physical_key: "device", range: Range { from: 0, to: 60 },
        },
        revision: 1, schema_version: 1, proof_version: 1, valid_from: 0,
        valid_until: Some(60), owner: "owner", previous_equal: None,
    }
}

pub fn check_binding_id() {
    proof {
        reveal_strlit("");
        reveal_strlit("one");
        reveal_strlit("two");
        reveal_strlit("owner");
        reveal_strlit("scope");
        reveal_strlit("outside");
    }
    let row = fixture();
    let minute = row.claim.range;
    let claim = row.claim;
    let empty = BindingObservation { claim: MeasuredBindingClaim { id: "", ..claim }, revision: 0, ..row };
    let id = binding_validation(&[empty], "scope", "owner", minute);
    assert(id == Err(BindingIssue::EmptyId)); // checks binding_validation_rule as binding_validation with binding_validation_client::check_binding_id in measured_binding_overlap_uses_the_whole_minute_cohort
}

pub fn check_binding_revision() {
    proof {
        reveal_strlit("");
        reveal_strlit("one");
        reveal_strlit("two");
        reveal_strlit("owner");
        reveal_strlit("scope");
        reveal_strlit("outside");
    }
    let row = fixture();
    let minute = row.claim.range;
    let revision = binding_validation(&[row, BindingObservation { revision: 0, schema_version: 0, ..row }], "scope", "owner", minute);
    assert(revision == Err(BindingIssue::Revision)); // checks binding_validation_rule as binding_bad_revision with binding_validation_client::check_binding_revision in measured_binding_overlap_uses_the_whole_minute_cohort definition of sandbox_usage_evidence::measured_rules::binding_validation
}

pub fn check_binding_schema() {
    proof {
        reveal_strlit("");
        reveal_strlit("one");
        reveal_strlit("two");
        reveal_strlit("owner");
        reveal_strlit("scope");
        reveal_strlit("outside");
    }
    let row = fixture();
    let minute = row.claim.range;
    let schema = binding_validation(&[BindingObservation { schema_version: 2, proof_version: 2, ..row }], "scope", "owner", minute);
    assert(schema == Err(BindingIssue::Schema)); // checks binding_validation_rule as binding_bad_schema with binding_validation_client::check_binding_schema in measured_binding_overlap_uses_the_whole_minute_cohort definition of sandbox_usage_evidence::measured_rules::binding_validation
}

pub fn check_binding_proof() {
    proof {
        reveal_strlit("");
        reveal_strlit("one");
        reveal_strlit("two");
        reveal_strlit("owner");
        reveal_strlit("scope");
        reveal_strlit("outside");
    }
    let row = fixture();
    let minute = row.claim.range;
    let proof = binding_validation(&[BindingObservation { proof_version: 0, ..row }], "scope", "owner", minute);
    assert(proof == Err(BindingIssue::Proof)); // checks binding_validation_rule as binding_bad_proof with binding_validation_client::check_binding_proof in measured_binding_overlap_uses_the_whole_minute_cohort definition of sandbox_usage_evidence::measured_rules::binding_validation
}

pub fn check_binding_reversed() {
    proof {
        reveal_strlit("");
        reveal_strlit("one");
        reveal_strlit("two");
        reveal_strlit("owner");
        reveal_strlit("scope");
        reveal_strlit("outside");
    }
    let row = fixture();
    let minute = row.claim.range;
    let reversed = binding_validation(&[BindingObservation { valid_from: 61, owner: "other", ..row }], "scope", "owner", minute);
    assert(reversed == Err(BindingIssue::Reversed)); // checks binding_validation_rule as binding_bad_range with binding_validation_client::check_binding_reversed in measured_binding_overlap_uses_the_whole_minute_cohort definition of sandbox_usage_evidence::measured_rules::binding_validation
}

pub fn check_binding_owner() {
    proof {
        reveal_strlit("");
        reveal_strlit("one");
        reveal_strlit("two");
        reveal_strlit("owner");
        reveal_strlit("scope");
        reveal_strlit("outside");
    }
    let row = fixture();
    let minute = row.claim.range;
    let claim = row.claim;
    let empty = BindingObservation { claim: MeasuredBindingClaim { id: "", ..claim }, revision: 0, ..row };
    let wrong_owner = BindingObservation { owner: "other", previous_equal: Some(false), ..row };
    let foreign = binding_validation(&[row, wrong_owner, empty], "scope", "owner", minute);
    assert(foreign == Err(BindingIssue::Owner)); // checks binding_validation_rule as binding_bad_owner with binding_validation_client::check_binding_owner in measured_binding_overlap_uses_the_whole_minute_cohort definition of sandbox_usage_evidence::measured_rules::binding_validation
}

pub fn check_binding_duplicate() {
    proof {
        reveal_strlit("");
        reveal_strlit("one");
        reveal_strlit("two");
        reveal_strlit("owner");
        reveal_strlit("scope");
        reveal_strlit("outside");
    }
    let row = fixture();
    let minute = row.claim.range;
    let duplicate = binding_validation(&[row, BindingObservation { previous_equal: Some(false), ..row }], "scope", "owner", minute);
    assert(duplicate == Err(BindingIssue::Duplicate)); // checks binding_validation_rule as binding_bad_duplicate with binding_validation_client::check_binding_duplicate in measured_binding_overlap_uses_the_whole_minute_cohort definition of sandbox_usage_evidence::measured_rules::binding_validation
}

pub fn check_binding_overlap() {
    proof {
        reveal_strlit("");
        reveal_strlit("one");
        reveal_strlit("two");
        reveal_strlit("owner");
        reveal_strlit("scope");
        reveal_strlit("outside");
    }
    let row = fixture();
    let minute = row.claim.range;
    let claim = row.claim;
    let other = BindingObservation {
        claim: MeasuredBindingClaim { id: "two", sandbox: "outside", ..claim },
        owner: "other", ..row
    };
    let rows = [other, row];
    proof {
        assert(binding_row_issue(other, "scope", "owner") is None);
        assert(binding_row_issue(row, "scope", "owner") is None);
        assert forall |i: int| 0 <= i < rows@.len() implies
            binding_row_issue(#[trigger] rows@[i], "scope", "owner") is None by {
            assert(i == 0 || i == 1);
        };
        let claims = rows@.map_values(|row: BindingObservation<'_>| row.claim);
        assert(claims[0] == other.claim && claims[1] == row.claim);
        assert(cma_usage::sandbox_usage_evidence::measured_rules::measured_claim_conflict(
            claims[1], claims[0], "scope", minute,
        ));
    }
    let overlap = binding_validation(&rows, "scope", "owner", minute);
    assert(overlap == Err(BindingIssue::Overlap)); // checks binding_validation_rule as binding_bad_overlap with binding_validation_client::check_binding_overlap in measured_binding_overlap_uses_the_whole_minute_cohort definition of sandbox_usage_evidence::measured_rules::binding_validation
}

pub fn check_binding_success() {
    proof {
        reveal_strlit("");
        reveal_strlit("one");
        reveal_strlit("two");
        reveal_strlit("owner");
        reveal_strlit("scope");
        reveal_strlit("outside");
    }
    let row = fixture();
    let minute = row.claim.range;
    let repeated = binding_validation(&[row, BindingObservation { previous_equal: Some(true), ..row }], "scope", "owner", minute);
    let none = binding_validation(&[], "scope", "owner", minute);
    assert(none == Ok(()));
    assert(repeated == Ok(()));
}

}
