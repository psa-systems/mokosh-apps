//! Knowledge base client-side DTOs.
//!
//! These mirror the response/request shapes in mokosh-server's
//! `src/modules/knowledge_base/models.rs` but only carry the fields the
//! SPA reads or sends. Responses derive `Deserialize`; request bodies
//! derive `Serialize`. Every struct derives `PartialEq` because Dioxus
//! `Props` (and any value passed as a prop) requires it, and `#[serde(default)]`
//! guards every optional/collection field so the server adding columns
//! never breaks decoding.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// One declared template variable on a KB article. Mirrors the server's
/// `KbTemplateVariable`: a variable with a non-empty `allowed_values`
/// renders as a dropdown picker, otherwise as a free-text input;
/// `default` seeds the value when the reader has not picked one. Round-
/// tripped through create/update so a `/render` call knows what names it
/// accepts.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
// SPEC-3.15.1: name and label required, allowed_values and default optional.
pub struct KbTemplateVariable {
    pub name: String,
    pub label: String,
    #[serde(default)]
    pub allowed_values: Vec<String>,
    #[serde(default)]
    pub default: Option<String>,
}

/// `POST /kb/articles/{id}/render` request body. An absent or empty
/// `values` is `{}`, so the server renders every variable from its
/// `default` (or the `[missing: NAME]` placeholder when none).
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
// SPEC-3.15.2: a sorted map under `values`; the response requires `id`.
pub struct RenderKbArticleRequest {
    pub values: std::collections::BTreeMap<String, String>,
}

/// `POST /kb/articles/{id}/render` response body: the article id and the
/// rendered Markdown with every `{{var}}` substitution applied.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct RenderKbArticleResponse {
    pub id: Uuid,
    #[serde(default)]
    pub content: String,
}

/// `KbCategoryResponse` subset. The category grid keys badges/links on
/// `id`, `name`, `slug`, `description`, and `visibility`.
#[derive(Clone, Debug, PartialEq, Deserialize)]
// SPEC-3.15.3: only id and name are required.
pub struct KbCategory {
    pub id: Uuid,
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub parent_id: Option<Uuid>,
    #[serde(default)]
    pub slug: String,
    #[serde(default)]
    pub visibility: String,
    #[serde(default)]
    pub sort_order: i32,
}

/// `KbArticleResponse` subset. Shared by the agent article views and the
/// portal feed (the server returns the same DTO from
/// `GET /api/v1/portal/kb`).
///
/// Reversing an earlier no-fix decision, the header prints who wrote
/// and who last edited the article, so the author and the editor ride
/// along as the display NAMES the server resolves, never as
/// ids. The contact projection carries none of these, so every one
/// defaults, and the page prints attribution only on a staff session.
#[derive(Clone, Debug, PartialEq, Deserialize)]
// SPEC-3.15.4: only id is required, because the contact projection omits fields.
// SPEC-3.15.5: author, editor and company names ride along as resolved names.
pub struct KbArticle {
    pub id: Uuid,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub author_id: Option<Uuid>,
    #[serde(default)]
    pub author_name: Option<String>,
    #[serde(default)]
    pub updated_by_id: Option<Uuid>,
    #[serde(default)]
    pub updated_by_name: Option<String>,
    /// The highest version number, so the history card can mark the row
    /// that is the live article. `0` for a contact read, which never shows
    /// the card.
    #[serde(default)]
    pub current_version: i32,
    #[serde(default)]
    pub slug: String,
    #[serde(default)]
    pub content: String,
    #[serde(default)]
    pub summary: Option<String>,
    #[serde(default)]
    pub category_id: Option<Uuid>,
    #[serde(default)]
    pub visibility: String,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub view_count: i32,
    #[serde(default)]
    pub helpful_count: i32,
    #[serde(default)]
    pub not_helpful_count: i32,
    #[serde(default)]
    pub published_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub tags: Vec<String>,
    /// Companies a `client_specific` article is scoped to; empty
    /// for `public` / `internal`. The article form round-trips this set, and
    /// the portal filter matches on it, so an empty set on a client-specific
    /// article means no client can see it.
    // SPEC-3.15.7: an empty scope hides a client-specific article from everyone.
    #[serde(default)]
    pub company_ids: Vec<Uuid>,
    /// The generic article this one is a company-specific version of, or
    /// `None` for the generic article itself. One level only: a child's
    /// parent is always a top-level article, enforced server-side so the
    /// SPA can trust the invariant and render a flat "Company versions"
    /// list under the parent rather than a tree.
    // SPEC-3.15.6: one level only, a top-level parent.
    #[serde(default)]
    pub parent_article_id: Option<Uuid>,
    /// Server-resolved company display names, one per id in
    /// `company_ids` and in the same order, joined server-side so the
    /// scoped-article reads do not pay for a separate
    /// `/contacts/companies` fetch to turn a UUID into a word.
    /// `Vec::new()` on a server that predates the field; the
    /// `resolve_company_names` fallback still runs.
    #[serde(default)]
    pub company_names: Vec<String>,
    #[serde(default)]
    pub created_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub updated_at: Option<DateTime<Utc>>,
    /// Declared template variables, carried through write + restore so a
    /// `/render` call knows what names it accepts. Empty for an article
    /// that has none, which is how every pre-templating row reads.
    #[serde(default)]
    pub template_variables: Vec<KbTemplateVariable>,
}

/// `KbCommentResponse`: one comment, with its replies nested when
/// it is a root. A deleted comment keeps its place with `deleted: true` and
/// an empty body.
#[derive(Clone, Debug, PartialEq, Deserialize)]
// SPEC-3.15.8: a deleted comment keeps its place with an empty body.
pub struct KbComment {
    pub id: Uuid,
    pub article_id: Uuid,
    #[serde(default)]
    pub parent_id: Option<Uuid>,
    pub author_id: Uuid,
    #[serde(default)]
    pub author_name: String,
    #[serde(default)]
    pub author_avatar_url: Option<String>,
    #[serde(default)]
    pub body: String,
    #[serde(default)]
    pub anchor: Option<serde_json::Value>,
    #[serde(default)]
    pub anchor_version: Option<i32>,
    pub created_at: DateTime<Utc>,
    #[serde(default)]
    pub edited_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub resolved_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub resolved_by_name: Option<String>,
    #[serde(default)]
    pub deleted: bool,
    #[serde(default)]
    pub replies: Vec<KbComment>,
}

/// `POST /kb/articles/{id}/comments`.
#[derive(Clone, Debug, PartialEq, Serialize)]
// SPEC-3.15.9: parent_id and anchor are omitted when None.
pub struct CreateKbCommentRequest {
    pub body: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent_id: Option<Uuid>,
    /// A root's anchor into the rendered text.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub anchor: Option<serde_json::Value>,
}

/// `PUT /kb/comments/{id}`.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct UpdateKbCommentRequest {
    pub body: String,
}

/// `KbArticleTicketRow`: a ticket that references the article,
/// from `GET /kb/articles/{id}/tickets`. `relation` is `source` (opened
/// from the article) or `procedure` (the article says how to work it).
#[derive(Clone, Debug, PartialEq, Deserialize)]
// SPEC-3.15.10: `relation` is `source` or `procedure`.
pub struct KbArticleTicket {
    pub id: Uuid,
    #[serde(default)]
    pub ticket_number: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub status_is_closed: bool,
    #[serde(default)]
    pub priority: Option<String>,
    #[serde(default)]
    pub relation: String,
    #[serde(default)]
    pub updated_at: Option<DateTime<Utc>>,
}

/// `KbArticleVersionResponse` subset for the version-history list.
///
/// A version says who wrote it, what kind of change it was
/// (`create`, `edit`, `restore`), why, and for a restore which version it
/// brought back.
#[derive(Clone, Debug, PartialEq, Deserialize)]
// SPEC-3.15.11: id, article_id and version_number are required.
pub struct KbArticleVersion {
    pub id: Uuid,
    pub article_id: Uuid,
    pub version_number: i32,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub content: String,
    #[serde(default)]
    pub edited_by_name: Option<String>,
    #[serde(default)]
    pub change_note: Option<String>,
    #[serde(default)]
    pub change_kind: String,
    #[serde(default)]
    pub restored_from_version: Option<i32>,
    #[serde(default)]
    pub created_at: Option<DateTime<Utc>>,
}

/// The body of `POST /kb/articles/{id}/versions/{n}/restore`.
#[derive(Clone, Debug, PartialEq, Serialize, Default)]
// SPEC-3.15.12: change_note is omitted when None.
pub struct RestoreKbArticleVersionRequest {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub change_note: Option<String>,
}

/// `KbArticleFeedbackResponse`: returned by the helpful / not_helpful
/// toggle endpoints and by `GET /kb/articles/{id}/vote`, so the detail
/// page can re-render tallies and the caller's current vote without a
/// full article reload.
#[derive(Clone, Debug, PartialEq, Deserialize)]
// SPEC-3.15.13: my_vote is `helpful`, `not_helpful` or None.
pub struct KbArticleFeedback {
    pub id: Uuid,
    #[serde(default)]
    pub helpful_count: i32,
    #[serde(default)]
    pub not_helpful_count: i32,
    /// `"helpful"` | `"not_helpful"` | `null` (null = no vote / cleared).
    #[serde(default)]
    pub my_vote: Option<String>,
}

/// `CreateKbCategoryRequest`. Mirrors the server's create body. `slug` is
/// required server-side; the category form derives one from the name when the
/// author leaves it blank.
#[derive(Clone, Debug, PartialEq, Serialize)]
// SPEC-3.15.14: all six fields always serialize, None as null.
pub struct CreateKbCategoryRequest {
    pub name: String,
    pub slug: String,
    pub description: Option<String>,
    pub parent_id: Option<Uuid>,
    pub visibility: String,
    pub sort_order: i32,
}

/// `UpdateKbCategoryRequest`. Every field is optional; the edit form sends the
/// full set so omitted-vs-cleared is unambiguous (mirrors
/// [`UpdateKbArticleRequest`]).
#[derive(Clone, Debug, PartialEq, Serialize)]
// SPEC-3.15.14: no field is skipped, so the full set is always sent.
pub struct UpdateKbCategoryRequest {
    pub name: Option<String>,
    pub slug: Option<String>,
    pub description: Option<String>,
    pub parent_id: Option<Uuid>,
    pub visibility: Option<String>,
    pub sort_order: Option<i32>,
}

/// `CreateKbArticleRequest`. `slug` is required server-side; the new-article
/// form derives one from the title when the author leaves it blank.
#[derive(Clone, Debug, PartialEq, Serialize)]
// SPEC-3.15.15: parent_article_id and template_variables are omitted when None.
pub struct CreateKbArticleRequest {
    pub title: String,
    pub slug: String,
    pub content: String,
    pub summary: Option<String>,
    pub category_id: Option<Uuid>,
    pub visibility: String,
    pub status: String,
    pub tags: Vec<String>,
    /// Required (non-empty) when `visibility = client_specific`;
    /// `None` for any other visibility, which the server stores as an empty
    /// scope.
    pub company_ids: Option<Vec<Uuid>>,
    /// Sets the generic article this one is a company-specific version of.
    /// `None` leaves the article as a top-level article; server rejects a
    /// grandchild (the parent itself having a parent). The "Create a
    /// company version" affordance on a generic article's detail page
    /// prefills this field via a query string.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent_article_id: Option<Uuid>,
    /// Declared template variables (optional on create). Service-side
    /// validation refuses duplicate names and a default that is not in
    /// a non-empty `allowed_values`; a 422 surfaces inline per row.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub template_variables: Option<Vec<KbTemplateVariable>>,
}

/// One uploaded image, as `POST /kb/articles/{id}/attachments` returns it
/// (image upload).
///
/// Only `url` is read today, and it is the reason the rest is here: the field
/// is relative on purpose, because nothing server-side can know the API base
/// the SPA is talking to. It goes into the Markdown as-is and the browser
/// resolves it against the page.
#[derive(Clone, Debug, PartialEq, Deserialize)]
// SPEC-3.15.17: the relative `url` goes into the Markdown unchanged.
pub struct KbAttachmentResponse {
    pub id: Uuid,
    pub article_id: Uuid,
    pub file_name: String,
    pub mime_type: String,
    pub file_size: i64,
    pub url: String,
}

/// `UpdateKbArticleRequest`. Every field is optional; the edit form sends
/// the full set so omitted-vs-cleared is unambiguous.
#[derive(Clone, Debug, PartialEq, Serialize)]
// SPEC-3.15.16: parent_article_id, change_note and template_variables are omitted when None.
pub struct UpdateKbArticleRequest {
    pub title: Option<String>,
    pub slug: Option<String>,
    pub content: Option<String>,
    pub summary: Option<String>,
    pub category_id: Option<Uuid>,
    pub visibility: Option<String>,
    pub status: Option<String>,
    pub tags: Option<Vec<String>>,
    /// The company scope. `Some(ids)` when the submitted
    /// visibility is `client_specific`; `None` otherwise, since the server
    /// clears the stored scope for any other visibility anyway.
    pub company_ids: Option<Vec<Uuid>>,
    /// Mirror of `KbArticle::parent_article_id`. The edit form sends this
    /// only when the author changed it; `None` on an unchanged edit leaves
    /// the current value in place. Clearing a parent (promoting a child to
    /// a top-level article) is a human move not currently exposed in the
    /// form, so the edit path never sends an explicit clear.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent_article_id: Option<Uuid>,
    /// Why this edit was made; the server stores it on the
    /// version the save creates and drops it when the save creates none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub change_note: Option<String>,
    /// Declared template variables; `Some(vec)` replaces the whole set,
    /// `None` leaves it alone. Service-side validation refuses
    /// duplicates and a default outside a non-empty `allowed_values`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub template_variables: Option<Vec<KbTemplateVariable>>,
}

/// One row of the `/kb/top-ticket-driving-articles` feed used
/// by the KB landing-page widget.
#[derive(Clone, Debug, PartialEq, Deserialize)]
// SPEC-3.15.18: id, title and ticket_count are required.
pub struct TopTicketDrivingArticle {
    pub id: Uuid,
    pub title: String,
    pub ticket_count: i64,
}

/// What the tracked time says a request documented by this article
/// actually takes (`GET /kb/articles/{id}/measured-duration`).
///
/// Every measurement field is `Option` and they move together: an article no
/// request type has tracked time against reports `null`, not zero. Zero
/// minutes would be a measurement ("these take no time"), and rendering that
/// as a confident estimate is worse than the hand-written guess this replaces,
/// so the card treats null as "no data yet" and says so.
#[derive(Clone, Debug, PartialEq, Deserialize)]
// SPEC-3.15.19: null measurements mean "no data yet", never zero.
pub struct ArticleMeasuredDuration {
    /// Start of the window the figure covers. Always present, so the number
    /// is never ambiguous about what it measured.
    pub from: String,
    pub to: String,
    #[serde(default)]
    pub ticket_count: Option<i64>,
    #[serde(default)]
    pub total_minutes: Option<i64>,
    #[serde(default)]
    pub average_minutes: Option<f64>,
}

/// One step of a KB-article execution run against a ticket; mirrors
/// mokosh-server's `KbExecutionStepResponse`. `checked_at` is `None` for
/// an unticked step; `checked_by_name` is the server-resolved display
/// name so the panel never resolves a user id itself.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct KbExecutionStepResponse {
    pub id: Uuid,
    pub execution_id: Uuid,
    pub index: i32,
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub checked_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub checked_by_user_id: Option<Uuid>,
    #[serde(default)]
    pub checked_by_name: Option<String>,
}

/// A full KB-article execution with every step inlined; mirrors
/// `KbExecutionResponse`. Returned by the create endpoint and by the
/// per-execution GET; the list endpoint hands back the lighter
/// [`KbExecutionSummary`] instead.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct KbExecutionResponse {
    pub id: Uuid,
    pub ticket_id: Uuid,
    pub article_id: Uuid,
    #[serde(default)]
    pub article_name: String,
    #[serde(default)]
    pub article_version_id: Option<Uuid>,
    #[serde(default)]
    pub variable_values: std::collections::BTreeMap<String, String>,
    pub started_at: DateTime<Utc>,
    pub started_by_user_id: Uuid,
    #[serde(default)]
    pub started_by_name: String,
    #[serde(default)]
    pub steps: Vec<KbExecutionStepResponse>,
}

/// One row of `GET /tickets/{id}/kb-executions`; mirrors
/// `KbExecutionSummary`. The list is the ticket page's primary KB read
/// (one entry per execution, no step bodies), and the per-execution
/// detail is only fetched when a user expands one.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct KbExecutionSummary {
    pub id: Uuid,
    pub ticket_id: Uuid,
    pub article_id: Uuid,
    #[serde(default)]
    pub article_name: String,
    #[serde(default)]
    pub article_version_id: Option<Uuid>,
    pub started_at: DateTime<Utc>,
    pub started_by_user_id: Uuid,
    #[serde(default)]
    pub started_by_name: String,
    #[serde(default)]
    pub total_steps: i64,
    #[serde(default)]
    pub checked_steps: i64,
}

/// Body of `POST /tickets/{id}/kb-executions`; mirrors
/// `CreateKbExecutionRequest`. `values` carries whatever the modal's
/// `TemplateVariablesPanel` collected for the picked article; the server
/// stamps the execution's step bodies at creation time from those values.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct CreateKbExecutionRequest {
    pub article_id: Uuid,
    pub values: std::collections::BTreeMap<String, String>,
}

/// Body of `PATCH /kb-executions/{id}/steps/{index}`; mirrors
/// `CheckKbExecutionStepRequest`. The server replies with the updated
/// [`KbExecutionStepResponse`], so a round trip returns the recorded
/// checker name and timestamp authoritatively.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct CheckKbExecutionStepRequest {
    pub checked: bool,
}
