verus! {

pub open spec fn access_credential_rule(
    credential: Option<&str>, result: Option<&str>,
) -> bool {
    let usable = credential.is_some() && credential.unwrap()@.len() > 0;
    &&& (result.is_some() <==> usable)
    &&& (usable ==> result == credential)
}

pub open spec fn access_approval_rule<S, G>(
    github: Option<G>, signed: Option<(SubjectId, S)>, credential: Option<&str>,
    subject: &SubjectId, result: AccessApproval<'_, S, G>,
) -> bool {
    let usable = credential.is_some() && credential.unwrap()@.len() > 0;
    let signed_owner = signed.is_some() && signed.unwrap().0.0@ == subject.0@;
    &&& ((result is GitHub) <==> (github.is_some() && signed.is_none() && usable))
    &&& ((result is Signed) <==> (github.is_none() && signed_owner))
    &&& ((result is Direct) <==> (github.is_none() && signed.is_none() && usable))
    &&& (match result {
        AccessApproval::GitHub(choice, value) => github == Some(choice) && credential == Some(value),
        AccessApproval::Signed(owner, evidence) => signed == Some((owner, evidence)),
        AccessApproval::Direct(value) => credential == Some(value),
        AccessApproval::Refused => true,
    })
}

pub open spec fn access_service_prefix(services: Seq<String>, n: int) -> bool {
    forall |i: int, j: int| 0 <= i < j < n ==>
        (#[trigger] services[i])@ != (#[trigger] services[j])@
}

pub open spec fn access_services_rule(services: Seq<String>) -> bool {
    forall |i: int, j: int| 0 <= i < j < services.len() ==>
        (#[trigger] services[i])@ != (#[trigger] services[j])@
}

}
