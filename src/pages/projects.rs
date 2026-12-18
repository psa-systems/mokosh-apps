//! Project pages

use dioxus::prelude::*;
use serde::Deserialize;

use crate::components::{
    clear_on_edit, use_page_title, Badge, BadgeVariant, Button, ButtonVariant, Card, DataTable,
    ErrorBanner, IconSize, Input, LinkButton, Modal, OverflowActions, PageHeader, PencilIcon,
    PlusIcon, SearchInput, Select, SelectOption, StatCard, Table, TableBody, TableCell,
    TableEmptyRow, TableHead, TableHeader, TableRow, Textarea,
};
use crate::components::{ChangeHistoryEntry, ChangeLine};
// The change-history wording lives in one place now; these were
// three copies across projects, assets and tickets.
use crate::modules::audit::headline;
use crate::utils::{FormGuard, Paginated, Rule};
use crate::Route;

/// A project (`GET /api/v1/projects`). Money/hours are decoded with a
/// number-or-string tolerant reader because the server's `Decimal` wire
/// form depends on rust_decimal's serde feature set.
// SPEC-13.2.6: money and hours decode number-or-string via de_flex_f64
#[derive(Clone, Debug, Deserialize)]
struct RemoteProject {
    id: uuid::Uuid,
    #[serde(default)]
    name: String,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    status: String,
    #[serde(default)]
    company_id: Option<uuid::Uuid>,
    // The owning company's name, resolved server-side in the same query that
    // returns the row ("without an N+1 lookup per project").
    // The list used to fetch /contacts/companies and join on
    // `company_id` instead, which re-derived a name the response already
    // carried and printed "Unknown company" whenever that list was late.
    #[serde(default)]
    company_name: Option<String>,
    #[serde(default)]
    project_manager_id: Option<uuid::Uuid>,
    /// Project-manager display name, resolved by the
    /// server in the same query that returns the row. Lets the detail
    /// page render the owner without joining `project_manager_id` against
    /// the fetched user roster.
    #[serde(default)]
    project_manager_name: Option<String>,
    #[serde(default)]
    start_date: Option<String>,
    #[serde(default)]
    target_end_date: Option<String>,
    #[serde(default, deserialize_with = "de_flex_f64")]
    budget_hours: Option<f64>,
    #[serde(default, deserialize_with = "de_flex_f64")]
    budget_amount: Option<f64>,
    #[serde(default, deserialize_with = "de_flex_f64")]
    actual_hours: Option<f64>,
    #[serde(default, deserialize_with = "de_flex_f64")]
    actual_amount: Option<f64>,
}

/// The projects list's existing wording for a project with no company. Kept
/// as it was: only where the name comes from changed, not the copy.
const NO_COMPANY: &str = "No company";

/// The company shown on a project card, from the name the response carried
/// rather than a client-side join against `/contacts/companies`.
///
/// Free function rather than a closure over a fetched list, which is what it
/// replaces, so the three states it has to tell apart are unit-testable: a
/// name, an id the server could not name, and no company at all.
fn project_company(p: &RemoteProject) -> crate::utils::unresolved_person::CompanyRef {
    crate::utils::unresolved_person::resolve_company(
        "projects.list_company",
        p.company_name.as_deref(),
        p.company_id,
    )
}

/// A task (`GET /api/v1/projects/:id/tasks`).
// SPEC-13.2.6, SPEC-13.2.7: actual_hours is approved-only, logged_hours is all non-rejected
#[derive(Clone, Debug, PartialEq, Deserialize)]
struct RemoteTask {
    id: uuid::Uuid,
    #[serde(default)]
    title: String,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    status_id: Option<uuid::Uuid>,
    /// Server-resolved status display name joined via a
    /// tenant-scoped LEFT JOIN on `task_statuses` (mokosh-server
    /// `TaskResponse::status_name`). Preferred over the shared
    /// `use_task_statuses` cache; `None` on a server that predates the
    /// field or when the LEFT JOIN missed, in which case the cache
    /// lookup still runs.
    #[serde(default)]
    status_name: Option<String>,
    #[serde(default)]
    priority: Option<String>,
    #[serde(default)]
    assigned_to_id: Option<uuid::Uuid>,
    /// Server-resolved assignee display name joined via a
    /// tenant-scoped LEFT JOIN on `users` (mokosh-server
    /// `TaskResponse::assigned_to_name`). Preferred over the roster for
    /// the per-task label.
    #[serde(default)]
    assigned_to_name: Option<String>,
    #[serde(default, deserialize_with = "de_flex_f64")]
    estimated_hours: Option<f64>,
    // Approved-only hours. `logged_hours` is all
    // non-rejected logged time; we show both so logged time is visible
    // before approval.
    #[serde(default, deserialize_with = "de_flex_f64")]
    actual_hours: Option<f64>,
    #[serde(default, deserialize_with = "de_flex_f64")]
    logged_hours: Option<f64>,
    #[serde(default)]
    due_date: Option<String>,
}

/// One change-history entry (`GET /audit-log/entity/tasks/:id`).
/// `changes` carries the before/after values of the touched columns.
#[derive(Clone, Debug, Deserialize)]
struct HistoryEntry {
    #[serde(default)]
    action: String,
    #[serde(default)]
    user_id: Option<uuid::Uuid>,
    /// The actor's display name, sent alongside `user_id` so the
    /// client no longer needs the roster to print it.
    #[serde(default)]
    user_name: Option<String>,
    #[serde(default)]
    changed_fields: Vec<String>,
    #[serde(default)]
    changes: Vec<FieldChange>,
    timestamp: chrono::DateTime<chrono::Utc>,
}

/// The before/after value of one changed column.
#[derive(Clone, Debug, Deserialize)]
struct FieldChange {
    #[serde(default)]
    field: String,
    #[serde(default)]
    old: Option<serde_json::Value>,
    #[serde(default)]
    new: Option<serde_json::Value>,
}

/// A per-tenant task status (`GET /api/v1/task-statuses`).
/// The shared, App-root-cached row, not a page-local fetch shape.
type RemoteTaskStatus = crate::hooks::TaskStatusRow;

/// A user, used to resolve `assigned_to_id` / `project_manager_id` to a name.
/// The shared roster row, not a page-local fetch shape.
type RemoteUser = crate::hooks::UserRow;

/// Resolve a task status id to a (badge colour, label). Completed
/// statuses are green; everything else is blue (in-flight).
// SPEC-13.13.3: badge colour and Unknown fallback
fn task_status_badge(
    statuses: &[RemoteTaskStatus],
    id: &Option<uuid::Uuid>,
) -> (BadgeVariant, String) {
    match (id, id.and_then(|sid| statuses.iter().find(|s| s.id == sid))) {
        (_, Some(s)) if s.is_completed => (BadgeVariant::Green, s.name.clone()),
        (_, Some(s)) => (BadgeVariant::Blue, s.name.clone()),
        // A task row that carries a status id with no matching
        // lookup is an unresolved reference, not an absent status; log it
        // through the shared helper so the "Unknown" placeholder is findable.
        (Some(sid), None) => {
            let _ = crate::utils::unresolved(
                "projects.task_status",
                "task status",
                Some(*sid),
                "Unknown",
            );
            (BadgeVariant::Gray, "Unknown".to_string())
        }
        (None, None) => (BadgeVariant::Gray, "Unknown".to_string()),
    }
}

/// Prefer the server-sent `status_name` for a task row and
/// fall back to the `task_statuses` cache lookup when the server did
/// not join it (older server, or the LEFT JOIN missed). The badge
/// variant still depends on `is_completed`, which is only in the cached
/// row, so a server-sent name with no matching cache row renders as
/// `BadgeVariant::Blue` (in-flight) rather than guessing.
// SPEC-13.13.3: server-sent name wins over the cached name
fn task_status_badge_prefer(
    statuses: &[RemoteTaskStatus],
    id: &Option<uuid::Uuid>,
    sent_name: Option<&str>,
) -> (BadgeVariant, String) {
    let cached = id.and_then(|sid| statuses.iter().find(|s| s.id == sid));
    match (sent_name.map(str::trim).filter(|s| !s.is_empty()), cached) {
        (Some(name), Some(s)) if s.is_completed => (BadgeVariant::Green, name.to_string()),
        // The server named the status, so it is not unresolved;
        // `task_status_badge` would log it as one and draw a Gray "Unknown".
        (Some(name), _) => (BadgeVariant::Blue, name.to_string()),
        (None, _) => task_status_badge(statuses, id),
    }
}

/// Prefer the server-sent `assigned_to_name` for a task row
/// and fall back to the roster lookup when the server did not join it.
/// `Unassigned` still comes from `id.is_none()`; the server-sent name
/// never overrides it.
// SPEC-13.5.21, SPEC-13.13.4: server name, then roster, then Unknown; Unassigned for no id
fn user_name_with_tooltip_prefer(
    users: &[RemoteUser],
    id: &Option<uuid::Uuid>,
    sent_name: Option<&str>,
    surface: &str,
) -> (String, Option<String>) {
    if id.is_none() {
        return ("Unassigned".to_string(), None);
    }
    if let Some(name) = sent_name.map(str::trim).filter(|s| !s.is_empty()) {
        return (name.to_string(), None);
    }
    user_name_with_tooltip(users, id, surface)
}

/// Resolve a user id to a display name plus the tooltip the
/// UI should hang off the element showing it. `None` tooltip means the id
/// was absent (`"Unassigned"`) or resolved cleanly; `Some(title)` is the
/// unresolved-reference hint already keyed through
/// `crate::utils::unresolved`.
fn user_name_with_tooltip(
    users: &[RemoteUser],
    id: &Option<uuid::Uuid>,
    surface: &str,
) -> (String, Option<String>) {
    match id {
        Some(uid) => match users.iter().find(|u| &u.id == uid) {
            Some(u) => (u.full_name.clone(), None),
            None => {
                let shown = "Unknown".to_string();
                let title = crate::utils::unresolved(surface, "user", Some(*uid), &shown);
                (shown, Some(title))
            }
        },
        None => ("Unassigned".to_string(), None),
    }
}

/// The renderable before/after lines for one audit entry.
///
/// `FieldChange` is this page's decoding of the server's `changes` array, so
/// the adapter lives here while the formatting and the drop rule live in
/// `ChangeLine::build`.
fn change_lines(changes: &[FieldChange]) -> Vec<ChangeLine> {
    changes
        .iter()
        .filter_map(|c| ChangeLine::build(&c.field, &c.old, &c.new))
        .collect()
}

/// Resolve a history entry's actor: the server-sent name, then
/// the roster.
// SPEC-13.12.6: server name, roster, Someone, System
fn history_actor(
    users: &[RemoteUser],
    e: &HistoryEntry,
) -> crate::utils::unresolved_person::PersonRef {
    crate::utils::unresolved_person::resolve_person(
        "project_history",
        e.user_name.as_deref(),
        &e.user_id,
        None,
        users,
    )
}

/// Validate an optional `yyyy-mm-dd` date field. Blank is
/// allowed (`Ok`). A non-empty value must parse as a full calendar date within
/// a sane year range. The Due Date inputs are native `<input type="date">`,
/// which only ever emit a valid date or empty, so the real gap this guards is
/// an out-of-range year (e.g. `0007`); the inputs carry matching min/max so
/// the picker rejects it natively too. `label` names the field in the message.
// SPEC-13.5.20: optional date range 2000-2100
fn validate_opt_date(raw: &str, label: &str) -> Result<(), String> {
    // A date has no room for a character that renders as nothing.
    let s = crate::utils::text::clean_strict(raw);
    let s = s.as_str();
    if s.is_empty() {
        return Ok(());
    }
    let d = chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d")
        .map_err(|_| format!("{label} must be a valid date."))?;
    let min = chrono::NaiveDate::from_ymd_opt(2000, 1, 1).unwrap();
    let max = chrono::NaiveDate::from_ymd_opt(2100, 12, 31).unwrap();
    if d < min || d > max {
        return Err(format!("{label} must be between 2000 and 2100."));
    }
    Ok(())
}

/// Insert a date field, sending `null` (leaves the column unchanged under the
/// server's COALESCE update) when the input is blank. Used by the edit forms.
// SPEC-13.11.4, SPEC-13.13.6: blank date goes out as null
fn insert_opt_date(body: &mut serde_json::Map<String, serde_json::Value>, key: &str, v: &str) {
    let v = v.trim();
    body.insert(
        key.to_string(),
        if v.is_empty() {
            serde_json::Value::Null
        } else {
            serde_json::json!(v)
        },
    );
}

/// Insert a numeric field as a JSON number, or `null` when blank/unparseable.
/// Max length for a project name. Mirrors the server's cap so the
/// client rejects over-long names inline instead of waiting for a 422.
// SPEC-13.5.18: project name cap
const PROJECT_NAME_MAX: usize = 80;

/// Maximum project budget amount. Mirrors the server's
/// `DECIMAL(14, 2)` budget columns (12 integer digits) so an over-large amount
/// is rejected inline with a field message instead of overflowing opaquely
/// server-side. Assumed precision; revise if the server column differs.
// SPEC-13.5.18: budget amount cap
const BUDGET_AMOUNT_MAX: f64 = 999_999_999_999.99;

/// Maximum project description length. Caps the textarea client-side
/// so over-long text is blocked inline instead of failing later server-side.
/// Assumed to match the server's project description column; revise if it differs.
// SPEC-13.11.6: browser maxlength only
const PROJECT_DESCRIPTION_MAX: usize = 2000;

/// Validate a project name: required, trimmed, at most
/// [`PROJECT_NAME_MAX`] characters. Returns the trimmed name or an inline
/// error message for the Name field.
// SPEC-13.5.18: name required and capped
fn validate_project_name(raw: &str) -> Result<String, String> {
    let name = raw.trim();
    if name.is_empty() {
        return Err("Project name is required.".to_string());
    }
    if name.chars().count() > PROJECT_NAME_MAX {
        return Err(format!(
            "Project name must be {PROJECT_NAME_MAX} characters or fewer."
        ));
    }
    Ok(name.to_string())
}

/// Validate an optional budget field. Blank -> `Ok(None)`.
/// Otherwise it must be a non-negative number with at most two decimal places
/// (matching the server's `DECIMAL(_, 2)` budget columns). Returns the parsed
/// value or an inline error message for that field. `label` names the field in
/// the message (e.g. "Budget amount").
// SPEC-13.5.18, SPEC-13.11.5: non-negative, 2 decimals, capped; invisibles stripped
fn validate_budget(raw: &str, label: &str) -> Result<Option<f64>, String> {
    // Strip the invisibles so a pasted amount is not reported as
    // "must be a number" for a character the user cannot see.
    let s = crate::utils::text::clean_strict(raw);
    let s = s.as_str();
    if s.is_empty() {
        return Ok(None);
    }
    let value: f64 = s
        .parse()
        .map_err(|_| format!("{label} must be a number."))?;
    if !value.is_finite() || value < 0.0 {
        return Err(format!("{label} must not be negative."));
    }
    if value > BUDGET_AMOUNT_MAX {
        return Err(format!("{label} must be at most {BUDGET_AMOUNT_MAX:.2}."));
    }
    if let Some((_, frac)) = s.split_once('.') {
        if frac.trim_end_matches('0').len() > 2 {
            return Err(format!("{label} must have at most 2 decimal places."));
        }
    }
    Ok(Some(value))
}

/// Validate the optional Budget Hours field. Blank -> `Ok(None)`.
/// Accepts decimal hours or `H:MM` (reusing the Log Time parser) and requires a
/// value greater than zero. Distinguishes a well-formed but out-of-range value
/// (e.g. `-9`, `0`) from genuinely non-numeric input, so a negative number is
/// no longer misreported as "must be a number".
// SPEC-13.5.18, SPEC-13.11.5: positive hours; negative reported as out of range
fn validate_budget_hours(raw: &str) -> Result<Option<f64>, String> {
    // Same as `validate_budget`; the H:MM parser is ASCII-only.
    let s = crate::utils::text::clean_strict(raw);
    let s = s.as_str();
    if s.is_empty() {
        return Ok(None);
    }
    match crate::utils::duration::parse_input_to_hours(s) {
        Some(h) if h > 0.0 => Ok(Some(h)),
        // The parser accepts 0, but a budget of zero hours is out of range.
        Some(_) => Err("Budget hours must be greater than 0.".to_string()),
        // The parser rejects negatives by returning `None`; a value that parses
        // once its leading '-' is stripped is a negative number (out of range),
        // not malformed.
        None if is_negative_duration(s) => Err("Budget hours must be greater than 0.".to_string()),
        None => Err("Budget hours must be a number (2.5) or H:MM (1:30).".to_string()),
    }
}

/// True when `s` is a well-formed duration prefixed with a minus sign (e.g.
/// `-9`, `-2.5`, `-1:30`): a negative number rather than malformed input.
fn is_negative_duration(s: &str) -> bool {
    s.strip_prefix('-')
        .map(str::trim)
        .and_then(crate::utils::duration::parse_input_to_hours)
        .is_some()
}

/// Insert a UUID-bearing field as its string form, or `null` when blank.
fn insert_opt_uuid(body: &mut serde_json::Map<String, serde_json::Value>, key: &str, v: &str) {
    let v = v.trim();
    body.insert(
        key.to_string(),
        if v.is_empty() {
            serde_json::Value::Null
        } else {
            serde_json::json!(v)
        },
    );
}

/// One-decimal hours, or "-" when absent.
/// Hours left on the budget, or `None` with no budget to subtract
/// from. `budget_hours.unwrap_or(0.0) - logged` showed a negative Remaining
/// beside an Estimated of "-".
fn remaining_hours(budget_hours: Option<f64>, logged: f64) -> Option<f64> {
    budget_hours.map(|b| b - logged)
}

/// Money left on the budget, or `None` with no budget to subtract from.
/// Same contract as `remaining_hours`, for the Budget card's money figure.
fn remaining_money(budget: Option<f64>, spent: f64) -> Option<f64> {
    budget.map(|b| b - spent)
}

/// Whether the list is narrowed by a search or a status, which is
/// what decides between "no projects yet" and "nothing matches".
fn filters_active(search: &str, status: &str) -> bool {
    !search.trim().is_empty() || !status.is_empty()
}

fn fmt_hours(v: Option<f64>) -> String {
    match v {
        Some(n) => format!("{n:.1}"),
        None => "-".to_string(),
    }
}

/// Deserialize an optional `Decimal`-ish field that may arrive as a JSON
/// number, a string, or null.
// SPEC-13.2.6: number, string or null
fn de_flex_f64<'de, D>(d: D) -> Result<Option<f64>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Ok(match Option::<serde_json::Value>::deserialize(d)? {
        Some(serde_json::Value::Number(n)) => n.as_f64(),
        Some(serde_json::Value::String(s)) => s.parse().ok(),
        _ => None,
    })
}

/// (badge colour, label) for a project status.
// SPEC-13.10.3: project status badge mapping
fn status_badge(status: &str) -> (BadgeVariant, &'static str) {
    match status {
        "active" => (BadgeVariant::Green, "Active"),
        "on_hold" => (BadgeVariant::Yellow, "On Hold"),
        "completed" => (BadgeVariant::Blue, "Completed"),
        "cancelled" => (BadgeVariant::Gray, "Cancelled"),
        "planning" => (BadgeVariant::Gray, "Planning"),
        _ => (BadgeVariant::Gray, "Unknown"),
    }
}

// Money formatting is centralized in `crate::utils::money`.
use crate::utils::money::format_money_f64;

/// Rows per page on the project list, sent to the server.
// SPEC-13.3.1: 25 rows per page
const PER_PAGE: usize = 25;

/// "Feb 28, 2025" from an ISO date string; raw string on parse failure,
/// "-" when absent.
fn fmt_date(s: &Option<String>) -> String {
    match s {
        Some(d) => chrono::NaiveDate::parse_from_str(d, "%Y-%m-%d")
            .map(|nd| nd.format("%b %-d, %Y").to_string())
            .unwrap_or_else(|_| d.clone()),
        None => "-".to_string(),
    }
}

/// Project list page
/// The tenant-wide totals behind the stat cards, from
/// `GET /projects/summary`. Counts are keyed by `projects.status`,
/// and a status no project holds is absent rather than zero, so every read
/// below defaults.
#[derive(Clone, Debug, Deserialize, Default)]
// SPEC-13.10.4: absent status counts as zero
struct ProjectSummary {
    #[serde(default)]
    counts_by_status: std::collections::BTreeMap<String, i64>,
    /// Money crosses the wire as a string; parsed once here for the formatter.
    #[serde(default)]
    total_budget: String,
}

#[component]
// SPEC-13.1.15: project list page
pub fn ProjectListPage() -> Element {
    use_page_title("Projects");
    let auth = crate::hooks::use_auth();
    let can_write = use_memo(move || auth.read().can_write());
    let mut search = use_signal(String::new);
    let mut page = use_signal(|| 1usize);
    let mut status_filter = use_signal(String::new);

    let status_options = vec![
        SelectOption::new("", "All Statuses"),
        SelectOption::new("planning", "Planning"),
        SelectOption::new("active", "Active"),
        SelectOption::new("on_hold", "On Hold"),
        SelectOption::new("completed", "Completed"),
        SelectOption::new("cancelled", "Cancelled"),
    ];

    // Scope to one company when a context card's "View All" passes
    // `?company_id=<uuid>`.
    // `/projects` is this page's PRIMARY resource; via
    // use_remote_resource a failed load while the server is down renders the
    // honest unavailable state below instead of an empty grid with zero stat
    // counts, and auto-refetches on reconnect. The query-param subscription
    // stays inside the fetcher.
    // One page at a time, with the search and status filter sent to
    // the server. This used to fetch every project so the browser
    // could filter them, which was correct and unbounded. The search is `q`
    // (without it, moving the filter here would have left the box
    // filtering whichever page was loaded and calling that the whole answer).
    //
    // Every reactive input is read INSIDE the closure, so the resource
    // subscribes to it: a value captured outside would leave this
    // serving page 1 for ever while the footer label changed.
    // Debounce the search dependency so a burst of keystrokes
    // fires one full-page refetch per pause in typing rather than one per
    // keystroke.
    // SPEC-13.6.1: 300 ms search debounce
    let search_debounced = crate::hooks::use_debounced_signal(search, 300);
    // `use_remote_resource` folds a failure while the server is
    // reachable into an empty page (its documented contract), which this list
    // then called "No projects yet". The fetcher records the failure here so
    // the page can say it could not load instead.
    let mut list_error = use_signal(String::new);
    let projects_resource = crate::hooks::use_remote_resource(move || {
        let q = search_debounced.read().trim().to_string();
        let status = status_filter.read().clone();
        let current_page = (*page.read()).max(1);
        async move {
            // SPEC-13.6.3, SPEC-13.6.4, SPEC-13.10.5: tenant generation; page, status, q and company_id sent to the server
            let _gen = crate::hooks::fetch::active_tenant_generation();
            let mut path = format!("/projects?page={current_page}&per_page={PER_PAGE}");
            if let Some(company_id) = crate::utils::url::current_query_param("company_id") {
                path.push_str(&format!("&company_id={company_id}"));
            }
            if !status.is_empty() {
                path.push_str(&format!("&status={status}"));
            }
            if !q.is_empty() {
                path.push_str(&format!(
                    "&q={}",
                    crate::utils::url::encode_uri_component(&q)
                ));
            }
            // Contact-first bearer selection so a signed-in
            // contact sees only their Company's projects.
            // SPEC-13.4.10: contact bearer first
            let result =
                crate::hooks::fetch::api::get_authed_any::<Paginated<RemoteProject>>(&path).await;
            match &result {
                Ok(_) => list_error.set(String::new()),
                Err(e) => {
                    tracing::error!("project list load failed: {e}");
                    list_error.set(e.clone());
                }
            }
            result
        }
    });
    // The stat cards are tenant-wide totals, so they come from the
    // server's aggregate rather than from the rows on screen. They
    // used to be computed from the fetched projects, which meant they reported
    // one page as soon as a tenant had more than one.
    // SPEC-13.5.17, SPEC-13.6.3: summary failure is logged
    let summary_resource = use_resource(|| async {
        let _gen = crate::hooks::fetch::active_tenant_generation();
        crate::hooks::fetch::api::get_authed::<ProjectSummary>("/projects/summary")
            .await
            .inspect_err(|e| tracing::error!("project summary load failed: {e}"))
            .ok()
    });
    // Primary resource unavailable (failed while the server is
    // flagged down) -> explicit outage body. Placed after every hook.
    // SPEC-13.5.17: unreachable server shows the unavailable state
    if projects_resource.is_unavailable() {
        return rsx! {
            crate::components::ContentUnavailable { title: "Projects".to_string() }
        };
    }
    let is_loading = projects_resource.is_loading();
    let page_envelope = projects_resource.value_or_default();
    let total = page_envelope.meta.total as usize;
    let projects: Vec<RemoteProject> = page_envelope.data;

    // Tenant-wide totals from `/projects/summary`, not from the rows
    // on screen. Counting the fetched page reported one page as the tenant.
    // SPEC-13.10.4: stat counts from the summary
    let summary_snapshot = summary_resource.read_unchecked().clone();
    // A failed summary shows "-" on every card, not 0 and $0.00,
    // which read as a tenant with no projects.
    let summary_failed = matches!(summary_snapshot, Some(None));
    let summary = summary_snapshot.flatten().unwrap_or_default();
    let count_of = |status: &str| {
        summary
            .counts_by_status
            .get(status)
            .copied()
            .unwrap_or_default() as usize
    };
    let active = count_of("active");
    let on_hold = count_of("on_hold");
    let completed = count_of("completed");
    let total_value: f64 = summary.total_budget.parse().unwrap_or_default();
    // Normalize negative zero (and tiny negatives that round to zero) so the card
    // shows "$0" instead of "$-0".
    let total_value = if total_value.round() == 0.0 {
        0.0
    } else {
        total_value
    };
    // Route through the shared formatter so the stat matches the
    // project card / budget panel ($1,234.00) instead of a bare $1234.
    // SPEC-13.10.4: total budget through the shared formatter
    let total_value_label = format_money_f64(Some(total_value));
    let stat = |value: String| {
        if summary_failed {
            "-".to_string()
        } else {
            value
        }
    };
    let list_failed = !list_error.read().is_empty();
    let narrowed = filters_active(&search.read(), &status_filter.read());

    rsx! {
        PageHeader {
            title: "Projects",
            subtitle: "Manage projects and track progress",
            actions: rsx! {
                if can_write() {
                    LinkButton {
                        to: Route::ProjectNew {},
                            variant: ButtonVariant::Primary,
                            PlusIcon { size: IconSize::Small, class: "mr-2".to_string() }
                            "New Project"
                        }
                }
            },
        }

        // Scope indicator.
        crate::components::ContextFilterBanner {
            scope: crate::components::ContextFilterScope::Projects,
        }

        // Stats
        div { class: "grid grid-cols-1 gap-5 sm:grid-cols-2 lg:grid-cols-4 mb-6",
            StatCard { label: "Active Projects", value: stat(active.to_string()) }
            StatCard { label: "On Hold", value: stat(on_hold.to_string()) }
            StatCard { label: "Completed", value: stat(completed.to_string()) }
            StatCard { label: "Total Budget", value: stat(total_value_label) }
        }

        // De-boxed. Search + type controls sit directly on the
        // page; the surrounding Card was much larger than the controls it held.
        div { class: "mb-6",
            div { class: "flex flex-col sm:flex-row gap-4",
                div { class: "flex-1",
                    SearchInput {
                        value: search.read().clone(),
                        placeholder: "Search projects…",
                        oninput: move |e: FormEvent| {
                            // SPEC-13.10.5: page resets on search change
                            search.set(e.value());
                            page.set(1);
                        },
                    }
                }
                Select {
                    name: "status",
                    options: status_options,
                    value: status_filter.read().clone(),
                    onchange: move |e: FormEvent| {
                        // SPEC-13.10.5: page resets on status change
                        status_filter.set(e.value());
                        page.set(1);
                    },
                }
            }
        }

        // The cards and the pager are gapped; an absent pager adds no space.
        div { class: "space-y-6",
            if is_loading {
                // Card-grid skeleton matching the populated layout,
                // instead of a bare "Loading projects…" line.
                crate::components::CardGridSkeleton {}
            // SPEC-13.10.6: empty states
            } else if list_failed {
                ErrorBanner { "Could not load projects." }
            } else if projects.is_empty() {
                if !narrowed {
                    crate::components::EmptyState {
                        title: "No projects yet".to_string(),
                        description: "Create your first project to plan and track work.".to_string(),
                        actions: rsx! {
                            if can_write() {
                                LinkButton {
                                    to: Route::ProjectNew {},
                                        variant: ButtonVariant::Primary,
                                        PlusIcon { size: IconSize::Small, class: "mr-2".to_string() }
                                        "New Project"
                                    }
                            }
                        },
                    }
                } else {
                    // "Clear filters" affordance on the projects list.
                    crate::components::EmptyState {
                        title: "No projects match the current filters".to_string(),
                        description: "Adjust the filters above, or clear them to see every project again.".to_string(),
                        actions: rsx! {
                            Button {
                                variant: ButtonVariant::Secondary,
                                onclick: move |_| {
                                    search.set(String::new());
                                    status_filter.set(String::new());
                                    page.set(1);
                                },
                                "Clear filters"
                            }
                        },
                    }
                }
            } else {
                // Project cards
                div { class: "grid grid-cols-1 md:grid-cols-2 lg:grid-cols-3 gap-6",
                    for p in projects.iter() {
                        {
                            let (variant, label) = status_badge(&p.status);
                            // SPEC-13.10.1: company line from the response name
                            let company = project_company(p);
                            let cname = company.text(NO_COMPANY).to_string();
                            let cname_title = company.tooltip().map(str::to_string);
                            // SPEC-13.10.2: budget used percentage and bar colour
                            let util = match (p.actual_amount, p.budget_amount) {
                                (Some(a), Some(b)) if b > 0.0 => {
                                    Some(((a / b) * 100.0).clamp(0.0, 100.0).round() as u32)
                                }
                                _ => None,
                            };
                            let bar_color = match util {
                                Some(u) if u >= 90 => "bg-red-600",
                                Some(u) if u >= 75 => "bg-yellow-500",
                                Some(_) => "bg-green-600",
                                None => "bg-gray-400", // theme-guard-allow: neutral status-bar fill, sibling of red/yellow/green
                            };
                            let due = fmt_date(&p.target_end_date);
                            let due_iso = p.target_end_date.clone().unwrap_or_default();
                            let budget = format_money_f64(p.budget_amount);
                            let pid = p.id.to_string();
                            rsx! {
                                Link {
                                    key: "{pid}",
                                    to: Route::ProjectDetail { id: pid.clone() },
                                    Card {
                                        class: "hover:shadow-lg transition-shadow cursor-pointer",
                                        // The project's name is what this
                                        // card is about, and its status badge is the
                                        // heading-row control.
                                        title: p.name.clone(),
                                        subtitle: cname.clone(),
                                        subtitle_title: cname_title.clone(),
                                        actions: rsx! {
                                            Badge { variant, "{label}" }
                                        },

                                        // Budget utilization (actual vs budget)
                                        div { class: "mb-4",
                                            div { class: "flex justify-between text-sm mb-1",
                                                span { class: "text-muted", "Budget used" }
                                                if let Some(u) = util {
                                                    span { class: "font-medium text-content", "{u}%" }
                                                } else {
                                                    span { class: "text-subtle", "n/a" }
                                                }
                                            }
                                            div { class: "w-full bg-surface-2 rounded-full h-2",
                                                div {
                                                    class: "{bar_color} h-2 rounded-full transition-all",
                                                    style: "width: {util.unwrap_or(0)}%",
                                                }
                                            }
                                        }

                                        // Footer info
                                        div { class: "flex justify-between text-sm",
                                            div {
                                                span { class: "text-muted", "Due: " }
                                                span { class: "text-content",
                                                    if due_iso.is_empty() {
                                                        "{due}"
                                                    } else {
                                                        time { datetime: "{due_iso}", "{due}" }
                                                    }
                                                }
                                            }
                                            div {
                                                span { class: "text-muted", "Budget: " }
                                                span { class: "font-medium text-content", "{budget}" }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }

            // The list is a card grid, not a DataTable, so it gets the
            // standalone pager rather than the table's built-in one. `total` is
            // the server's count of every match, not of the cards above it.
            // SPEC-13.10.5: pager from the server's total
            crate::components::Pagination {
                current_page: (*page.read()).max(1),
                total_items: total,
                per_page: PER_PAGE,
                onpagechange: move |p| page.set(p),
                bordered: false,
            }
        }
    }
}

/// New project page
#[component]
// SPEC-13.11.1: project create page
pub fn ProjectNewPage() -> Element {
    use_page_title("New Project");
    let name = use_signal(String::new);
    // Pre-fill `company` from the URL so the Company detail
    // "New Project" CTA lands on a form already scoped to that company.
    let mut company =
        // SPEC-13.11.1: company pre-fill from the URL
        use_signal(|| crate::utils::url::current_query_param("company_id").unwrap_or_default());
    // `company` holds the selected company UUID; CompanyPicker reports
    // the display name back here so the autocomplete renders the chosen company.
    let mut company_name = use_signal(String::new);
    let mut description = use_signal(String::new);
    let budget_amount = use_signal(String::new);
    let budget_hours = use_signal(String::new);
    // New Project lacked the status / dates / manager fields the
    // Edit modal exposes, so every project was born as "planning" and
    // needed a follow-up edit. These signals make Create field-symmetric
    // with Edit; "planning" stays the default to preserve existing
    // behaviour for users who don't change the dropdown.
    let mut status = use_signal(|| "planning".to_string());
    let mut project_manager = use_signal(String::new);
    let mut start_date = use_signal(String::new);
    let mut target_end_date = use_signal(String::new);
    let mut is_submitting = use_signal(|| false);
    let mut error = use_signal(String::new);
    // Per-field inline validation errors.
    let mut name_err = use_signal(String::new);
    let mut amount_err = use_signal(String::new);
    let mut hours_err = use_signal(String::new);

    // Company is chosen via the shared autocomplete CompanyPicker
    // (same component as Ticket/Contact/Asset/Contract), which fetches and
    // filters its own list, so this form no longer builds a native Select.
    let company_picker_selected_id: Option<String> =
        if uuid::Uuid::parse_str(company.read().as_str()).is_ok() {
            Some(company.read().clone())
        } else {
            None
        };

    // N/A because this is a blank create form with no PRIMARY
    // fetched entity to gate on. `users_resource` below is a SECONDARY
    // dropdown lookup (Project Manager options) that keeps degrading to a
    // default. There is no honest "content" to swap for ContentUnavailable;
    // instead the write control (Create Project) is disabled while the
    // server is unreachable.
    // Users list for the Project Manager Select. Same endpoint
    // and shape the Edit modal uses on the detail page.
    // Shared roster cache, not a per-page fetch.
    let users_resource = crate::hooks::use_user_roster(true);
    let users = users_resource.read_unchecked().clone().unwrap_or_default();
    let mut manager_options = vec![SelectOption::new("", "Unassigned")];
    manager_options.extend(
        users
            .iter()
            .map(|u| SelectOption::new(u.id.to_string(), u.full_name.clone())),
    );

    // Same status set the Edit modal offers, kept inline here
    // because there is no tenant-configurable project-status lookup.
    let status_options = vec![
        SelectOption::new("planning", "Planning"),
        SelectOption::new("active", "Active"),
        SelectOption::new("on_hold", "On Hold"),
        SelectOption::new("completed", "Completed"),
        SelectOption::new("cancelled", "Cancelled"),
    ];

    let err = error.read().clone();
    // Block the create submit while the server is unreachable.
    let can_mutate = crate::hooks::use_can_mutate();
    let auth = crate::hooks::use_auth();
    let can_write = use_memo(move || auth.read().can_write());
    // The page is a create form, so any non-empty field is a user edit.
    // The company pre-fill from the URL is a seed, not an edit, so skip it.
    // Guard both hosts' unsaved-changes prompts (SPEC-4.46; the in-app
    // router transition piece MAPPS-1380 asked for is out of scope here,
    // SPEC-4.46.7).
    let dirty = use_memo(move || {
        !name.read().is_empty()
            || !description.read().is_empty()
            || !budget_amount.read().is_empty()
            || !budget_hours.read().is_empty()
            || *status.read() != "planning"
            || !project_manager.read().is_empty()
            || !start_date.read().is_empty()
            || !target_end_date.read().is_empty()
    });
    crate::hooks::use_unsaved_guard(dirty.into());
    // Whole page is a mutation surface; hide for ReadOnly after every hook has run.
    if !can_write() {
        return rsx! {};
    }

    rsx! {
        PageHeader {
            title: "New Project",
            subtitle: "Create a new project",
            // Every create form gets a breadcrumb trail back
            // to its parent list so the user can bail out without
            // hitting the browser back button (which would otherwise
            // trigger the unsaved-changes guard on a dirty
            // form for no good reason).
            breadcrumbs: rsx! {
                crate::components::Breadcrumbs {
                    items: vec![
                        crate::components::BreadcrumbItem {
                            label: "Projects".to_string(),
                            route: Some(Route::ProjectList {}),
                        },
                        crate::components::BreadcrumbItem {
                            label: "New Project".to_string(),
                            route: None,
                        },
                    ],
                }
            },
        }

        Card {
            form {
                class: "space-y-6",
                onsubmit: move |e: FormEvent| {
                    e.prevent_default();
                    error.set(String::new());
                    name_err.set(String::new());
                    amount_err.set(String::new());
                    hours_err.set(String::new());
                    let company_id = company.read().clone();
                    let desc = description.read().clone();
                    // Collect every client-validation failure on
                    // the same submit instead of early-returning on the
                    // first one. The user previously had to fix one error,
                    // resubmit, then discover the next; now the form
                    // reports every offending field at once. Per-field
                    // signals still drive the inline error rendering and
                    // the styled red border.
                    // SPEC-13.5.18: collect every field error before blocking
                    let project_name_res = validate_project_name(&name.read());
                    let amount_res = validate_budget(&budget_amount.read(), "Budget amount");
                    let hours_res = validate_budget_hours(&budget_hours.read());
                    let mut hit_blank = false;
                    if let Err(ref msg) = project_name_res {
                        name_err.set(msg.clone());
                        hit_blank = true;
                    }
                    if let Err(ref msg) = amount_res {
                        amount_err.set(msg.clone());
                        hit_blank = true;
                    }
                    if let Err(ref msg) = hours_res {
                        hours_err.set(msg.clone());
                        hit_blank = true;
                    }
                    if hit_blank {
                        // The per-field validators above already
                        // populated every inline slot; the shared guard only
                        // adds focus-first, landing on the first invalid field
                        // in field order (Name, then Budget Amount, then Hours).
                        let mut guard = FormGuard::new();
                        guard.note_invalid(Some(if project_name_res.is_err() {
                            "name"
                        } else if amount_res.is_err() {
                            "budget_amount"
                        } else {
                            "budget_hours"
                        }));
                        guard.blocked();
                        return;
                    }
                    let project_name = project_name_res.unwrap();
                    let amount = amount_res.unwrap();
                    let hours: Option<f64> = hours_res.unwrap();
                    is_submitting.set(true);
                    // Snapshot the new fields so the spawn
                    // doesn't reach back into the signal layer. Status
                    // is always sent (defaulting to "planning" if the
                    // user somehow cleared the Select); the rest go
                    // in only when non-empty so the server doesn't see
                    // an empty-string masquerading as a UUID/date.
                    let status_v = {
                        let s = status.read().trim().to_string();
                        if s.is_empty() {
                            "planning".to_string()
                        } else {
                            s
                        }
                    };
                    let manager_v = project_manager.read().trim().to_string();
                    let start_v = start_date.read().trim().to_string();
                    let end_v = target_end_date.read().trim().to_string();
                    spawn(async move {
                        #[cfg(feature = "app")]
                        {
                            // SPEC-13.11.1, SPEC-13.8.2, SPEC-13.3.6: create body; optional fields only when set
                            let mut body = serde_json::json!({
                                "name": project_name,
                                "description": desc,
                                "status": status_v,
                            });
                            if !company_id.is_empty() {
                                body["company_id"] = serde_json::json!(company_id);
                            }
                            if let Some(a) = amount {
                                body["budget_amount"] = serde_json::json!(a);
                            }
                            if let Some(h) = hours {
                                body["budget_hours"] = serde_json::json!(h);
                            }
                            if !manager_v.is_empty() {
                                body["project_manager_id"] =
                                    serde_json::json!(manager_v);
                            }
                            if !start_v.is_empty() {
                                body["start_date"] = serde_json::json!(start_v);
                            }
                            if !end_v.is_empty() {
                                body["target_end_date"] = serde_json::json!(end_v);
                            }
                            match crate::hooks::fetch::api::post_authed_typed::<
                                    serde_json::Value,
                                    _,
                                >("/projects", &body)
                                .await
                            {
                                Ok(_) => {
                                    dioxus::prelude::navigator().push(Route::ProjectList {});
                                }
                                Err(err) => {
                                    // Route server-side field errors
                                    // onto their inline fields so the cue
                                    // persists after a failed submit; unmatched
                                    // fields or a non-422 failure fall back to
                                    // the top-of-form banner.
                                    // SPEC-13.11.2: server field errors to inline slots, rest to the banner
                                    let fields = err.field_errors();
                                    if fields.is_empty() {
                                        error
                                            .set(format!(
                                                "Could not create project: {}",
                                                err.user_message(),
                                            ));
                                    } else {
                                        let mut leftover = Vec::new();
                                        for fe in fields {
                                            match fe.field.as_str() {
                                                "name" => name_err.set(fe.message.clone()),
                                                "budget_amount" => {
                                                    amount_err.set(fe.message.clone())
                                                }
                                                "budget_hours" => {
                                                    hours_err.set(fe.message.clone())
                                                }
                                                _ => leftover.push(fe.message.clone()),
                                            }
                                        }
                                        if !leftover.is_empty() {
                                            error.set(leftover.join("; "));
                                        }
                                    }
                                }
                            }
                        }
                        is_submitting.set(false);
                    });
                },

                if !err.is_empty() {
                    ErrorBanner { "{err}" }
                }

                crate::components::Input {
                    name: "name",
                    label: "Project Name",
                    placeholder: "Enter project name",
                    required: true,
                    value: name.read().clone(),
                    error: name_err(),
                    oninput: clear_on_edit(name, name_err),
                }

                // Autocomplete CompanyPicker (with inline create),
                // matching the Ticket/Contact/Asset/Contract forms. Company
                // is optional on a project, so `required` is false.
                crate::components::CompanyPicker {
                    value: company_name.read().clone(),
                    selected_id: company_picker_selected_id,
                    required: false,
                    allow_inline_create: true,
                    onselect: move |(id, name): (String, String)| {
                        company.set(id);
                        company_name.set(name);
                    },
                    onclear: move |_| {
                        company.set(String::new());
                        company_name.set(String::new());
                    },
                }

                crate::components::Textarea {
                    name: "description",
                    label: "Description",
                    placeholder: "Project description…",
                    rows: 4,
                    maxlength: PROJECT_DESCRIPTION_MAX as i64,
                    value: description.read().clone(),
                    oninput: move |e: FormEvent| description.set(e.value()),
                }

                // Status + project manager row, matching the
                // Edit modal's layout so the Create flow doesn't force
                // an immediate follow-up edit just to set these.
                div { class: "grid grid-cols-1 gap-6 sm:grid-cols-2",
                    Select {
                        name: "status",
                        label: "Status",
                        options: status_options,
                        value: status.read().clone(),
                        onchange: move |e: FormEvent| status.set(e.value()),
                    }
                    Select {
                        name: "project_manager_id",
                        label: "Project Manager",
                        options: manager_options.clone(),
                        value: project_manager.read().clone(),
                        onchange: move |e: FormEvent| project_manager.set(e.value()),
                    }
                }

                // Start + target end dates. Optional; blank
                // leaves them unset on the server.
                div { class: "grid grid-cols-1 gap-6 sm:grid-cols-2",
                    crate::components::DateField {
                        name: "start_date",
                        label: "Start Date",
                        value: start_date.read().clone(),
                        oninput: move |e: FormEvent| start_date.set(e.value()),
                    }
                    crate::components::DateField {
                        name: "target_end_date",
                        label: "Target End Date",
                        value: target_end_date.read().clone(),
                        oninput: move |e: FormEvent| target_end_date.set(e.value()),
                    }
                }

                div { class: "grid grid-cols-1 gap-6 sm:grid-cols-2",
                    crate::components::Input {
                        name: "budget_amount",
                        label: "Budget Amount ($)",
                        r#type: "number",
                        min: "0".to_string(),
                        max: BUDGET_AMOUNT_MAX.to_string(),
                        placeholder: "0.00",
                        value: budget_amount.read().clone(),
                        error: amount_err(),
                        oninput: clear_on_edit(budget_amount, amount_err),
                    }
                    crate::components::Input {
                        name: "budget_hours",
                        label: "Budget Hours",
                        // Free-text so H:MM (e.g. "1:30") can be typed; a
                        // type="number" input blocks the colon.
                        r#type: "text",
                        placeholder: "2, 2.5, or 1:30",
                        help: "Decimal hours or H:MM.",
                        value: budget_hours.read().clone(),
                        error: hours_err(),
                        oninput: clear_on_edit(budget_hours, hours_err),
                    }
                }

                div { class: "flex justify-end space-x-3",
                    LinkButton {
                        to: Route::ProjectList {}, variant: ButtonVariant::Secondary, "Cancel" }
                    Button {
                        r#type: "submit",
                        variant: ButtonVariant::Primary,
                        // SPEC-13.11.3, SPEC-13.4.9: loading and unreachable-server gating
                        loading: *is_submitting.read(),
                        // No writes while the server is down.
                        disabled: !can_mutate,
                        title: (!can_mutate).then(|| "Can't create a project while the server is unreachable".to_string()),
                        "Create Project"
                    }
                }
            }
        }
    }
}

/// Project detail page
#[derive(Props, Clone, PartialEq)]
pub struct ProjectDetailPageProps {
    pub id: String,
}

#[component]
// SPEC-13.1.16: project detail page
pub fn ProjectDetailPage(props: ProjectDetailPageProps) -> Element {
    // Resolve once for the whole render pass (the "Edited" line
    // plus the change-history rows below), not once per timestamp.
    let tz = crate::utils::datetime::user_timezone();
    let pref = crate::utils::datetime::user_format_pref();
    let id_for_project = props.id.clone();
    // The fetched project is this detail page's PRIMARY resource
    // (tasks / statuses / users / history are secondary lookups that keep
    // degrading to defaults). Kept as a hand-rolled use_resource because the
    // edit / checklist flows call `.restart()`; `.ok()` preserves a failed
    // load so an outage renders ContentUnavailable instead of a blank detail.
    // Subscribe to reachability so it auto-refetches on reconnect.
    // SPEC-13.12.1, SPEC-13.6.4: detail load is logged and tracks reachability
    let project_resource = use_resource(move || {
        let id = id_for_project.clone();
        async move {
            let _gen = crate::hooks::fetch::active_tenant_generation();
            let _reachable = crate::hooks::use_server_reachable();
            crate::hooks::fetch::api::get_authed::<RemoteProject>(&format!("/projects/{id}"))
                .await
                .inspect_err(|e| tracing::error!("project detail load failed for {id}: {e}"))
                .ok()
        }
    });
    let id_for_tasks = props.id.clone();
    // SPEC-13.12.10: failed task load is logged, then empty
    let mut tasks_resource = use_resource(move || {
        let id = id_for_tasks.clone();
        async move {
            let _gen = crate::hooks::fetch::active_tenant_generation();
            // Keep a failure apart from an empty list, so the
            // table says "Could not load tasks." instead of "No tasks yet."
            crate::hooks::fetch::api::get_all_authed::<RemoteTask>(&format!("/projects/{id}/tasks"))
                .await
                .inspect_err(|e| tracing::error!("project task load failed for {id}: {e}"))
                .ok()
        }
    });
    // Shared task-statuses cache, not a per-page fetch.
    // Mut so the Add Task button can restart the cache on open and
    // pick up a row created out-of-band.
    // SPEC-13.7.9: statuses and roster come from the shared hooks
    let mut statuses_resource = crate::hooks::use_task_statuses(true);
    // Shared roster cache, not a per-page fetch.
    let users_resource = crate::hooks::use_user_roster(true);

    // Project-edit modal state.
    let mut show_proj_modal = use_signal(|| false);
    let mut pe_name = use_signal(String::new);
    let mut pe_description = use_signal(String::new);
    let mut pe_status = use_signal(String::new);
    let mut pe_start = use_signal(String::new);
    let mut pe_due = use_signal(String::new);
    let mut pe_budget_amount = use_signal(String::new);
    let mut pe_budget_hours = use_signal(String::new);
    let mut pe_manager = use_signal(String::new);
    let mut pe_submitting = use_signal(|| false);
    let mut pe_error = use_signal(String::new);
    // Per-field inline validation errors for the edit modal.
    let mut pe_name_err = use_signal(String::new);
    let mut pe_amount_err = use_signal(String::new);
    let mut pe_hours_err = use_signal(String::new);

    // Task-edit modal state. `selected_task` is `Some` while the
    // modal is open for that task; the form and per-task history live in the
    // shared `TaskEditModal` component.
    let mut selected_task = use_signal(|| None::<RemoteTask>);
    // The project's own change history (who/when + before/after).
    let id_for_proj_history = props.id.clone();
    // SPEC-13.12.10, SPEC-13.7.8: project audit log, failure logged then empty
    let project_history_resource = use_resource(move || {
        let id = id_for_proj_history.clone();
        async move {
            let _gen = crate::hooks::fetch::active_tenant_generation();
            crate::hooks::fetch::api::get_all_authed::<HistoryEntry>(&format!(
                "/audit-log/entity/projects/{id}"
            ))
            .await
            .inspect_err(|e| tracing::error!("project change history load failed for {id}: {e}"))
            .ok()
        }
    });

    let snapshot = project_resource.read_unchecked().clone();
    let is_loading = snapshot.is_none();
    // `Some(None)` means the project fetch failed (distinct from
    // `None` still-loading). Used for the outage early return after all hooks.
    let fetch_failed = matches!(&snapshot, Some(None));
    let project = snapshot.flatten();
    // A cancelled project does not accept new items. Gate the
    // add-task control once the project has loaded, using the same literal
    // the status badge/filter/edit selects use ("cancelled").
    // SPEC-13.12.8: cancelled project takes no new tasks
    let is_cancelled = project
        .as_ref()
        .map(|p| p.status == "cancelled")
        .unwrap_or(false);
    let tasks_snapshot = tasks_resource.read_unchecked().clone();
    let tasks_loading = tasks_snapshot.is_none();
    let tasks_failed = matches!(tasks_snapshot, Some(None));
    let tasks = tasks_snapshot.flatten().unwrap_or_default();
    let statuses = statuses_resource
        .read_unchecked()
        .clone()
        .unwrap_or_default();
    let users = users_resource.read_unchecked().clone().unwrap_or_default();
    let project_history_snapshot = project_history_resource.read_unchecked().clone();
    let project_history_failed = matches!(project_history_snapshot, Some(None));
    let project_history = project_history_snapshot.flatten().unwrap_or_default();
    // "Edited" marker for the project Overview: most recent recorded edit.
    // SPEC-13.12.5: Edited marker from the first update entry
    let project_edited = project_history
        .iter()
        .find(|e| e.action == "update")
        .map(|e| {
            let who = history_actor(&users, e);
            let when = crate::utils::datetime::fmt_user_dt_in(
                e.timestamp,
                pref.as_deref(),
                tz,
                Some("%b %-d, %Y %H:%M"),
            );
            let who_class = if who.is_system() { "italic" } else { "" };
            let who_text = who.text().to_string();
            let who_tooltip = who.tooltip().unwrap_or_default().to_string();
            rsx! {
                "Edited {when} by "
                span { class: "{who_class}", title: "{who_tooltip}", "{who_text}" }
            }
        });
    let proj_status_options = vec![
        SelectOption::new("planning", "Planning"),
        SelectOption::new("active", "Active"),
        SelectOption::new("on_hold", "On Hold"),
        SelectOption::new("completed", "Completed"),
        SelectOption::new("cancelled", "Cancelled"),
    ];

    // Add Task modal state.
    let mut show_task_modal = use_signal(|| false);
    let mut t_title = use_signal(String::new);
    let mut t_status = use_signal(String::new);
    let mut t_priority = use_signal(|| "medium".to_string());
    let mut t_estimated = use_signal(String::new);
    let mut t_due = use_signal(String::new);
    let mut t_assignee = use_signal(String::new);
    let mut t_submitting = use_signal(|| false);
    let mut t_error = use_signal(String::new);
    // Per-field inline validation slots for the Add Task modal.
    let mut t_title_err = use_signal(String::new);
    let mut t_status_err = use_signal(String::new);

    let mut status_options = vec![SelectOption::new("", "Select a status")];
    status_options.extend(
        statuses
            .iter()
            .map(|s| SelectOption::new(s.id.to_string(), s.name.clone())),
    );
    let priority_options = vec![
        SelectOption::new("low", "Low"),
        SelectOption::new("medium", "Medium"),
        SelectOption::new("high", "High"),
        SelectOption::new("critical", "Critical"),
    ];
    let mut assignee_options = vec![SelectOption::new("", "Unassigned")];
    assignee_options.extend(
        users
            .iter()
            .map(|u| SelectOption::new(u.id.to_string(), u.full_name.clone())),
    );
    let t_err = t_error.read().clone();
    let id_for_create = props.id.clone();

    // Detail-page Delete, wired to the existing
    // `DELETE /projects/{id}` endpoint (parity with Company/Contract).
    let navigator = use_navigator();
    let mut deleting = use_signal(|| false);
    let id_for_delete = props.id.clone();

    // The Delete button opens the styled ConfirmDialog; the
    // actual DELETE fires from `on_confirm_delete` when confirmed.
    let mut confirming_delete = use_signal(|| false);
    // The server's reason for refusing this delete.
    let mut delete_error = use_signal(String::new);

    // SPEC-13.12.7, SPEC-13.6.5: delete guarded against double submit
    let on_confirm_delete = move |_: ()| {
        if *deleting.read() {
            return;
        }
        let id = id_for_delete.clone();
        deleting.set(true);
        delete_error.set(String::new());
        spawn(async move {
            #[cfg(feature = "app")]
            {
                let path = format!("/projects/{id}");
                // Report the refusal instead of discarding it. The
                // old `.is_ok()` closed the dialog on failure and said nothing,
                // so a server that declined and a button that did nothing
                // looked identical.
                match crate::hooks::fetch::api::delete_authed(&path).await {
                    // SPEC-13.12.7, SPEC-13.5.19, SPEC-13.8.2, SPEC-13.3.6: success toast; failure shows the server reason
                    Ok(()) => {
                        crate::hooks::toast::push_toast(
                            crate::components::AlertType::Success,
                            "Project deleted.",
                        );
                        confirming_delete.set(false);
                        navigator.push(Route::ProjectList {});
                    }
                    Err(err) => delete_error.set(err),
                }
            }
            deleting.set(false);
        });
    };

    // SPEC-13.12.2: page title fallbacks
    let header_title = match project.as_ref() {
        Some(p) if !p.name.trim().is_empty() => p.name.clone(),
        Some(_) => format!("Project {}", props.id),
        None if is_loading => "Loading…".to_string(),
        None => "Project".to_string(),
    };
    use_page_title(header_title.clone());

    // Primary resource failed while the server is flagged down ->
    // honest outage body (keeps nav + banner) instead of the "could not load"
    // card. Placed after every hook so the hook order stays fixed. A failure
    // while still reachable (a 4xx) keeps the inline card below. `can_mutate`
    // disables the Add Task / Edit / Delete / save controls while down.
    let reachable = crate::hooks::use_server_reachable();
    let can_mutate = crate::hooks::use_can_mutate();
    let auth = crate::hooks::use_auth();
    let can_write = use_memo(move || auth.read().can_write());
    // SPEC-13.12.1: unreachable server shows the unavailable state
    if fetch_failed && !reachable {
        return rsx! {
            crate::components::ContentUnavailable { title: header_title.clone() }
        };
    }

    // Progress from task completion (per-tenant statuses flag the "done"
    // columns via is_completed).
    let total_tasks = tasks.len();
    let completed_tasks = tasks
        .iter()
        .filter(|t| {
            t.status_id
                .and_then(|sid| statuses.iter().find(|s| s.id == sid))
                .map(|s| s.is_completed)
                .unwrap_or(false)
        })
        .count();
    // `checked_div` yields None on a zero divisor, which is the same "no
    // tasks means no progress" answer the explicit guard gave.
    // SPEC-13.12.3: percent of completed tasks, zero with no tasks
    let progress = (completed_tasks * 100)
        .checked_div(total_tasks)
        .unwrap_or(0) as u32;

    rsx! {
        crate::components::ConfirmDialog {
            open: confirming_delete(),
            title: "Delete project".to_string(),
            // SPEC-13.9.5: irreversible-delete wording
            message: "Delete this project? This cannot be undone.".to_string(),
            confirm_text: "Delete".to_string(),
            cancel_text: "Cancel".to_string(),
            destructive: true,
            error: delete_error.read().clone(),
            loading: *deleting.read(),
            onconfirm: on_confirm_delete,
            oncancel: move |_| {
                if !*deleting.read() {
                    confirming_delete.set(false);
                    delete_error.set(String::new());
                }
            },
        }
        PageHeader {
            title: "{header_title}",
            // A route back to the list, matching ContractDetailPage.
            breadcrumbs: rsx! {
                crate::components::Breadcrumbs {
                    items: crate::components::detail_breadcrumbs("Projects", Route::ProjectList {}, &header_title),
                }
            },
            actions: rsx! {
              // Collapse the Edit/Delete/Add cluster into a
              // `...` menu on narrow screens instead of letting four
              // buttons overflow the header row.
              OverflowActions {
                LinkButton {
                    to: Route::ProjectTasks { id: props.id.clone() }, variant: ButtonVariant::Secondary, "View Tasks" }
                if can_write() {
                Button {
                    variant: ButtonVariant::Primary,
                    // Disable on a cancelled project so the Add
                    // Task modal cannot be opened; the native tooltip and the
                    // banner below explain why.
                    // Also disable while the server is unreachable.
                    // SPEC-13.12.8, SPEC-13.4.9: cancelled and unreachable gating
                    disabled: is_cancelled || !can_mutate,
                    title: if is_cancelled {
                        Some("This project is cancelled and does not accept new tasks.".to_string())
                    } else if !can_mutate {
                        Some("Can't add a task while the server is unreachable".to_string())
                    } else {
                        None
                    },
                    onclick: move |_| {
                        if is_cancelled {
                            return;
                        }
                        t_error.set(String::new());
                        // Refresh the shared task-statuses cache so a
                        // row created in another session or by a
                        // sibling (admin page, API client, test harness)
                        // appears in the Status select without a page
                        // reload.
                        // SPEC-13.12.8: refresh the status cache on open
                        statuses_resource.restart();
                        show_task_modal.set(true);
                    },
                    PlusIcon { size: IconSize::Small, class: "mr-2".to_string() }
                    "Add Task"
                }
                if let Some(p) = project.clone() {
                    Button {
                        variant: ButtonVariant::Secondary,
                        // No edits while the server is down.
                        disabled: !can_mutate,
                        title: (!can_mutate).then(|| "Can't edit while the server is unreachable".to_string()),
                        onclick: move |_| {
                            pe_name.set(p.name.clone());
                            pe_description.set(p.description.clone().unwrap_or_default());
                            pe_status.set(p.status.clone());
                            pe_start.set(p.start_date.clone().unwrap_or_default());
                            pe_due.set(p.target_end_date.clone().unwrap_or_default());
                            pe_budget_amount
                                .set(p.budget_amount.map(|v| v.to_string()).unwrap_or_default());
                            pe_budget_hours.set(
                                p.budget_hours
                                    .map(crate::utils::duration::fmt_input_hours)
                                    .unwrap_or_default(),
                            );
                            pe_manager.set(
                                p.project_manager_id.map(|v| v.to_string()).unwrap_or_default(),
                            );
                            pe_error.set(String::new());
                            show_proj_modal.set(true);
                        },
                        PencilIcon { size: IconSize::Small, class: "mr-2".to_string() }
                        "Edit"
                    }
                }
                Button {
                    variant: ButtonVariant::Danger,
                    loading: *deleting.read(),
                    // No deletes while the server is down.
                    disabled: !can_mutate,
                    title: (!can_mutate).then(|| "Can't delete while the server is unreachable".to_string()),
                    onclick: move |_| {
                        if !*deleting.read() {
                            confirming_delete.set(true);
                        }
                    },
                    "Delete"
                }
                }
              }
            },
        }

        if is_loading {
            crate::components::DetailSkeleton {}
        } else if project.is_none() {
            Card {
                ErrorBanner { "Could not load this project." }
            }
        } else {
            {
                let p = project.clone().unwrap();
                let (status_variant, status_label) = status_badge(&p.status);
                // The server's own `project_manager_name`
                // first, then this page's roster, then the
                // unresolved hint.
                //
                // Through the shared helper, with the roster this
                // component already loaded. The precedence used to be spelled
                // out again here and handed `&[]`, so the fallback could
                // never resolve anybody and every project whose manager the
                // server had not joined read "Unknown" while the name sat in
                // `users`. The helper is where that order lives, and the task
                // assignee below has always used it.
                // SPEC-13.5.21: project manager through the shared helper with the loaded roster
                let (pm, pm_title) = user_name_with_tooltip_prefer(
                    &users,
                    &p.project_manager_id,
                    p.project_manager_name.as_deref(),
                    "projects.project_manager",
                );
                let spent = p.actual_amount.unwrap_or(0.0);
                let budget = p.budget_amount.unwrap_or(0.0);
                // SPEC-13.12.4: remaining budget, absent when no budget is set
                let remaining = remaining_money(p.budget_amount, spent);
                let util = if budget > 0.0 {
                    ((spent / budget) * 100.0).clamp(0.0, 100.0).round() as u32
                } else {
                    0
                };
                let logged_h = p.actual_hours.unwrap_or(0.0);
                // SPEC-13.12.4: remaining hours
                let remaining_h = remaining_hours(p.budget_hours, logged_h);
                let description = p.description.clone().filter(|d| !d.trim().is_empty());
                rsx! {
                    div { class: "grid grid-cols-1 @5xl:grid-cols-3 gap-6",
                        // Main content
                        div { class: "@5xl:col-span-2 space-y-6",
                            Card {
                                title: "Overview",
                                // Explain why the Add Task control is
                                // disabled so the state reads as intentional.
                                if is_cancelled {
                                    div { class: "mb-4 px-3 py-2 rounded-md text-sm bg-surface-2 text-muted",
                                        "This project is cancelled. Adding tasks is disabled."
                                    }
                                }
                                if let Some(d) = description {
                                    // Render Markdown (sanitized).
                                    // task-list checkboxes are clickable - toggling
                                    // flips the source marker and persists.
                                    {
                                        let d_src = d.clone();
                                        let pid = props.id.clone();
                                        rsx! {
                                            crate::components::Markdown {
                                                content: d,
                                                // Toggling a checklist item persists a
                                                // PUT, so make the checkboxes non-interactive while
                                                // the server is unreachable (no silent failed write).
                                                // SPEC-13.12.9, SPEC-13.4.9: checkboxes inert while the server is unreachable
                                                interactive: can_mutate && can_write(),
                                                on_toggle: move |i: usize| {
                                                    // SPEC-13.12.9: no-op when the index does not exist
                                                    let Some(new_desc) =
                                                        crate::utils::markdown::toggle_task(&d_src, i)
                                                    else {
                                                        return;
                                                    };
                                                    let pid = pid.clone();
                                                    let mut pr = project_resource;
                                                    let mut phr = project_history_resource;
                                                    spawn(async move {
                                                        let body = serde_json::json!({ "description": new_desc });
                                                        match crate::hooks::fetch::api::put_authed::<serde_json::Value, _>(
                                                                &format!("/projects/{pid}"),
                                                                &body,
                                                            )
                                                            .await
                                                        {
                                                            Ok(_) => {
                                                                pr.restart();
                                                                phr.restart();
                                                            }
                                                            Err(e) => {
                                                                crate::hooks::push_toast(
                                                                    crate::components::AlertType::Error,
                                                                    // SPEC-13.5.19, SPEC-13.6.7: failure toast, project still restarted
                                                                    format!("Could not update checklist: {e}"),
                                                                );
                                                                pr.restart();
                                                            }
                                                        }
                                                    });
                                                },
                                            }
                                        }
                                    }
                                } else {
                                    p { class: "text-sm text-subtle italic", "No description provided." }
                                }
                                if let Some(m) = project_edited.clone() {
                                    p { class: "text-xs text-subtle italic mt-3", {m} }
                                }
                            }
                            Card { title: "Tasks",
                                ProjectTaskTable {
                                    tasks: tasks.clone(),
                                    statuses: statuses.clone(),
                                    users: users.clone(),
                                    is_loading: tasks_loading,
                                    load_failed: tasks_failed,
                                    onselect: move |t| selected_task.set(Some(t)),
                                }
                            }
                        }

                        // Sidebar
                        div { class: "space-y-6",
                            Card { title: "Details",
                                dl { class: "space-y-4",
                                    div { class: "flex justify-between",
                                        dt { class: "text-sm text-muted", "Status" }
                                        dd { Badge { variant: status_variant, "{status_label}" } }
                                    }
                                    div { class: "flex justify-between",
                                        dt { class: "text-sm text-muted", "Progress" }
                                        dd { class: "text-sm font-medium",
                                            "{progress}% ({completed_tasks}/{total_tasks} tasks)"
                                        }
                                    }
                                    div { class: "flex justify-between",
                                        dt { class: "text-sm text-muted", "Start Date" }
                                        dd { class: "text-sm",
                                            if let Some(start_iso) = p.start_date.clone() {
                                                time { datetime: "{start_iso}", "{fmt_date(&p.start_date)}" }
                                            } else {
                                                "{fmt_date(&p.start_date)}"
                                            }
                                        }
                                    }
                                    div { class: "flex justify-between",
                                        dt { class: "text-sm text-muted", "Due Date" }
                                        dd { class: "text-sm",
                                            if let Some(due_iso) = p.target_end_date.clone() {
                                                time { datetime: "{due_iso}", "{fmt_date(&p.target_end_date)}" }
                                            } else {
                                                "{fmt_date(&p.target_end_date)}"
                                            }
                                        }
                                    }
                                    div { class: "flex justify-between",
                                        dt { class: "text-sm text-muted", "Project Manager" }
                                        if let Some(ref t) = pm_title {
                                            dd { class: "text-sm", title: "{t}", "{pm}" }
                                        } else {
                                            dd { class: "text-sm", "{pm}" }
                                        }
                                    }
                                }
                            }
                            Card { title: "Budget",
                                div { class: "space-y-3",
                                    div { class: "flex justify-between",
                                        span { class: "text-sm text-muted", "Total Budget" }
                                        span { class: "font-medium", "{format_money_f64(p.budget_amount)}" }
                                    }
                                    div { class: "flex justify-between",
                                        span { class: "text-sm text-muted", "Spent" }
                                        span { class: "font-medium text-green-600 dark:text-green-400", "{format_money_f64(p.actual_amount)}" }
                                    }
                                    div { class: "flex justify-between",
                                        span { class: "text-sm text-muted", "Remaining" }
                                        span { class: "font-medium", "{format_money_f64(remaining)}" }
                                    }
                                    div { class: "w-full bg-surface-2 rounded-full h-2 mt-2",
                                        div { class: "bg-green-600 h-2 rounded-full", style: "width: {util}%" }
                                    }
                                }
                            }
                            Card { title: "Time",
                                div { class: "space-y-3",
                                    div { class: "flex justify-between",
                                        span { class: "text-sm text-muted", "Estimated" }
                                        span { class: "font-medium", "{fmt_hours(p.budget_hours)} h" }
                                    }
                                    div { class: "flex justify-between",
                                        span { class: "text-sm text-muted", "Logged" }
                                        span { class: "font-medium", "{fmt_hours(p.actual_hours)} h" }
                                    }
                                    div { class: "flex justify-between",
                                        span { class: "text-sm text-muted", "Remaining" }
                                        span { class: "font-medium", "{fmt_hours(remaining_h)} h" }
                                    }
                                }
                            }
                            // The project's own change history.
                            Card { title: "Change History",
                                if project_history_failed {
                                    p { class: "text-sm text-red-600 dark:text-red-400", "Could not load the change history." }
                                } else if project_history.is_empty() {
                                    p { class: "text-sm text-subtle italic", "No edits yet." }
                                } else {
                                    div { class: "space-y-3 text-sm",
                                        // SPEC-13.1.16, SPEC-13.12.6: 20 most recent entries
                                        for e in project_history.iter().take(20) {
                                            {
                                                let who = history_actor(&users, e);
                                                rsx! {
                                            ChangeHistoryEntry {
                                                key: "{e.timestamp}",
                                                headline: headline(&e.action, &e.changed_fields),
                                                who: who.text().to_string(),
                                                who_tooltip: who.tooltip().unwrap_or_default().to_string(),
                                                who_muted: who.is_system(),
                                                when: crate::utils::datetime::fmt_user_dt_in(
                                                    e.timestamp,
                                                    pref.as_deref(),
                                                    tz,
                                                    Some("%b %-d, %Y %H:%M"),
                                                ),
                                                when_iso: e.timestamp.to_rfc3339(),
                                                changes: change_lines(&e.changes),
                                            }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }

        Modal {
            open: *show_task_modal.read(),
            title: "Add Task",
            size: crate::components::ModalSize::Medium,
            onclose: move |_| show_task_modal.set(false),
            footer: rsx! {
                Button {
                    variant: ButtonVariant::Secondary,
                    onclick: move |_| show_task_modal.set(false),
                    "Cancel"
                }
                Button {
                    variant: ButtonVariant::Primary,
                    loading: *t_submitting.read(),
                    // No task creation while the server is down.
                    disabled: !can_mutate,
                    // SPEC-13.4.9: unreachable-server gating
                    title: (!can_mutate).then(|| "Can't create a task while the server is unreachable".to_string()),
                    onclick: move |_| {
                        t_error.set(String::new());
                        // Validate Title + Status through the shared
                        // guard so both surface at once in their own inline
                        // slots and the first invalid is focused, instead of
                        // the old single top-of-modal banner that showed only
                        // the first failure.
                        let mut guard = FormGuard::new();
                        let title = t_title.read().trim().to_string();
                        t_title_err
                            .set(guard.field("task_title", &title, "Title", &[Rule::Required]));
                        let status_id = t_status.read().clone();
                        t_status_err.set(guard.field(
                            "task_status",
                            &status_id,
                            "Status",
                            &[Rule::Required],
                        ));
                        // SPEC-13.5.20: title and status required, both shown at once
                        if guard.blocked() {
                            return;
                        }
                        let priority = t_priority.read().clone();
                        let est_raw = t_estimated.read().trim().to_string();
                        let due = t_due.read().clone();
                        let assignee = t_assignee.read().clone();
                        // Reject a partial/invalid due date.
                        // SPEC-13.5.20: due date range
                        if let Err(e) = validate_opt_date(&due, "Due date") {
                            t_error.set(e);
                            return;
                        }
                        // Accept decimal hours or H:MM, reusing
                        // the Log Time parser; estimated_hours is stored as
                        // fractional hours, so parse straight to hours.
                        let est: Option<f64> = if est_raw.is_empty() {
                            None
                        } else {
                            match crate::utils::duration::parse_input_to_hours(&est_raw) {
                                Some(h) => Some(h),
                                None => {
                                    t_error.set(
                                        // SPEC-13.5.20: estimate as number or H:MM
                                        "Estimated hours must be a number (2.5) or H:MM (1:30)."
                                            .to_string(),
                                    );
                                    return;
                                }
                            }
                        };
                        let id = id_for_create.clone();
                        t_submitting.set(true);
                        let mut tr = tasks_resource;
                        spawn(async move {
                            #[cfg(feature = "app")]
                            {
                                // SPEC-13.13.1, SPEC-13.8.2, SPEC-13.3.6: Add Task body; optional fields only when set
                                let mut body = serde_json::json!({
                                    "title": title,
                                    "status_id": status_id,
                                    "priority": priority,
                                });
                                if let Some(e) = est {
                                    body["estimated_hours"] = serde_json::json!(e);
                                }
                                if !due.is_empty() {
                                    body["due_date"] = serde_json::json!(due);
                                }
                                if !assignee.is_empty() {
                                    body["assigned_to_id"] = serde_json::json!(assignee);
                                }
                                let path = format!("/projects/{id}/tasks");
                                match crate::hooks::fetch::api::post_authed::<serde_json::Value, _>(
                                        &path,
                                        &body,
                                    )
                                    .await
                                {
                                    Ok(_) => {
                                        t_title.set(String::new());
                                        t_estimated.set(String::new());
                                        t_due.set(String::new());
                                        t_assignee.set(String::new());
                                        show_task_modal.set(false);
                                        // SPEC-13.13.1, SPEC-13.6.7: tasks resource restarted
                                        tr.restart();
                                    }
                                    Err(e) => {
                                        // SPEC-13.13.1: failure keeps the modal open
                                        t_error.set(format!("Could not create task: {e}"));
                                    }
                                }
                            }
                            t_submitting.set(false);
                        });
                    },
                    "Create Task"
                }
            },
            div { class: "space-y-4",
                if !t_err.is_empty() {
                    ErrorBanner { "{t_err}" }
                }
                crate::components::Input {
                    name: "task_title",
                    label: "Title",
                    placeholder: "Task title",
                    required: true,
                    rules: vec![Rule::Required],
                    error: t_title_err.read().clone(),
                    value: t_title.read().clone(),
                    oninput: move |e: FormEvent| {
                        t_title_err.set(String::new());
                        t_title.set(e.value());
                    },
                }
                Select {
                    name: "task_status",
                    label: "Status",
                    required: true,
                    options: status_options,
                    rules: vec![Rule::Required],
                    error: t_status_err.read().clone(),
                    value: t_status.read().clone(),
                    onchange: move |e: FormEvent| {
                        t_status_err.set(String::new());
                        t_status.set(e.value());
                    },
                }
                Select {
                    name: "task_priority",
                    label: "Priority",
                    options: priority_options,
                    value: t_priority.read().clone(),
                    onchange: move |e: FormEvent| t_priority.set(e.value()),
                }
                Select {
                    name: "task_assignee",
                    label: "Assignee",
                    options: assignee_options,
                    value: t_assignee.read().clone(),
                    onchange: move |e: FormEvent| t_assignee.set(e.value()),
                }
                div { class: "grid grid-cols-1 gap-4 sm:grid-cols-2",
                    crate::components::Input {
                        name: "task_est",
                        label: "Estimated Hours",
                        // Free-text so H:MM (e.g. "1:30") can be typed; a
                        // type="number" input blocks the colon.
                        r#type: "text",
                        placeholder: "2, 2.5, or 1:30",
                        help: "Decimal hours or H:MM.",
                        value: t_estimated.read().clone(),
                        oninput: move |e: FormEvent| t_estimated.set(e.value()),
                    }
                    crate::components::DateField {
                        name: "task_due",
                        label: "Due Date",
                        value: t_due.read().clone(),
                        oninput: move |e: FormEvent| t_due.set(e.value()),
                    }
                }
            }
        }

        // Project-edit modal.
        {
            let mut proj_res = project_resource;
            let mut proj_hist_res = project_history_resource;
            let save_id = props.id.clone();
            // SPEC-13.11.4, SPEC-13.6.5: project edit guarded against double submit
            let on_save = move |_| {
                if pe_submitting() {
                    return;
                }
                pe_error.set(String::new());
                pe_name_err.set(String::new());
                pe_amount_err.set(String::new());
                pe_hours_err.set(String::new());
                // Per-field client validation mirrors the server rules.
                // Accumulate every failure (each into its own inline
                // slot) instead of returning on the first, then add focus-first
                // via the shared guard. The bespoke validators stay - they
                // parse-and-return the values the request body needs.
                let name_res = validate_project_name(&pe_name());
                let amount_res = validate_budget(&pe_budget_amount(), "Budget amount");
                // Budget hours: accept decimal or H:MM. Blank
                // leaves it unset; out-of-range or malformed values error
                // inline with distinct messages.
                let hours_res = validate_budget_hours(&pe_budget_hours());
                let mut hit = false;
                if let Err(ref msg) = name_res {
                    pe_name_err.set(msg.clone());
                    hit = true;
                }
                if let Err(ref msg) = amount_res {
                    pe_amount_err.set(msg.clone());
                    hit = true;
                }
                if let Err(ref msg) = hours_res {
                    pe_hours_err.set(msg.clone());
                    hit = true;
                }
                if hit {
                    let mut guard = FormGuard::new();
                    guard.note_invalid(Some(if name_res.is_err() {
                        "pe-name"
                    } else if amount_res.is_err() {
                        "pe-budget-amount"
                    } else {
                        "pe-budget-hours"
                    }));
                    guard.blocked();
                    return;
                }
                let project_name = name_res.unwrap();
                let amount = amount_res.unwrap();
                let hours: Option<f64> = hours_res.unwrap();
                let save_id = save_id.clone();
                spawn(async move {
                    pe_submitting.set(true);
                    // SPEC-13.11.4: edit body; blank optional values go out as null
                    let mut body = serde_json::Map::new();
                    body.insert("name".into(), serde_json::json!(project_name));
                    body.insert("description".into(), serde_json::json!(pe_description()));
                    body.insert("status".into(), serde_json::json!(pe_status()));
                    insert_opt_date(&mut body, "start_date", &pe_start());
                    insert_opt_date(&mut body, "target_end_date", &pe_due());
                    body.insert(
                        "budget_amount".into(),
                        amount.map_or(serde_json::Value::Null, |a| serde_json::json!(a)),
                    );
                    body.insert(
                        "budget_hours".into(),
                        hours.map_or(serde_json::Value::Null, |h| serde_json::json!(h)),
                    );
                    insert_opt_uuid(&mut body, "project_manager_id", &pe_manager());
                    let body = serde_json::Value::Object(body);
                    match crate::hooks::fetch::api::put_authed_typed::<serde_json::Value, _>(
                        &format!("/projects/{save_id}"),
                        &body,
                    )
                    .await
                    {
                        Ok(_) => {
                            pe_submitting.set(false);
                            show_proj_modal.set(false);
                            // SPEC-13.6.7: project and history resources restarted
                            proj_res.restart();
                            proj_hist_res.restart();
                        }
                        Err(err) => {
                            pe_submitting.set(false);
                            // Route server-side field errors onto
                            // their inline fields so the cue persists after a
                            // failed submit; unmatched fields or a non-422
                            // failure fall back to the modal's banner.
                            // SPEC-13.11.4: server field errors to inline slots, rest to the modal banner
                            let fields = err.field_errors();
                            if fields.is_empty() {
                                pe_error.set(err.user_message());
                            } else {
                                let mut leftover = Vec::new();
                                for fe in fields {
                                    match fe.field.as_str() {
                                        "name" => pe_name_err.set(fe.message.clone()),
                                        "budget_amount" => {
                                            pe_amount_err.set(fe.message.clone())
                                        }
                                        "budget_hours" => {
                                            pe_hours_err.set(fe.message.clone())
                                        }
                                        _ => leftover.push(fe.message.clone()),
                                    }
                                }
                                if !leftover.is_empty() {
                                    pe_error.set(leftover.join("; "));
                                }
                            }
                        }
                    }
                });
            };
            let mut pm_options = vec![SelectOption::new("", "Unassigned")];
            pm_options.extend(
                users
                    .iter()
                    .map(|u| SelectOption::new(u.id.to_string(), u.full_name.clone())),
            );
            rsx! {
                Modal {
                    open: show_proj_modal(),
                    title: "Edit Project",
                    size: crate::components::ModalSize::Large,
                    onclose: move |_| show_proj_modal.set(false),
                    footer: rsx! {
                        Button {
                            variant: ButtonVariant::Secondary,
                            onclick: move |_| show_proj_modal.set(false),
                            "Cancel"
                        }
                        Button {
                            variant: ButtonVariant::Primary,
                            loading: pe_submitting(),
                            // No save while the server is down.
                            disabled: !can_mutate,
                            title: (!can_mutate).then(|| "Can't save while the server is unreachable".to_string()),
                            onclick: on_save,
                            "Save Changes"
                        }
                    },
                    div { class: "space-y-4",
                        if !pe_error().is_empty() {
                            p { class: "text-sm text-red-600 dark:text-red-400", "{pe_error}" }
                        }
                        Input {
                            name: "pe-name",
                            label: "Name",
                            required: true,
                            value: "{pe_name}",
                            error: pe_name_err(),
                            oninput: clear_on_edit(pe_name, pe_name_err),
                        }
                        Textarea {
                            name: "pe-description",
                            label: "Description",
                            rows: 4,
                            maxlength: PROJECT_DESCRIPTION_MAX as i64,
                            value: "{pe_description}",
                            oninput: move |e: FormEvent| pe_description.set(e.value()),
                        }
                        div { class: "grid grid-cols-1 sm:grid-cols-2 gap-4",
                            Select {
                                name: "pe-status",
                                label: "Status",
                                options: proj_status_options.clone(),
                                value: "{pe_status}",
                                onchange: move |e: FormEvent| pe_status.set(e.value()),
                            }
                            Select {
                                name: "pe-manager",
                                label: "Project Manager",
                                options: pm_options.clone(),
                                value: "{pe_manager}",
                                onchange: move |e: FormEvent| pe_manager.set(e.value()),
                            }
                        }
                        div { class: "grid grid-cols-1 sm:grid-cols-2 gap-4",
                            crate::components::DateField {
                                name: "pe-start",
                                label: "Start Date",
                                value: "{pe_start}",
                                oninput: move |e: FormEvent| pe_start.set(e.value()),
                            }
                            crate::components::DateField {
                                name: "pe-due",
                                label: "Target End Date",
                                value: "{pe_due}",
                                oninput: move |e: FormEvent| pe_due.set(e.value()),
                            }
                        }
                        div { class: "grid grid-cols-1 sm:grid-cols-2 gap-4",
                            Input {
                                name: "pe-budget-amount",
                                label: "Budget Amount",
                                r#type: "number",
                                min: "0".to_string(),
                                max: BUDGET_AMOUNT_MAX.to_string(),
                                value: "{pe_budget_amount}",
                                error: pe_amount_err(),
                                oninput: clear_on_edit(pe_budget_amount, pe_amount_err),
                            }
                            Input {
                                name: "pe-budget-hours",
                                label: "Budget Hours",
                                // Free-text for H:MM input.
                                r#type: "text",
                                placeholder: "2, 2.5, or 1:30",
                                help: "Decimal hours or H:MM.",
                                value: "{pe_budget_hours}",
                                error: pe_hours_err(),
                                oninput: clear_on_edit(pe_budget_hours, pe_hours_err),
                            }
                        }
                    }
                }
            }
        }

        // Task edit modal: the shared TaskEditModal is mounted
        // only while a task is selected; it owns the form + change history.
        if let Some(task) = selected_task() {
            TaskEditModal {
                task,
                statuses: statuses.clone(),
                users: users.clone(),
                onclose: move |_| selected_task.set(None),
                onsaved: move |_| {
                    selected_task.set(None);
                    tasks_resource.restart();
                },
                ondeleted: move |_| {
                    selected_task.set(None);
                    tasks_resource.restart();
                },
            }
        }
    }
}

// ============================================================================
// Shared project task table
//
// One table, used by both the "Tasks" card on the project detail page and the
// full `/projects/:id/tasks` page, so the two surfaces cannot drift apart on
// columns, hover styling, or keyboard access the way the old hand-rolled card
// stack and `DataTable` did.
// ============================================================================

#[derive(Props, Clone, PartialEq)]
struct ProjectTaskTableProps {
    tasks: Vec<RemoteTask>,
    statuses: Vec<RemoteTaskStatus>,
    users: Vec<RemoteUser>,
    #[props(default = false)]
    is_loading: bool,
    #[props(default = false)]
    load_failed: bool,
    onselect: EventHandler<RemoteTask>,
}

#[component]
// SPEC-13.13.2: shared task table for the detail and tasks pages
fn ProjectTaskTable(props: ProjectTaskTableProps) -> Element {
    let auth = crate::hooks::use_auth();
    let can_write = use_memo(move || auth.read().can_write());
    let tasks = props.tasks;
    let statuses = props.statuses;
    let users = props.users;
    let is_loading = props.is_loading;
    let load_failed = props.load_failed;
    let onselect = props.onselect;
    let total = tasks.len();
    // Row click opens the edit modal; without write, rows stay read-only.
    let rows_clickable = can_write();

    rsx! {
        DataTable {
            total_items: total,
            current_page: 1,
            per_page: if total == 0 { 25 } else { total },
            columns: 5,
            Table {
                TableHead {
                    TableRow {
                        TableHeader { "Task" }
                        TableHeader { "Status" }
                        TableHeader { "Assigned To" }
                        TableHeader { "Due Date" }
                        TableHeader { "Hours" }
                    }
                }
                TableBody {
                    if is_loading {
                        TableRow { TableCell { class: "text-subtle", "Loading…" } }
                    } else if load_failed {
                        TableEmptyRow { columns: 5, class: "text-red-600 dark:text-red-400",
                            "Could not load tasks."
                        }
                    } else if tasks.is_empty() {
                        TableRow {
                            TableCell { class: "text-subtle italic", "No tasks yet." }
                        }
                    } else {
                        for t in tasks.iter() {
                            {
                                // Prefer the server-sent
                                // `status_name` and `assigned_to_name`
                                // joined by the server. The helpers
                                // keep the cache-lookup fallback for a
                                // server that predates the fields.
                                let (tv, tl) = task_status_badge_prefer(
                                    &statuses,
                                    &t.status_id,
                                    t.status_name.as_deref(),
                                );
                                let (who, who_title) = user_name_with_tooltip_prefer(
                                    &users,
                                    &t.assigned_to_id,
                                    t.assigned_to_name.as_deref(),
                                    "projects.task_assignee",
                                );
                                let due = fmt_date(&t.due_date);
                                let due_iso = t.due_date.clone().unwrap_or_default();
                                // Logged = all non-rejected time,
                                // visible before approval; approved = the
                                // approval-gated total; est = the estimate.
                                // SPEC-13.13.2, SPEC-13.2.7: logged, approved and estimate shown separately
                                let logged_h = fmt_hours(t.logged_hours);
                                let approved_h = fmt_hours(t.actual_hours);
                                let est_h = fmt_hours(t.estimated_hours);
                                let unassigned = t.assigned_to_id.is_none();
                                let task = t.clone();
                                rsx! {
                                    TableRow {
                                        clickable: rows_clickable,
                                        onclick: {
                                            let task = task.clone();
                                            move |_| if rows_clickable { onselect.call(task.clone()) }
                                        },
                                        TableCell {
                                            // The row's click opens a modal, so there is no
                                            // route to link to; this cell is the keyboard path instead.
                                            onactivate: move |_| if rows_clickable { onselect.call(task.clone()) },
                                            "{t.title}"
                                        }
                                        TableCell { Badge { variant: tv, "{tl}" } }
                                        TableCell {
                                            if unassigned {
                                                span { class: "text-subtle italic", "Unassigned" }
                                            } else if let Some(ref t) = who_title {
                                                span { title: "{t}", "{who}" }
                                            } else {
                                                "{who}"
                                            }
                                        }
                                        TableCell {
                                            if due_iso.is_empty() {
                                                "{due}"
                                            } else {
                                                time { datetime: "{due_iso}", "{due}" }
                                            }
                                        }
                                        TableCell {
                                            div { class: "whitespace-nowrap font-medium", "Logged {logged_h} h" }
                                            div {
                                                class: "text-xs text-muted whitespace-nowrap",
                                                "Approved {approved_h} h · Est {est_h} h"
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

/// Project tasks page
#[derive(Props, Clone, PartialEq)]
pub struct ProjectTasksPageProps {
    pub id: String,
}

#[component]
// SPEC-13.1.17: tasks page, no task creation
pub fn ProjectTasksPage(props: ProjectTasksPageProps) -> Element {
    use_page_title("Project Tasks");
    let id_for_tasks = props.id.clone();
    // The task list is this page's PRIMARY resource (statuses /
    // users are secondary lookups that keep degrading to defaults). Kept as a
    // hand-rolled use_resource because TaskEditModal's onsaved/ondeleted call
    // `.restart()`; `.ok()` preserves a failed load so an outage renders
    // ContentUnavailable instead of an empty task table. Subscribe to
    // reachability so it auto-refetches on reconnect.
    // SPEC-13.13.5, SPEC-13.6.4: failed load is logged and tracks reachability
    let mut tasks_resource = use_resource(move || {
        let id = id_for_tasks.clone();
        async move {
            let _gen = crate::hooks::fetch::active_tenant_generation();
            let _reachable = crate::hooks::use_server_reachable();
            crate::hooks::fetch::api::get_all_authed::<RemoteTask>(&format!("/projects/{id}/tasks"))
                .await
                .inspect_err(|e| tracing::error!("task board load failed for project {id}: {e}"))
                .ok()
        }
    });
    // Shared task-statuses cache, not a per-page fetch.
    let statuses_resource = crate::hooks::use_task_statuses(true);
    // Shared roster cache, not a per-page fetch.
    let users_resource = crate::hooks::use_user_roster(true);

    let snapshot = tasks_resource.read_unchecked().clone();
    let is_loading = snapshot.is_none();
    let load_failed = matches!(&snapshot, Some(None));
    let tasks: Vec<RemoteTask> = snapshot.flatten().unwrap_or_default();
    let statuses = statuses_resource
        .read_unchecked()
        .clone()
        .unwrap_or_default();
    let users = users_resource.read_unchecked().clone().unwrap_or_default();

    // Click-to-edit a task via the shared modal.
    let mut selected_task = use_signal(|| None::<RemoteTask>);

    // A failed task load while the server is flagged down is an
    // outage, not an empty project - render the honest unavailable state
    // (which keeps nav + banner) instead of an empty table. A failure while
    // still reachable (a 4xx) keeps the inline "Could not load tasks" row
    // below. Placed after every hook so the hook order stays fixed. Task
    // edits are gated inside TaskEditModal via its own `can_mutate`.
    let reachable = crate::hooks::use_server_reachable();
    // SPEC-13.13.5: unreachable server shows the unavailable state
    if load_failed && !reachable {
        return rsx! {
            crate::components::ContentUnavailable { title: "Project Tasks".to_string() }
        };
    }

    // A trail as well as the Back action. The action is one route; the
    // trail says where the screen sits, which is the part that was missing.
    let crumbs = vec![
        crate::components::BreadcrumbItem {
            label: "Projects".to_string(),
            route: Some(Route::ProjectList {}),
        },
        crate::components::BreadcrumbItem {
            label: "Project".to_string(),
            route: Some(Route::ProjectDetail {
                id: props.id.clone(),
            }),
        },
        crate::components::BreadcrumbItem {
            label: "Tasks".to_string(),
            route: None,
        },
    ];
    rsx! {
        PageHeader {
            title: "Project Tasks",
            subtitle: "Tasks for this project",
            breadcrumbs: rsx! {
                crate::components::Breadcrumbs { items: crumbs }
            },
            actions: rsx! {
                LinkButton {
                    to: Route::ProjectDetail { id: props.id.clone() }, variant: ButtonVariant::Secondary, "Back to Project" }
            },
        }

        ProjectTaskTable {
            tasks: tasks.clone(),
            statuses: statuses.clone(),
            users: users.clone(),
            is_loading,
            load_failed,
            onselect: move |t| selected_task.set(Some(t)),
        }

        if let Some(task) = selected_task() {
            TaskEditModal {
                task,
                statuses: statuses.clone(),
                users: users.clone(),
                onclose: move |_| selected_task.set(None),
                onsaved: move |_| {
                    selected_task.set(None);
                    tasks_resource.restart();
                },
                ondeleted: move |_| {
                    selected_task.set(None);
                    tasks_resource.restart();
                },
            }
        }
    }
}

// ============================================================================
// Shared task-edit modal
//
// Extracted from ProjectDetailPage so both the project detail page and the
// project tasks overview can open the same click-to-edit experience. Mounted
// only while a task is selected (the caller wraps it in `if let Some(task)`),
// so it is always `open`. Seeds its own form signals from the `task` prop,
// fetches that task's change history, PUTs `/tasks/{id}`, and reports back via
// `onsaved` (the caller refreshes its task list and clears the selection).
// ============================================================================

#[derive(Props, Clone, PartialEq)]
struct TaskEditModalProps {
    task: RemoteTask,
    statuses: Vec<RemoteTaskStatus>,
    users: Vec<RemoteUser>,
    onclose: EventHandler<()>,
    onsaved: EventHandler<()>,
    ondeleted: EventHandler<()>,
}

#[component]
// SPEC-13.13.6: task edit modal
fn TaskEditModal(props: TaskEditModalProps) -> Element {
    // Resolve once for the whole render pass (the "Edited" line
    // plus the change-history rows below), not once per timestamp.
    let tz = crate::utils::datetime::user_timezone();
    let pref = crate::utils::datetime::user_format_pref();
    let task = props.task.clone();
    let tid = task.id;
    let statuses = props.statuses.clone();
    let users = props.users.clone();
    let onclose = props.onclose;
    let onsaved = props.onsaved;
    let ondeleted = props.ondeleted;

    // This shared modal is opened from both the project detail and
    // tasks pages; gate its Save / Delete writes on reachability so a task
    // edit cannot be submitted into a downed server. History is a secondary
    // lookup that keeps degrading to a default.
    let can_mutate = crate::hooks::use_can_mutate();
    let auth = crate::hooks::use_auth();
    let can_write = use_memo(move || auth.read().can_write());

    let mut te_title = use_signal(|| task.title.clone());
    let mut te_description = use_signal(|| task.description.clone().unwrap_or_default());
    let mut te_status = use_signal(|| task.status_id.map(|v| v.to_string()).unwrap_or_default());
    let mut te_priority = use_signal(|| {
        task.priority
            .clone()
            .unwrap_or_else(|| "medium".to_string())
    });
    let mut te_assignee = use_signal(|| {
        task.assigned_to_id
            .map(|v| v.to_string())
            .unwrap_or_default()
    });
    let mut te_estimated = use_signal(|| {
        // Pre-fill in the same preference-aware shape the Log Time field uses
        // so an estimate set as 1.5h shows as "1:30" / "1.5".
        task.estimated_hours
            .map(crate::utils::duration::fmt_input_hours)
            .unwrap_or_default()
    });
    let mut te_due = use_signal(|| task.due_date.clone().unwrap_or_default());
    let mut te_submitting = use_signal(|| false);
    let mut te_error = use_signal(String::new);
    // Per-field inline validation slot for Title.
    let mut te_title_err = use_signal(String::new);

    let history_resource = use_resource(move || async move {
        let _gen = crate::hooks::fetch::active_tenant_generation();
        crate::hooks::fetch::api::get_all_authed::<HistoryEntry>(&format!(
            "/audit-log/entity/tasks/{tid}"
        ))
        .await
        .inspect_err(|e| tracing::error!("task change history load failed for {tid}: {e}"))
        .ok()
    });
    let task_history_snapshot = history_resource.read_unchecked().clone();
    let task_history_failed = matches!(task_history_snapshot, Some(None));
    let task_history = task_history_snapshot.flatten().unwrap_or_default();
    let task_edited = task_history.iter().find(|e| e.action == "update").map(|e| {
        let who = history_actor(&users, e);
        let when = crate::utils::datetime::fmt_user_dt_in(
            e.timestamp,
            pref.as_deref(),
            tz,
            Some("%b %-d, %Y %H:%M"),
        );
        let who_class = if who.is_system() { "italic" } else { "" };
        let who_text = who.text().to_string();
        let who_tooltip = who.tooltip().unwrap_or_default().to_string();
        rsx! {
            "Edited {when} by "
            span { class: "{who_class}", title: "{who_tooltip}", "{who_text}" }
        }
    });

    let mut task_status_opts = vec![SelectOption::new("", "Select a status")];
    task_status_opts.extend(
        statuses
            .iter()
            .map(|s| SelectOption::new(s.id.to_string(), s.name.clone())),
    );
    let task_priority_opts = vec![
        SelectOption::new("low", "Low"),
        SelectOption::new("medium", "Medium"),
        SelectOption::new("high", "High"),
        SelectOption::new("critical", "Critical"),
    ];
    let mut task_assignee_opts = vec![SelectOption::new("", "Unassigned")];
    task_assignee_opts.extend(
        users
            .iter()
            .map(|u| SelectOption::new(u.id.to_string(), u.full_name.clone())),
    );

    // SPEC-13.13.6, SPEC-13.6.5: task edit guarded against double submit
    let on_save = move |_| {
        if te_submitting() {
            return;
        }
        // Title through the shared guard so its failure shows in the
        // field's own inline slot (and focuses) instead of the top-of-modal banner.
        let mut guard = FormGuard::new();
        let title_v = te_title().trim().to_string();
        // SPEC-13.5.20: title required
        te_title_err.set(guard.field("te-title", &title_v, "Title", &[Rule::Required]));
        if guard.blocked() {
            return;
        }
        // SPEC-13.5.20: due date range
        // Reject a partial/invalid due date before submit.
        if let Err(e) = validate_opt_date(&te_due(), "Due date") {
            te_error.set(e);
            return;
        }
        // `estimated_hours`: accept decimal or H:MM. Empty clears it;
        // an unparseable value is a hard error here, before submit, rather
        // than silently sending null (which used to wipe the estimate).
        let est_raw = te_estimated().trim().to_string();
        let est_json = if est_raw.is_empty() {
            serde_json::Value::Null
        } else {
            match crate::utils::duration::parse_input_to_hours(&est_raw) {
                Some(h) => serde_json::json!(h),
                None => {
                    te_error
                        .set("Estimated hours must be a number (2.5) or H:MM (1:30).".to_string());
                    return;
                }
            }
        };
        spawn(async move {
            te_submitting.set(true);
            te_error.set(String::new());
            // SPEC-13.13.6: edit body; blank optional values go out as null
            let mut body = serde_json::Map::new();
            body.insert("title".into(), serde_json::json!(te_title().trim()));
            body.insert("description".into(), serde_json::json!(te_description()));
            body.insert("priority".into(), serde_json::json!(te_priority()));
            insert_opt_uuid(&mut body, "status_id", &te_status());
            insert_opt_uuid(&mut body, "assigned_to_id", &te_assignee());
            body.insert("estimated_hours".into(), est_json);
            insert_opt_date(&mut body, "due_date", &te_due());
            let body = serde_json::Value::Object(body);
            match crate::hooks::fetch::api::put_authed::<serde_json::Value, _>(
                &format!("/tasks/{tid}"),
                &body,
            )
            .await
            {
                Ok(_) => {
                    te_submitting.set(false);
                    onsaved.call(());
                }
                Err(err) => {
                    te_submitting.set(false);
                    te_error.set(err);
                }
            }
        });
    };

    // Delete affordance for project tasks. The Danger button in the
    // footer opens the styled ConfirmDialog; the actual `DELETE /tasks/{id}`
    // fires from `on_confirm_delete` when confirmed (parity with the
    // project/asset detail-page delete).
    let mut te_deleting = use_signal(|| false);
    let mut confirming_delete = use_signal(|| false);

    // SPEC-13.13.7, SPEC-13.6.5: task delete guarded against double submit
    let on_confirm_delete = move |_: ()| {
        if te_deleting() {
            return;
        }
        te_deleting.set(true);
        te_error.set(String::new());
        spawn(async move {
            match crate::hooks::fetch::api::delete_authed(&format!("/tasks/{tid}")).await {
                Ok(()) => {
                    te_deleting.set(false);
                    confirming_delete.set(false);
                    ondeleted.call(());
                }
                Err(err) => {
                    te_deleting.set(false);
                    confirming_delete.set(false);
                    te_error.set(err);
                }
            }
        });
    };

    // Whole modal is a mutation surface; hide for ReadOnly after every hook has run.
    if !can_write() {
        return rsx! {};
    }

    rsx! {
        crate::components::ConfirmDialog {
            open: confirming_delete(),
            title: "Delete task".to_string(),
            // SPEC-13.9.5: irreversible-delete wording
            message: "Delete this task? This cannot be undone.".to_string(),
            confirm_text: "Delete".to_string(),
            cancel_text: "Cancel".to_string(),
            destructive: true,
            loading: te_deleting(),
            onconfirm: on_confirm_delete,
            oncancel: move |_| {
                if !te_deleting() {
                    confirming_delete.set(false);
                }
            },
        }
        Modal {
            open: true,
            title: "Edit Task",
            size: crate::components::ModalSize::Large,
            onclose: move |_| onclose.call(()),
            footer: rsx! {
                Button {
                    variant: ButtonVariant::Danger,
                    loading: te_deleting(),
                    // No deletes while the server is down.
                    disabled: !can_mutate,
                    // SPEC-13.13.8, SPEC-13.4.9: unreachable-server gating
                    title: (!can_mutate).then(|| "Can't delete while the server is unreachable".to_string()),
                    onclick: move |_| {
                        if !te_deleting() {
                            confirming_delete.set(true);
                        }
                    },
                    "Delete"
                }
                Button {
                    variant: ButtonVariant::Secondary,
                    onclick: move |_| onclose.call(()),
                    "Cancel"
                }
                Button {
                    variant: ButtonVariant::Primary,
                    loading: te_submitting(),
                    // No save while the server is down.
                    disabled: !can_mutate,
                    // SPEC-13.13.8, SPEC-13.4.9: unreachable-server gating
                    title: (!can_mutate).then(|| "Can't save while the server is unreachable".to_string()),
                    onclick: on_save,
                    "Save Changes"
                }
            },
            div { class: "space-y-4",
                if !te_error().is_empty() {
                    p { class: "text-sm text-red-600 dark:text-red-400", "{te_error}" }
                }
                if let Some(m) = task_edited {
                    p { class: "text-xs text-subtle italic", {m} }
                }
                Input {
                    name: "te-title",
                    label: "Title",
                    required: true,
                    rules: vec![Rule::Required],
                    error: te_title_err.read().clone(),
                    value: "{te_title}",
                    oninput: move |e: FormEvent| {
                        te_title_err.set(String::new());
                        te_title.set(e.value());
                    },
                }
                Textarea {
                    name: "te-description",
                    label: "Description",
                    rows: 4,
                    value: "{te_description}",
                    oninput: move |e: FormEvent| te_description.set(e.value()),
                }
                div { class: "grid grid-cols-1 sm:grid-cols-2 gap-4",
                    Select {
                        name: "te-status",
                        label: "Status",
                        options: task_status_opts.clone(),
                        value: "{te_status}",
                        onchange: move |e: FormEvent| te_status.set(e.value()),
                    }
                    Select {
                        name: "te-priority",
                        label: "Priority",
                        options: task_priority_opts.clone(),
                        value: "{te_priority}",
                        onchange: move |e: FormEvent| te_priority.set(e.value()),
                    }
                }
                div { class: "grid grid-cols-1 sm:grid-cols-2 gap-4",
                    Select {
                        name: "te-assignee",
                        label: "Assignee",
                        options: task_assignee_opts.clone(),
                        value: "{te_assignee}",
                        onchange: move |e: FormEvent| te_assignee.set(e.value()),
                    }
                    Input {
                        name: "te-estimated",
                        label: "Estimated Hours",
                        // Free-text so H:MM can be typed.
                        r#type: "text",
                        placeholder: "2, 2.5, or 1:30",
                        help: "Decimal hours or H:MM.",
                        value: "{te_estimated}",
                        oninput: move |e: FormEvent| te_estimated.set(e.value()),
                    }
                }
                crate::components::DateField {
                    name: "te-due",
                    label: "Due Date",
                    value: "{te_due}",
                    oninput: move |e: FormEvent| te_due.set(e.value()),
                }

                // Change history for this task.
                div { class: "border-t border-line pt-3",
                    p { class: "text-sm font-medium text-content mb-2", "Change History" }
                    if task_history_failed {
                        p { class: "text-sm text-red-600 dark:text-red-400", "Could not load the change history." }
                    } else if task_history.is_empty() {
                        p { class: "text-sm text-subtle italic", "No edits yet." }
                    } else {
                        div { class: "space-y-2 text-sm max-h-48 overflow-y-auto",
                            for e in task_history.iter().take(20) {
                                {
                                    let who = history_actor(&users, e);
                                    rsx! {
                                ChangeHistoryEntry {
                                    key: "{e.timestamp}",
                                    headline: headline(&e.action, &e.changed_fields),
                                    who: who.text().to_string(),
                                    who_tooltip: who.tooltip().unwrap_or_default().to_string(),
                                    who_muted: who.is_system(),
                                    when: crate::utils::datetime::fmt_user_dt_in(
                                        e.timestamp,
                                        pref.as_deref(),
                                        tz,
                                        Some("%b %-d, %Y %H:%M"),
                                    ),
                                    when_iso: e.timestamp.to_rfc3339(),
                                    changes: change_lines(&e.changes),
                                }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod validation_tests {
    use super::{
        validate_budget, validate_budget_hours, validate_project_name, BUDGET_AMOUNT_MAX,
        PROJECT_NAME_MAX,
    };

    #[test]
    fn name_required_and_capped() {
        assert!(validate_project_name("   ").is_err());
        assert_eq!(validate_project_name("  Acme  ").unwrap(), "Acme");
        assert!(validate_project_name(&"x".repeat(PROJECT_NAME_MAX)).is_ok());
        assert!(validate_project_name(&"x".repeat(PROJECT_NAME_MAX + 1)).is_err());
    }

    #[test]
    fn budget_optional_nonneg_two_dp() {
        // Blank -> None.
        assert_eq!(validate_budget("", "Budget amount").unwrap(), None);
        assert_eq!(validate_budget("  ", "Budget amount").unwrap(), None);
        // Valid numbers.
        assert_eq!(
            validate_budget("500", "Budget amount").unwrap(),
            Some(500.0)
        );
        assert_eq!(validate_budget("8.5", "Budget hours").unwrap(), Some(8.5));
        assert_eq!(validate_budget("8.50", "Budget hours").unwrap(), Some(8.5));
        // Rejected: non-numeric, negative, more than 2 decimal places.
        assert!(validate_budget("Bobby Tables", "Budget amount").is_err());
        assert!(validate_budget("-1", "Budget amount").is_err());
        assert!(validate_budget("1.234", "Budget hours").is_err());
    }

    #[test]
    fn budget_amount_rejects_out_of_magnitude() {
        // The documented maximum is accepted; anything larger is rejected with a
        // field message before it can overflow server-side.
        assert_eq!(
            validate_budget(&format!("{BUDGET_AMOUNT_MAX:.2}"), "Budget amount").unwrap(),
            Some(BUDGET_AMOUNT_MAX)
        );
        assert!(validate_budget("1000000000000", "Budget amount").is_err());
        // The 41-digit value from the repro must not pass.
        assert!(validate_budget(&"9".repeat(41), "Budget amount").is_err());
    }

    #[test]
    fn budget_hours_distinguishes_out_of_range_from_non_numeric() {
        // Blank -> None; well-formed positive values pass.
        assert_eq!(validate_budget_hours("").unwrap(), None);
        assert_eq!(validate_budget_hours("  ").unwrap(), None);
        assert_eq!(validate_budget_hours("2.5").unwrap(), Some(2.5));
        assert_eq!(validate_budget_hours("1:30").unwrap(), Some(1.5));

        // Negative / zero are out of range, not "not a number" (the old bug).
        let neg = validate_budget_hours("-9").unwrap_err();
        assert!(neg.contains("greater than 0"), "got: {neg}");
        assert!(validate_budget_hours("-1:30")
            .unwrap_err()
            .contains("greater than 0"));
        assert!(validate_budget_hours("0")
            .unwrap_err()
            .contains("greater than 0"));

        // Genuinely non-numeric input still reports the format message.
        let bad = validate_budget_hours("abc").unwrap_err();
        assert!(bad.contains("must be a number"), "got: {bad}");
    }
}

#[cfg(test)]
mod project_manager_fallback_tests {
    use super::{user_name_with_tooltip_prefer, RemoteUser};

    const PM: &str = "33333333-3333-4333-8333-333333333333";
    const SURFACE: &str = "projects.project_manager";

    fn roster() -> Vec<RemoteUser> {
        vec![
            serde_json::from_str(&format!(r#"{{"id":"{PM}","full_name":"Mina Okonkwo"}}"#))
                .expect("deserialise user"),
        ]
    }

    fn id() -> Option<uuid::Uuid> {
        Some(PM.parse().expect("a uuid"))
    }

    /// The defect: with no server-sent name, the roster this page already
    /// loaded resolves the manager. It used to be handed an empty slice, so
    /// this case rendered "Unknown" with a tooltip while the name sat in
    /// `users`.
    #[test]
    fn no_server_name_falls_back_to_the_roster() {
        let (name, tooltip) = user_name_with_tooltip_prefer(&roster(), &id(), None, SURFACE);
        assert_eq!(name, "Mina Okonkwo");
        assert_eq!(tooltip, None, "a resolved name needs no hint");
    }

    /// A blank server-sent name is not a name: it falls back too, which is
    /// what the hand-rolled `match` got right and is worth keeping.
    #[test]
    fn a_blank_server_name_falls_back_as_well() {
        let (name, _) = user_name_with_tooltip_prefer(&roster(), &id(), Some("   "), SURFACE);
        assert_eq!(name, "Mina Okonkwo");
    }

    /// The server's name still wins when it has one, so this change cannot
    /// reintroduce the client-side join that was removed.
    #[test]
    fn the_servers_name_wins() {
        let (name, tooltip) =
            user_name_with_tooltip_prefer(&roster(), &id(), Some("Server Name"), SURFACE);
        assert_eq!(name, "Server Name");
        assert_eq!(tooltip, None);
    }

    /// An id in neither place is still "Unknown" with the unresolved hint:
    /// the fix is about reading the roster, not about hiding a dangling
    /// reference.
    #[test]
    fn an_id_nothing_holds_is_unknown_with_a_hint() {
        let missing: Option<uuid::Uuid> = Some(
            "44444444-4444-4444-8444-444444444444"
                .parse()
                .expect("a uuid"),
        );
        let (name, tooltip) = user_name_with_tooltip_prefer(&roster(), &missing, None, SURFACE);
        assert_eq!(name, "Unknown");
        assert!(
            tooltip.is_some_and(|t| t.contains("44444444")),
            "the hint names the id that did not resolve"
        );
    }

    /// No manager at all is "Unassigned", never "Unknown": one is a project
    /// nobody is running and the other is a reference that went bad, and the
    /// page must not say the second when it means the first.
    #[test]
    fn no_manager_is_unassigned() {
        let (name, tooltip) = user_name_with_tooltip_prefer(&roster(), &None, None, SURFACE);
        assert_eq!(name, "Unassigned");
        assert_eq!(tooltip, None);
    }

    /// The call site passes the roster and goes through the shared helper.
    ///
    /// The precedence was spelled out a second time at that site, which is
    /// how `&[]` got in: one copy read the roster and the other was written
    /// without it. Scanned so a future edit cannot quietly re-open it.
    #[test]
    fn the_call_site_uses_the_helper_and_the_roster() {
        let src = include_str!("projects.rs");
        let head = &src[..src
            .find("mod project_manager_fallback_tests")
            .expect("this module")];
        let at = head
            .find("let (pm, pm_title)")
            .expect("the project manager binding");
        let call = &head[at..(at + 320).min(head.len())];
        assert!(
            call.contains("user_name_with_tooltip_prefer"),
            "the precedence lives in the helper: {call}"
        );
        assert!(
            call.contains("&users"),
            "and it is handed this page's roster: {call}"
        );
        assert!(
            !call.contains("&[]"),
            "an empty roster can never resolve anybody: {call}"
        );
    }
}

#[cfg(test)]
mod history_actor_tests {
    use super::{history_actor, HistoryEntry, RemoteUser};

    fn entry(json: &str) -> HistoryEntry {
        serde_json::from_str(json).expect("deserialise history entry")
    }

    fn roster() -> Vec<RemoteUser> {
        vec![serde_json::from_str(
            r#"{"id":"11111111-1111-4111-8111-111111111111","full_name":"Dana Reeve"}"#,
        )
        .expect("deserialise user")]
    }

    #[test]
    fn server_sent_name_renders_with_an_empty_roster() {
        let e = entry(
            r#"{"action":"update","user_id":"11111111-1111-4111-8111-111111111111","user_name":"Server Name","changed_fields":[],"changes":[],"timestamp":"2026-08-20T09:00:00Z"}"#,
        );
        let who = history_actor(&[], &e);
        assert_eq!(who.text(), "Server Name");
    }

    #[test]
    fn no_server_name_falls_back_to_the_roster() {
        let e = entry(
            r#"{"action":"update","user_id":"11111111-1111-4111-8111-111111111111","changed_fields":[],"changes":[],"timestamp":"2026-08-20T09:00:00Z"}"#,
        );
        let who = history_actor(&roster(), &e);
        assert_eq!(who.text(), "Dana Reeve");
    }

    #[test]
    fn nothing_resolves_it_is_someone_with_a_tooltip() {
        let e = entry(
            r#"{"action":"update","user_id":"22222222-2222-4222-8222-222222222222","changed_fields":[],"changes":[],"timestamp":"2026-08-20T09:00:00Z"}"#,
        );
        let who = history_actor(&[], &e);
        assert_eq!(who.text(), "Someone");
        assert_eq!(
            who.tooltip(),
            Some("Unresolved user 22222222-2222-4222-8222-222222222222")
        );
    }

    #[test]
    fn a_none_actor_id_is_system() {
        let e = entry(
            r#"{"action":"update","changed_fields":[],"changes":[],"timestamp":"2026-08-20T09:00:00Z"}"#,
        );
        let who = history_actor(&[], &e);
        assert!(who.is_system());
        assert_eq!(who.text(), "System");
        assert!(who.tooltip().is_none());
    }
}

/// A project card's company line reads the name the response
/// carried, not a join against `/contacts/companies`.
#[cfg(test)]
mod company_tests {
    use super::{project_company, RemoteProject, NO_COMPANY};

    fn project(json: &str) -> RemoteProject {
        serde_json::from_str(json).expect("deserialise project")
    }

    #[test]
    fn the_response_name_is_rendered_with_no_company_list_in_sight() {
        let p = project(
            r#"{"id":"11111111-1111-4111-8111-111111111111","company_id":"22222222-2222-4222-8222-222222222222","company_name":"Riverside Clinic"}"#,
        );
        let company = project_company(&p);
        assert_eq!(company.text(NO_COMPANY), "Riverside Clinic");
        assert!(company.tooltip().is_none());
    }

    /// "Unknown company" was also what an empty or late company list printed,
    /// so the text stays and the tooltip plus the INFO log are what now tell
    /// the two apart.
    #[test]
    fn an_unnamed_company_id_is_unknown_company_with_the_id_in_the_tooltip() {
        let p = project(
            r#"{"id":"11111111-1111-4111-8111-111111111111","company_id":"22222222-2222-4222-8222-222222222222"}"#,
        );
        let company = project_company(&p);
        assert_eq!(company.text(NO_COMPANY), "Unknown company");
        assert_eq!(
            company.tooltip(),
            Some("Unresolved company 22222222-2222-4222-8222-222222222222")
        );
    }

    /// An internal project legitimately has no company: the existing explicit
    /// wording, and no log line.
    #[test]
    fn no_company_id_keeps_the_explicit_no_company_wording() {
        let p = project(r#"{"id":"11111111-1111-4111-8111-111111111111"}"#);
        let company = project_company(&p);
        assert_eq!(company.text(NO_COMPANY), "No company");
        assert!(company.tooltip().is_none());
    }
}

/// The seven findings from the projects specification pass. The
/// pure decisions are tested directly; the wiring inside resources and `rsx!`
/// only runs under `app` with a DOM, so it is pinned as source.
#[cfg(test)]
mod project_finding_tests {
    use super::{
        filters_active, remaining_hours, remaining_money, task_status_badge_prefer,
        RemoteTaskStatus,
    };
    use crate::components::BadgeVariant;

    fn code() -> String {
        let src = include_str!("projects.rs");
        src[..src.find("mod project_finding_tests").expect("this module")]
            .lines()
            .map(|l| l.find("//").map_or(l, |i| &l[..i]))
            .collect::<Vec<_>>()
            .join(" ")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// Finding 1: a failed list load said "No projects yet" and logged nothing.
    #[test]
    fn a_failed_project_list_is_logged_and_said() {
        let code = code();
        assert!(code.contains(
            r#"tracing::error!("project list load failed: {e}"); list_error.set(e.clone());"#
        ));
        let failed = code
            .find("} else if list_failed {")
            .expect("the failure branch");
        let empty = code
            .find("title: \"No projects yet\"")
            .expect("the empty state");
        assert!(
            failed < empty,
            "the failure is decided before the empty state"
        );
        assert!(code.contains(r#"ErrorBanner { "Could not load projects." }"#));
    }

    /// Finding 2: a failed summary drew 0 and $0.00 on the stat cards.
    #[test]
    fn a_failed_summary_shows_no_figures() {
        let code = code();
        assert!(code.contains("let summary_failed = matches!(summary_snapshot, Some(None));"));
        assert!(code.contains(r#"if summary_failed { "-".to_string() } else { value }"#));
        assert_eq!(code.matches("value: stat(").count(), 4, "all four cards");
    }

    /// Finding 3: `filtered` was a copy of `projects`, so a search with no
    /// match said "No projects yet" and offered New Project.
    #[test]
    fn a_search_with_no_match_offers_to_clear_the_filters() {
        assert!(!filters_active("", ""));
        assert!(!filters_active("   ", ""));
        assert!(filters_active("acme", ""));
        assert!(filters_active("", "on_hold"));
        let code = code();
        assert!(
            !code.contains("let filtered"),
            "no copy standing in for a filter"
        );
        assert!(code.contains("} else if projects.is_empty() { if !narrowed {"));
    }

    /// Finding 4: a server-named status the cache lacks drew a Gray "Unknown"
    /// and logged an unresolved reference.
    #[test]
    fn a_status_the_server_named_is_not_unknown() {
        let id = uuid::Uuid::new_v4();
        assert_eq!(
            task_status_badge_prefer(&[], &Some(id), Some("Waiting on client")),
            (BadgeVariant::Blue, "Waiting on client".to_string())
        );
        let done = RemoteTaskStatus {
            id,
            name: "Done".into(),
            is_completed: true,
        };
        assert_eq!(
            task_status_badge_prefer(std::slice::from_ref(&done), &Some(id), Some("Finished")),
            (BadgeVariant::Green, "Finished".to_string()),
            "the server's name, the cache's completed flag"
        );
        assert_eq!(
            task_status_badge_prefer(&[done], &Some(id), None),
            (BadgeVariant::Green, "Done".to_string())
        );
    }

    /// Finding 5: no budget showed a negative Remaining beside an Estimated of "-".
    #[test]
    fn no_budget_has_no_remaining() {
        assert_eq!(remaining_hours(None, 3.5), None);
        assert_eq!(remaining_hours(Some(10.0), 3.5), Some(6.5));
        assert!(code().contains("let remaining_h = remaining_hours(p.budget_hours, logged_h);"));
    }

    /// The Budget card's money Remaining had the same shape as Finding 5
    /// (hours) but was not converted. No budget set with amounts already
    /// logged against the project must not show a negative Remaining.
    #[test]
    fn no_money_budget_has_no_remaining() {
        assert_eq!(remaining_money(None, 500.0), None);
        assert_eq!(remaining_money(Some(1000.0), 500.0), Some(500.0));
        assert!(code().contains("let remaining = remaining_money(p.budget_amount, spent);"));
        assert!(code().contains("format_money_f64(remaining)"));
    }

    /// Finding 6: a failed task or history load read "No tasks yet." / "No
    /// edits yet."
    #[test]
    fn failed_task_and_history_loads_say_so() {
        let code = code();
        assert!(code.contains("is_loading: tasks_loading, load_failed: tasks_failed,"));
        assert_eq!(
            code.matches(r#""Could not load the change history.""#)
                .count(),
            2,
            "the project's history and a task's"
        );
        assert!(
            !code.contains("list_or_empty("),
            "no failure folds into an empty list here"
        );
    }
}
