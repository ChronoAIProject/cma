use utoipa::openapi::{
    header::HeaderBuilder, Content, ObjectBuilder, OpenApi, Ref, RefOr, Response, Type,
};

use crate::rest::create_refusal::{CREATE_PATHS, HEADER, NOT_ADMITTED};

pub(super) fn describe(document: &mut OpenApi) {
    for path in CREATE_PATHS {
        let operation = document
            .paths
            .paths
            .get_mut(path)
            .and_then(|item| item.post.as_mut())
            .expect("create operation is in the public contract");
        let response = operation
            .responses
            .responses
            .entry("503".into())
            .or_insert_with(|| Response::new("Service unavailable").into());
        let RefOr::T(response) = response else {
            panic!("create operation must define an inline 503 response");
        };
        response
            .content
            .entry("application/json".into())
            .or_insert_with(|| Content::new(Some(Ref::from_schema_name("ProblemDocument"))));
        response
            .content
            .entry("application/problem+json".into())
            .or_insert_with(|| Content::new(Some(Ref::from_schema_name("ProblemDocument"))));
        response.description.push_str(concat!(
            " Authentication authority failures use store_failed with retryable=false and application/json. ",
            "Classified identity provider outages use identity_unavailable with retryable=true, ",
            "application/problem+json, Cache-Control: no-store and a positive integer Retry-After. ",
            "Retry metadata grants no authority and does not authorize mutation replay."
        ));
        response.headers.insert("Retry-After".into(), HeaderBuilder::new()
            .schema(ObjectBuilder::new().schema_type(Type::Integer).minimum(Some(1)))
            .description(Some("Optional positive delay in seconds for a classified identity provider outage; absent for store and local authority-fence failures."))
            .build());
        response.headers.insert(
            HEADER.into(),
            HeaderBuilder::new()
                .schema(
                    ObjectBuilder::new()
                        .schema_type(Type::String)
                        .enum_values(Some([NOT_ADMITTED])),
                )
                .description(Some(concat!(
                    "Optional, disabled by default. Indicates that authentication refused ",
                    "this HTTP attempt before its create handler ran. The response also carries ",
                    "Cache-Control: no-store. Earlier attempts remain outside this evidence. ",
                    "Retry authorization must come from the caller's own policy."
                )))
                .build(),
        );
    }
}

#[cfg(test)]
#[path = "create_refusal_tests.rs"]
mod tests;
