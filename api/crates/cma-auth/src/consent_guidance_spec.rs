verus! {

pub open spec fn refusal_step_rule(guidance: bool, count: Option<usize>, result: RefusalStep) -> bool {
    &&& result is TakeRefusal <==> !guidance
    &&& result is ReadNames <==> guidance && count is None
    &&& result is Base <==> guidance && count == Some(0usize)
    &&& result is Named <==> guidance && count is Some && count.unwrap() > 0
}

pub open spec fn stored_name_order_rule(pairs: &[Ordering], result: bool) -> bool {
    result <==> forall |i: int| 0 <= i < pairs@.len() ==> #[trigger] pairs@[i] is Less
}

pub open spec fn consent_destination_rule(
    url: Option<Destination>, request: LinkRequest<'_>, result: LinkAction,
) -> bool {
    let secure = url is Some && {
        let u = url.unwrap();
        u.https && u.host && !u.username && !u.password
    };
    match request {
        LinkRequest::Receipt { current, missing } => {
            &&& result is ReadNames <==> current && missing
            &&& result is Discard <==> !current || !missing
        },
        LinkRequest::Services { names, increasing } => {
            let usable = increasing && names.count > 0 && !names.blank && !names.control;
            &&& result is ReadLink <==> usable
            &&& result is Discard <==> !usable
        },
        LinkRequest::Length { bytes, stored_names } => {
            let bounded = bytes <= 2048 && (stored_names is None || stored_names.unwrap() <= 40);
            &&& result is CheckText <==> bounded
            &&& result is NamesOnly <==> stored_names is Some && !bounded
            &&& result is Discard <==> stored_names is None && !bounded
        },
        LinkRequest::Text { stored, control, whitespace } => {
            &&& result is Parse <==> !control && (stored || !whitespace)
            &&& result is NamesOnly <==> stored && control
            &&& result is Discard <==> !stored && (control || whitespace)
        },
        LinkRequest::Provider => {
            &&& result is Use <==> secure
            &&& result is Discard <==> !secure
        },
        LinkRequest::Application { client } => {
            &&& result is Build <==> secure && client
            &&& result is Discard <==> !secure || !client
        },
        LinkRequest::Named { names } => {
            let usable = secure && 1 <= names.count <= 40 && !names.blank && !names.control;
            &&& result is ReplaceServices <==> usable
            &&& result is Discard <==> !usable
        },
        LinkRequest::Stored { names, services, path, fragment, apps, pairs } => {
            let ordered = names@.len() == services@.len()
                && forall |i: int| 0 <= i < names@.len() ==> (#[trigger] names@[i])@ == services@[i]@;
            let exact = secure && path && !fragment && ordered && apps == 1
                && pairs as int == names@.len() + 1;
            &&& result is Use <==> exact
            &&& result is NamesOnly <==> !exact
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
