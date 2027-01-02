//! Recovery instructions on the exact operations that can request personal access.
use utoipa::{
    openapi::{Content, OpenApi, Ref, RefOr, Response},
    PartialSchema, ToSchema,
};

#[derive(serde::Serialize, ToSchema)]
struct PersonAccessProblem {
    #[serde(rename = "type")]
    problem_type: String,
    title: String,
    status: u16,
    detail: String,
    /// When NyxID offers personal access, the code is consent_required, person_required or, for a new Sandbox only, service_not_allowed.
    code: String,
    retryable: bool,
    /// When NyxID offers personal access, services are sorted slugs and links are omitted above 40 distinct services.
    services: Option<Vec<String>>,
    /// When NyxID offers personal access, this optional HTTPS link opens the requested services for review.
    #[schema(max_length = 2048)]
    consent_url: Option<String>,
    /// When NyxID offers personal access, follow these steps in order and repeat only on repeat_this_call.
    next_steps: Vec<String>,
}

const SUBMISSIONS: [&str; 6] = [
    "/api/v1/agents",
    "/api/v1/sandboxes",
    "/api/v1/agents/{id}/input",
    "/api/v1/responses",
    "/api/v2/responses",
    "/api/v2/agents/{agent_id}/responses",
];

// formal: no decision — Extend existing responses with a distinct problem media type for personal access.
pub(super) fn describe(document: &mut OpenApi) {
    document
        .components
        .get_or_insert_with(Default::default)
        .schemas
        .insert("PersonAccessProblem".into(), PersonAccessProblem::schema());
    for path in SUBMISSIONS {
        let Some(operation) = document
            .paths
            .paths
            .get_mut(path)
            .and_then(|item| item.post.as_mut())
        else {
            continue;
        };
        for (status, detail) in [
            ("403", "When NyxID offers personal access and returns person_required, follow agree_in_nyxid if consent_url is present, then person_makes_this_call so the person performs the work once without repeating it with the key."),
            ("409", "When NyxID offers personal access and returns consent_required, follow agree_in_nyxid, then repeat_this_call."),
        ] {
            let response = operation.responses.responses.entry(status.into())
                .or_insert_with(|| Response::new("").into());
            if let RefOr::T(response) = response {
                if !response.description.is_empty() {
                    if !response.description.ends_with('.') {
                        response.description.push('.');
                    }
                    response.description.push(' ');
                }
                response.description.push_str(detail);
                if status == "409" && matches!(path, "/api/v1/agents" | "/api/v1/sandboxes") {
                    response.description.push_str(" When NyxID offers personal access for a new Sandbox, service_not_allowed names the missing services for allow_these_services before repeat_this_call.");
                }
                response.content.entry("application/problem+json".into()).or_insert_with(|| {
                    Content::new(Some(Ref::from_schema_name("PersonAccessProblem")))
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn public_operations_explain_which_person_should_act_and_when_to_repeat() {
        let doc = serde_json::to_value(crate::rest::openapi::document()).unwrap();
        let fields = &doc["components"]["schemas"]["PersonAccessProblem"]["properties"];
        assert_eq!(fields["consent_url"]["maxLength"], 2048);
        assert_eq!(fields["services"]["items"]["type"], json!("string"));
        assert_eq!(fields["next_steps"]["type"], "array");
        let services = &doc["components"]["schemas"]["AccountQuota"]["properties"]
            ["sandbox_creation_services"];
        assert_eq!(services["items"]["type"], json!("string"));
        for path in SUBMISSIONS {
            let responses = &doc["paths"][path]["post"]["responses"];
            if responses.is_null() {
                assert!(path.ends_with("/responses"));
                continue;
            }
            let conflict = responses["409"]["description"].as_str().unwrap();
            for term in ["service_not_allowed", "allow_these_services"] {
                assert_eq!(
                    conflict.contains(term),
                    matches!(path, "/api/v1/agents" | "/api/v1/sandboxes"),
                    "{path}"
                );
            }
            for (status, code, step) in [
                ("403", "person_required", "person_makes_this_call"),
                ("409", "consent_required", "repeat_this_call"),
            ] {
                let description = responses[status]["description"].as_str().unwrap();
                let (prefix, _) = description
                    .split_once("When NyxID offers personal access")
                    .unwrap();
                assert!(
                    prefix.is_empty() || (prefix.ends_with(". ") && !prefix.ends_with(".. ")),
                    "{path} {status}: {description}"
                );
                assert!(
                    description.contains(code) && description.contains(step),
                    "{path}"
                );
                assert_eq!(
                    responses[status]["content"]["application/problem+json"]["schema"]["$ref"],
                    "#/components/schemas/PersonAccessProblem",
                    "{path}"
                );
            }
        }
        assert!(
            doc["paths"]["/api/v1/agents"]["get"]["responses"]["409"]["content"]
                ["application/problem+json"]
                .is_null()
        );
    }
}
