use vstd::prelude::proof;

verus! {

pub open spec fn github_same_text(observed: Option<&str>, expected: &str) -> bool {
    observed is Some && observed->0@ == expected@
}

pub open spec fn github_catalog_single(slug: &str, rows: Seq<&str>, end:int, index:int) -> bool {
    0 <= index < end && rows[index]@ == slug@
    && forall|j:int| 0 <= j < end && j != index ==> (#[trigger] rows[j])@ != slug@
}

pub open spec fn github_catalog_result(slug:&str, rows:&[&str], result:Option<usize>) -> bool {
    &&& (result is Some) == (exists|i:int| #[trigger] github_catalog_single(slug,rows@,rows@.len() as int,i))
    &&& result is Some ==> github_catalog_single(slug,rows@,rows@.len() as int,result->0 as int)
}

pub open spec fn github_detail_result(expected:(&str,&str,&str), actual:(&str,&str,Option<&str>),
    label:bool, scopes:Option<(usize,bool)>, result:bool) -> bool
{
    !result == (expected.0@ != actual.0@ || expected.1@ != actual.1@
        || !github_same_text(actual.2,expected.2) || !label
        || scopes is Some && ((scopes->0).0 > 100 || !(scopes->0).1))
}

pub open spec fn github_evidence_result(active:Option<bool>, kind:Option<&str>, status:Option<&str>,
    connection:Option<&str>, result:GitHubEvidenceState) -> bool
{
    let enabled = active == Some(true) && github_same_text(kind,"oauth2")
        && github_same_text(status,"active") && github_same_text(connection,"active");
    &&& (result is Active) == enabled
    &&& (result is Inactive) == (active == Some(false))
    &&& (result is Unknown) == (!enabled && active != Some(false))
}

pub open spec fn github_default_evidence_result(catalog:&str, count:usize,
    first:Option<(bool,Option<&str>,Option<bool>)>, result:GitHubBindingDecision) -> bool
{
    let expected = count == 1 && first is Some && (first->0).0 && github_same_text((first->0).1,catalog);
    let exact = expected && (first->0).2 == Some(true);
    let missing = count == 0 || expected && (first->0).2 == Some(false);
    &&& (result is Exact) == exact
    &&& (result is Missing) == missing
    &&& (result is Unverified) == (!exact && !missing)
}

pub open spec fn github_exact_evidence_result(catalog:&str, actual:Option<&str>,
    usable:bool, result:bool) -> bool
{
    result == (usable && github_same_text(actual,catalog))
}

}
