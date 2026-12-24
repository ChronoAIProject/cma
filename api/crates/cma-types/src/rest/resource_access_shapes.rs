use crate::resource_access::ShareMode;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum ShareModeView {
    View,
    ViewWrite,
    OrgRoles,
}
impl From<ShareModeView> for ShareMode {
    fn from(value: ShareModeView) -> Self {
        match value {
            ShareModeView::View => Self::View,
            ShareModeView::ViewWrite => Self::ViewWrite,
            ShareModeView::OrgRoles => Self::OrgRoles,
        }
    }
}
impl From<ShareMode> for ShareModeView {
    fn from(value: ShareMode) -> Self {
        match value {
            ShareMode::View => Self::View,
            ShareMode::ViewWrite => Self::ViewWrite,
            ShareMode::OrgRoles => Self::OrgRoles,
        }
    }
}
