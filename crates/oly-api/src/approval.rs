//! Approvals of risky tool calls (EST-04, PRJ-04 subset; M2 plan §5).

use oly_domain::policy::{Approval, ApprovalDecision, ApprovalStatus};
use serde::{Deserialize, Serialize};
use specta::Type;

use crate::{ApiError, CallContext};

#[cfg(test)]
pub(crate) const PENDING: &[&str] = &[];

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct ApprovalListParams {
    /// `pending` for the badge, the window title and `Ctrl+Shift+A` (C-16).
    pub status: Option<ApprovalStatus>,
    pub thread_id: Option<String>,
    /// The single inbox of a project (PRJ-04, M3).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub project_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct ApprovalList {
    /// Oldest first.
    pub approvals: Vec<Approval>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct ApprovalDecideParams {
    pub approval_id: String,
    pub decision: ApprovalDecision,
}

/// `approval.decide`. `deny` applies at once. `once` and `always` open the
/// host's native dialog with the text built by the core (D-11); cancelling it
/// is `confirmation_cancelled` and the approval stays pending. Without a native
/// dialog (server, until M7): `confirmation_unavailable`. Already decided:
/// `approval_already_decided`; expired: `approval_expired`.
pub async fn approval_decide(
    ctx: &CallContext,
    p: ApprovalDecideParams,
) -> Result<Approval, ApiError> {
    ctx.core.approval_decide(&p.approval_id, p.decision).await
}

/// `approval.list`.
pub async fn approval_list(
    ctx: &CallContext,
    p: ApprovalListParams,
) -> Result<ApprovalList, ApiError> {
    Ok(ApprovalList {
        approvals: ctx
            .core
            .approval_list_in(p.status, p.thread_id, p.project_id)
            .await?,
    })
}
