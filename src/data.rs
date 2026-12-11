//! Stable read-model contracts shared by the browser adapter and the commands.
//!
//! These types intentionally describe what can be observed in Fagbrev.io. In
//! particular, a `Delmal` may only be a piece of activity text rendered inside
//! a competency goal. Its optional `id` must not be treated as present until
//! the site exposes an independent identifier.

use serde::{Deserialize, Serialize};

/// The documentation states currently relevant to the dashboard workflow.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq, clap::ValueEnum)]
#[serde(rename_all = "snake_case")]
#[value(rename_all = "snake_case")]
pub enum DocumentationStatus {
    Draft,
    Submitted,
    InReview,
    NeedsCorrection,
    Approved,
    Rejected,
    #[default]
    #[value(skip)]
    Unknown,
}

/// A competency goal reference suitable for attaching a documentation record.
#[allow(dead_code)]
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CompetencyGoalReference {
    pub number: u8,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// Fagbrev's internal identifier, when the UI exposes one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
}

/// A sub-goal/work activity belonging to a competency goal.
///
/// `id` and `number` are optional because the current plan UI appears to
/// render delmål as activity text rather than independent records. `number`,
/// when present, is the ordinal within the parent goal, not an assumed remote
/// database ID.
#[allow(dead_code)]
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Delmal {
    pub goal_number: u8,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub number: Option<u16>,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<DocumentationStatus>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status_count: Option<u32>,
}

/// A target can refer to a whole competency goal, a delmål, or both.
#[allow(dead_code)]
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct DocumentationTarget {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub competency_goal: Option<CompetencyGoalReference>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delmal: Option<Delmal>,
}

/// A documentation item as observed in the learner's account.
#[allow(dead_code)]
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct DocumentationRecord {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_html: Option<String>,
    #[serde(default)]
    pub status: DocumentationStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub submitted_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approved_at: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<AttachmentMetadata>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_summary: Option<DocumentationTargetSummary>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub feedback: Vec<FeedbackRecord>,
}

/// A compact reference to documentation linked from a plan item.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct LinkedDocumentationSummary {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<DocumentationStatus>,
}

/// One expandable area on the half-year-assignments training-plan tab.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HalfYearTask {
    /// UI-local ordinal, 1 through 6; not a Firebase ID.
    pub ordinal: u8,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<DocumentationStatus>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub documentation_count: Option<u32>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub linked_documentation: Vec<LinkedDocumentationSummary>,
}

/// One feedback entry rendered on a documentation detail page.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FeedbackRecord {
    /// UI-local ordinal within the document, newest first; not a backend ID.
    pub ordinal: u32,
    pub document_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<DocumentationStatus>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timestamp: Option<String>,
    pub text: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<AttachmentMetadata>,
}

/// A document that needs correction, with what to correct.
#[derive(Debug, Clone, Serialize)]
pub struct DocumentFeedback {
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    pub url: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<String>,
    pub feedback: Vec<FeedbackRecord>,
}

/// A file attachment observed in a Fagbrev page. The ordinal is UI-local and
/// scoped to the selected source; it is not a Firebase ID.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct AttachmentMetadata {
    pub ordinal: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mime_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size_bytes: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AttachmentSource {
    Documentation {
        document_id: String,
    },
    Feedback {
        document_id: String,
        feedback_ordinal: u32,
    },
    CompetencyGoal {
        goal_number: u8,
    },
    Delmal {
        goal_number: u8,
        delmal_number: u16,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AttachmentList {
    pub source: AttachmentSource,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<AttachmentMetadata>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AttachmentDownloadResult {
    pub source: AttachmentSource,
    pub attachment_ordinal: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mime_type: Option<String>,
    pub output_path: String,
    pub bytes_written: u64,
    pub overwritten: bool,
}

/// The expandable target summary rendered on a documentation detail page.
///
/// These are display references rather than backend records. IDs remain null
/// unless Fagbrev exposes them in the UI.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct DocumentationTargetSummary {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub learning_plan: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary_text: Option<String>,
    #[serde(default)]
    pub competency_goals: Vec<CompetencyGoalReference>,
    #[serde(default)]
    pub delmal: Vec<Delmal>,
}

/// One page from the documentation table.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct DocumentationPage {
    pub page: u32,
    pub page_size: u32,
    pub total: Option<u32>,
    pub items: Vec<DocumentationRecord>,
}

/// Something the dashboard lists as coming up.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct UpcomingItem {
    pub title: String,
    pub when: Option<String>,
}

/// Something the dashboard says waits for the learner.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct WaitingItem {
    pub text: String,
    pub url: String,
}

/// The learner's dashboard. Counts are absent when their widget is hidden.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct DashboardOverview {
    pub url: String,
    /// Share of the apprenticeship period that has passed.
    pub progress_percent: Option<u8>,
    pub needs_correction: Option<u32>,
    pub in_review: Option<u32>,
    pub approved: Option<u32>,
    pub upcoming: Vec<UpcomingItem>,
    pub waiting: Vec<WaitingItem>,
}

/// An assessment conversation between learner, company and training office.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Conversation {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    pub upcoming: bool,
    pub when: Option<String>,
    /// Badges shown on the card, such as "Gjennomført".
    pub labels: Vec<String>,
}

/// A course or gathering on the training-days page.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TrainingDay {
    pub title: String,
    pub when: Option<String>,
    pub status: Option<String>,
    /// The heading of the list it stands in, such as "Tidligere aktiviteter".
    pub section: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CompetencyGoal {
    pub number: u8,
    pub title: String,
    pub status_count: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<DocumentationStatus>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CompetencyGoalDetails {
    pub number: u8,
    pub url: String,
    pub page_title: String,
    /// The goal's own guidance text from the plan, without the rest of the page.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status_count: Option<u32>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub delmal: Vec<Delmal>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<AttachmentMetadata>,
}

/// A source item selected when searching for reusable learner-written content.
#[allow(dead_code)]
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ReusableContentSource {
    pub documentation_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
}

/// Input contract for matching existing documentation to a new target.
#[allow(dead_code)]
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReusableContentQuery {
    pub target: DocumentationTarget,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub query: Option<String>,
}

/// One explainable match returned by a reusable-content search.
#[allow(dead_code)]
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReusableContentMatch {
    pub source: ReusableContentSource,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub score: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub excerpt: Option<String>,
    #[serde(default)]
    pub reasons: Vec<String>,
}

/// Result of a local reusable-content search. Warnings explain skipped
/// sources or the limits of deterministic text matching.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReusableContentSearch {
    pub target: DocumentationTarget,
    #[serde(default)]
    pub matches: Vec<ReusableContentMatch>,
    #[serde(default)]
    pub warnings: Vec<String>,
}

/// Local draft output for a documentation entry. It is not a submission.
#[allow(dead_code)]
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DocumentationTemplate {
    pub target: DocumentationTarget,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    pub content: String,
    #[serde(default)]
    pub source_documentation_ids: Vec<String>,
    #[serde(default)]
    pub warnings: Vec<String>,
}

/// A side-effect-free preview returned before an external documentation write.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DocumentationWritePreview {
    pub operation: String,
    pub confirmation_required: bool,
    pub would_mutate: bool,
    pub title: String,
    pub content: String,
    pub target: DocumentationTarget,
    pub warning: String,
}

/// A side-effect-free preview for editing an existing documentation record.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DocumentationUpdatePreview {
    pub operation: String,
    pub confirmation_required: bool,
    pub would_mutate: bool,
    pub document_id: String,
    pub title: String,
    pub content: String,
    /// `None` means preserve the existing visible target selection.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replacement_target: Option<DocumentationTarget>,
    pub expected_updated_at: String,
    pub warning: String,
}

/// Result of editing an existing documentation record through the visible UI.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct UpdateDocumentationResult {
    pub outcome: String,
    pub confirmation_required: bool,
    pub mutated: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preview: Option<DocumentationUpdatePreview>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub record: Option<DocumentationRecord>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

/// Result of the confirmation-gated documentation deletion attempt.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DeleteDocumentationResult {
    pub outcome: String,
    pub confirmation_required: bool,
    pub would_mutate: bool,
    pub mutated: bool,
    pub document_id: String,
    pub expected_status: DocumentationStatus,
    pub expected_updated_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<DocumentationStatus>,
    pub message: String,
}

/// Result of the target-aware documentation save workflow.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SubmitDocumentationResult {
    pub outcome: String,
    pub confirmation_required: bool,
    pub mutated: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preview: Option<DocumentationWritePreview>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub record: Option<DocumentationRecord>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

/// Result of requesting approval for an existing documentation record.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RequestApprovalResult {
    pub outcome: String,
    pub confirmation_required: bool,
    pub would_mutate: bool,
    pub mutated: bool,
    pub document_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<DocumentationStatus>,
    pub message: String,
}

/// A draft stored on this machine. It is never uploaded to Fagbrev.io.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LocalDraft {
    pub draft_id: String,
    pub title: String,
    pub content: String,
    pub target: DocumentationTarget,
    #[serde(default)]
    pub source_documentation_ids: Vec<String>,
    pub version: u64,
    pub created_at: String,
    pub updated_at: String,
    pub status: LocalDraftStatus,
}

/// The explicit status prevents a local draft from being confused with a
/// Fagbrev documentation record.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum LocalDraftStatus {
    LocalOnly,
}

/// Bounded list representation that intentionally omits draft content.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LocalDraftSummary {
    pub draft_id: String,
    pub title: String,
    pub target: DocumentationTarget,
    #[serde(default)]
    pub source_documentation_ids: Vec<String>,
    pub version: u64,
    pub created_at: String,
    pub updated_at: String,
    pub status: LocalDraftStatus,
    pub content_length: usize,
}

impl From<&LocalDraft> for LocalDraftSummary {
    fn from(draft: &LocalDraft) -> Self {
        Self {
            draft_id: draft.draft_id.clone(),
            title: draft.title.clone(),
            target: draft.target.clone(),
            source_documentation_ids: draft.source_documentation_ids.clone(),
            version: draft.version,
            created_at: draft.created_at.clone(),
            updated_at: draft.updated_at.clone(),
            status: draft.status,
            content_length: draft.content.chars().count(),
        }
    }
}

/// Result of creating or updating a local draft.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DraftWriteResult {
    pub outcome: String,
    pub local_only: bool,
    pub draft: LocalDraft,
    pub message: String,
}

/// Result of deleting a local draft. This operation never touches Fagbrev.io.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DraftDeleteResult {
    pub outcome: String,
    pub draft_id: String,
    pub local_only: bool,
    pub deleted: bool,
    pub message: String,
}

/// The selected learning-plan slice included in a context bundle.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LearningPlanContext {
    pub goal_number: u8,
    pub title: Option<String>,
    pub status_count: Option<u32>,
    #[serde(default)]
    pub delmal: Vec<Delmal>,
}

/// Limits applied to a context bundle, so callers can see exactly what was
/// and was not included in the response.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ContextBundleLimits {
    pub max_documents: u32,
    pub include_document_content: bool,
    pub selected_document_ids: bool,
}

/// Explicit, bounded context assembled from current Fagbrev reads.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ContextBundle {
    pub limits: ContextBundleLimits,
    pub dashboard: Option<DashboardOverview>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub learning_plan: Option<LearningPlanContext>,
    #[serde(default)]
    pub documentation: Vec<DocumentationRecord>,
    #[serde(default)]
    pub warnings: Vec<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delmal_can_be_activity_text_without_an_independent_id() {
        let delmal = Delmal {
            goal_number: 1,
            number: Some(1),
            title: "Planlegge arbeidet".to_string(),
            id: None,
            status: None,
            status_count: None,
        };

        let encoded = serde_json::to_value(&delmal).expect("delmål should serialize");
        assert_eq!(encoded["goal_number"], 1);
        assert!(encoded.get("id").is_none());
    }
}
