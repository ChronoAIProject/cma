use vstd::string::StringSliceAdditionalSpecFns;
use vstd::prelude::proof;

verus! {

pub open spec fn message_prefix(
    items: Seq<Output<'_>>,
    limit: int,
    selected: Option<usize>,
) -> bool {
    &&& (selected.is_some() ==> selected.unwrap() < limit)
    &&& forall|i: int| 0 <= i < limit ==> {
        let kind = (#[trigger] items[i]).kind;
        if selected.is_some() && i == selected.unwrap() {
            kind.is_some() && kind.unwrap()@ == "message"@
        } else {
            kind.is_some() && kind.unwrap()@ == "reasoning"@
        }
    }
}

pub open spec fn suggestion_message_rule(items: &[Output<'_>], result: Option<usize>) -> bool {
    match result {
        Some(index) => message_prefix(items@, items@.len() as int, Some(index)),
        None => !(exists|index: usize| #[trigger] message_prefix(items@, items@.len() as int, Some(index))),
    }
}

pub open spec fn admitted_text(item: Output<'_>) -> Option<&str> {
    if item.role.is_some() && item.role.unwrap()@ == "assistant"@
        && item.content.is_some() && item.content.unwrap()@.len() == 1
    {
        let content = item.content.unwrap()@[0];
        if content.kind.is_some() && content.kind.unwrap()@ == "output_text"@
            && content.text.is_some() && content.text.unwrap().spec_bytes().len() <= 4096
        {
            content.text
        } else {
            None
        }
    } else {
        None
    }
}

pub open spec fn bounded_text(value: Option<&str>, bytes: int) -> Option<&str> {
    if value.is_some() && value.unwrap().spec_bytes().len() <= bytes { value } else { None }
}

pub open spec fn exact_usage(usage: Usage<'_>, result: Generation<'_>) -> bool {
    &&& result.model == bounded_text(usage.model, 128)
    &&& result.cost == (if usage.currency.is_some() && usage.currency.unwrap()@ == "USD"@ {
        bounded_text(usage.finite_nonnegative_amount, 32)
    } else { None })
    &&& result.input_tokens == usage.input_tokens
    &&& result.cached_input_tokens == usage.cached_input_tokens
    &&& result.output_tokens == usage.output_tokens
}

pub open spec fn candidate(item: Seq<Output<'_>>, index: usize) -> bool {
    message_prefix(item, item.len() as int, Some(index)) && admitted_text(item[index as int]).is_some()
}

pub open spec fn suggestion_response_rule(
    status: Option<&str>,
    error_null: bool,
    items: Option<&[Output<'_>]>,
    usage: Usage<'_>,
    result: Option<Generation<'_>>,
) -> bool {
    let completed = error_null && status.is_some() && status.unwrap()@ == "completed"@;
    match result {
        None => !completed || items.is_none() ||
            !(exists|index: usize| #[trigger] candidate(items.unwrap()@, index)),
        Some(generation) => completed && items.is_some() && exact_usage(usage, generation) &&
            exists|index: usize| #[trigger] candidate(items.unwrap()@, index)
                && Some(generation.text) == admitted_text(items.unwrap()@[index as int]),
    }
}

}
