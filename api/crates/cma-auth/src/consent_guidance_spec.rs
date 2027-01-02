verus! {

pub open spec fn refusal_step_rule(guidance: bool, count: Option<usize>, result: RefusalStep) -> bool {
    &&& result is TakeRefusal <==> !guidance
    &&& result is ReadNames <==> guidance && count is None
    &&& result is Base <==> guidance && count == Some(0usize)
    &&& result is Named <==> guidance && count is Some && count.unwrap() > 0
}

pub open spec fn consent_destination_rule(
    url: Option<Destination>, request: LinkRequest, result: LinkAction,
) -> bool {
    let secure = url is Some && {
        let u = url.unwrap();
        u.https && u.host && !u.username && !u.password && !u.control
    };
    let initial = secure && !url.unwrap().whitespace;
    match request {
        LinkRequest::Parse { bytes } => {
            &&& result is Parse <==> bytes <= 2048
            &&& result is Discard <==> bytes > 2048
        },
        LinkRequest::Provider => {
            &&& result is Use <==> initial
            &&& result is Discard <==> !initial
        },
        LinkRequest::Application { client } => {
            &&& result is Build <==> initial && client
            &&& result is Discard <==> !initial || !client
        },
        LinkRequest::Named { names } => {
            let usable = initial && 1 <= names.count <= 40 && !names.blank && !names.control;
            &&& result is ReplaceServices <==> usable
            &&& result is Discard <==> !usable
        },
        LinkRequest::Stored { current, missing, names, increasing, path, fragment, ordered, apps, pairs } => {
            let guidance = current && missing && increasing && names.count > 0 && !names.blank && !names.control;
            let exact = secure && names.count <= 40 && path && !fragment && ordered && apps == 1
                && pairs as int == names.count as int + 1;
            &&& result is Discard <==> !guidance
            &&& result is Use <==> guidance && exact
            &&& result is NamesOnly <==> guidance && !exact
        },
    }
}

pub open spec fn consent_parameter_rule(key: &str, value: &str, result: QueryField) -> bool {
    let service = key@ == "service"@;
    let app = key@ == "app"@ && value@.len() > 0;
    &&& result is Service <==> service
    &&& result is Application <==> !service && app
    &&& result is Other <==> !service && !app
}

pub open spec fn consent_instructions_rule(
    reason: Guidance, linked: bool, named: bool, result: Instructions,
) -> bool {
    let step = result.action;
    match reason {
        Guidance::Restricted => {
            &&& result.list_names
            &&& step is TickLink <==> linked
            &&& step is TickManually <==> !linked
        },
        Guidance::Initial { operation, action } => {
            let person = action is NeedPerson;
            let create = operation is Create;
            let manual = action is AskConsent && named && !linked;
            &&& result.list_names <==> named && !linked
            &&& step is AgreeAndCreate <==> person && create && linked
            &&& step is Create <==> person && create && !linked
            &&& step is AgreeAndSend <==> person && !create && linked
            &&& step is Send <==> person && !create && !linked
            &&& step is ReviewAndRepeat <==> manual
            &&& step is AgreeAndRepeat <==> !manual && !person
        },
    }
}

}
