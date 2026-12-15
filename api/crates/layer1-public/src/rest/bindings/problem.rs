use super::{BindingError, Response, StatusCode};

pub(super) fn error(error: BindingError) -> Response {
    let (status, code) = match &error {
        BindingError::Financial(error) => {
            return super::super::sandbox_funding_problem::from_admission(error.clone());
        }
        BindingError::ResetRefused(code) => (StatusCode::CONFLICT, *code),
        BindingError::AdmissionPaused => return super::super::admission_problem::paused(),
        BindingError::GlobalCapacityReached => {
            return super::super::admission_problem::home_capacity()
        }
        BindingError::Forbidden => (StatusCode::FORBIDDEN, "forbidden"),
        BindingError::NotFound => (StatusCode::NOT_FOUND, "binding_not_found"),
        BindingError::InvalidRequest(_) => (StatusCode::BAD_REQUEST, "invalid_binding"),
        BindingError::Conflict => (StatusCode::CONFLICT, "binding_not_ready"),
        BindingError::SkillVersionUpdateUnsupported { .. } => (
            StatusCode::CONFLICT,
            "binding_skill_version_update_unsupported",
        ),
        BindingError::ReconfigurationUnsupported => {
            (StatusCode::CONFLICT, "binding_reconfiguration_unsupported")
        }
        BindingError::ResourcesUnavailable => {
            (StatusCode::CONFLICT, "binding_resources_unavailable")
        }
        BindingError::Unavailable(_) | BindingError::Corrupt(_) => {
            (StatusCode::SERVICE_UNAVAILABLE, "binding_unavailable")
        }
    };
    let detail = if status == StatusCode::SERVICE_UNAVAILABLE {
        "Binding service is unavailable.".into()
    } else {
        error.to_string()
    };
    super::super::problem_response(
        status,
        super::super::problem_document(status, code, &detail, code),
    )
}
