use cma_operation_runner::fenced_timeout::revive_execution_credentials::*;
use cma_operation_runner::fenced_timeout::revive_home_requests::one_revive_answer;
use vstd::prelude::*;

verus! {

fn issue(input: (u64, &u8)) -> (result: Option<u8>)
    ensures result == if input.0 == 9 && *input.1 == 40 { Some(50) } else { None },
{
    if input.0 == 9 && *input.1 == 40 { Some(50) } else { None }
}

fn retain(input: (u8, &u8)) -> (result: bool)
    ensures result == (input.0 == 70 && *input.1 == 41),
{
    input.0 == 70 && *input.1 == 41
}

pub fn exact_material_or_original_refusal() {
    use ReviveMaterialRead::*;
    use RevivePreparationFailure::*;
    let issued_material = 40u8;
    let retained_material = 41u8;
    proof {
        assert(issue.ensures(((9u64, &issued_material),), Some(50u8)));
        assert(issue.ensures(((8u64, &issued_material),), None));
        assert(retain.ensures(((70u8, &retained_material),), true));
        assert(retain.ensures(((71u8, &retained_material),), false));
        assert(one_revive_answer(issue, (9u64, &issued_material)));
        assert(one_revive_answer(issue, (8u64, &issued_material)));
        assert(one_revive_answer(retain, (70u8, &retained_material)));
        assert(one_revive_answer(retain, (71u8, &retained_material)));
    }
    let issued = qualify_revive_execution_credentials(
        Issued { generation: 9, material: Ok(issued_material) }, issue, retain,
    );
    let wrong_generation = qualify_revive_execution_credentials(
        Issued { generation: 8, material: Ok(issued_material) }, issue, retain,
    );
    let issue_retry = qualify_revive_execution_credentials(
        Issued { generation: 9, material: Err(Retry) }, issue, retain,
    );
    let retained = qualify_revive_execution_credentials(
        Retained { authority: 70, material: Ok(Some(retained_material)) }, issue, retain,
    );
    let foreign = qualify_revive_execution_credentials(
        Retained { authority: 71, material: Ok(Some(retained_material)) }, issue, retain,
    );
    let missing = qualify_revive_execution_credentials(
        Retained { authority: 70, material: Ok(None) }, issue, retain,
    );
    let refused = qualify_revive_execution_credentials(Refused, issue, retain);
    assert((issued matches Ok(value) && value.material == 40 && value.renewed == Some(50)) && wrong_generation == Err(Fatal) && issue_retry == Err(Retry) && (retained matches Ok(value) && value.material == 41 && value.renewed is None) && foreign == Err(Fatal) && missing == Err(Fatal) && refused == Err(Fatal)); // checks qualify_revive_execution_credentials_rule with revive_execution_credentials_client::exact_material_or_original_refusal in fenced_timeout::revive_execution_credentials::exact_material_or_original_refusal
}

fn read_home(_: ()) -> (result: Option<u8>)
    ensures result == Some(92),
{
    Some(92)
}

fn missing_home(_: ()) -> (result: Option<u8>)
    ensures result.is_none(),
{
    None
}

pub fn funding_precedes_the_exact_home() {
    use RevivePreparationFailure::*;
    proof {
        assert(read_home.ensures(((),), Some(92u8)));
        assert(missing_home.ensures(((),), None));
        assert(one_revive_answer(read_home, ()));
        assert(one_revive_answer(missing_home, ()));
    }
    let failed = revive_funded_home(Err::<u8, _>(()), missing_home);
    let absent = revive_funded_home(Ok(91u8), missing_home);
    let accepted = revive_funded_home(Ok(91u8), read_home);
    assert(failed == Err(Retry) && absent == Err(Fatal) && accepted == Ok((91u8, 92u8))); // checks revive_funded_home_rule with revive_execution_credentials_client::funding_precedes_the_exact_home in fenced_timeout::revive_execution_credentials::funding_precedes_the_exact_home
}

fn exact_scalar(input: (&u8, &u8)) -> (equal: bool)
    ensures equal == (*input.0 == *input.1),
{
    *input.0 == *input.1
}

fn source_valid(_: ()) -> (valid: bool)
    ensures valid,
{
    true
}

fn connection_invalid(_: ()) -> (valid: bool)
    ensures !valid,
{
    false
}

pub fn material_custody_requires_complete_original_records() {
    let source = 3u8;
    let authority = 8u8;
    let wrong = 9u8;
    proof {
        assert(source_valid.ensures(((),), true));
        assert(connection_invalid.ensures(((),), false));
        assert(exact_scalar.ensures(((&source, &source),), source == source));
        assert(exact_scalar.ensures(((&authority, &authority),), authority == authority));
        assert(exact_scalar.ensures(((&authority, &wrong),), authority == wrong));
        assert(one_revive_answer(source_valid, ()));
        assert(one_revive_answer(connection_invalid, ()));
        assert(one_revive_answer(exact_scalar, (&source, &source)));
        assert(one_revive_answer(exact_scalar, (&authority, &authority)));
        assert(one_revive_answer(exact_scalar, (&authority, &wrong)));
    }
    let exact = revive_material_custody(
        ReviveMaterialCustody { sandbox: "sandbox", owner: "owner", source: &source, authority: &authority },
        ReviveMaterialCustody { sandbox: "sandbox", owner: "owner", source: &source, authority: &authority },
        exact_scalar, source_valid, source_valid, exact_scalar,
    );
    let foreign_authority = revive_material_custody(
        ReviveMaterialCustody { sandbox: "sandbox", owner: "owner", source: &source, authority: &authority },
        ReviveMaterialCustody { sandbox: "sandbox", owner: "owner", source: &source, authority: &wrong },
        exact_scalar, source_valid, source_valid, exact_scalar,
    );
    let foreign_connection = revive_material_custody(
        ReviveMaterialCustody { sandbox: "sandbox", owner: "owner", source: &source, authority: &authority },
        ReviveMaterialCustody { sandbox: "sandbox", owner: "owner", source: &source, authority: &authority },
        exact_scalar, source_valid, connection_invalid, exact_scalar,
    );
    assert(exact && !foreign_authority && !foreign_connection); // checks revive_material_custody_rule with revive_execution_credentials_client::material_custody_requires_complete_original_records in fenced_timeout::revive_execution_credentials::material_custody_requires_complete_original_records
}

}
