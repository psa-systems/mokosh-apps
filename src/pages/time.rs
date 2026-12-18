//! Time tracking pages

use chrono::{DateTime, Datelike, Duration, NaiveDate, Utc, Weekday};
use dioxus::prelude::*;
use serde::{Deserialize, Serialize};

use crate::components::{
    use_page_title, Badge, BadgeVariant, BannerTone, Button, ButtonSize, ButtonVariant, Card,
    Checkbox, ChevronLeftIcon, ChevronRightIcon, DataTable, ErrorBanner, IconButton, IconSize,
    LinkButton, Modal, PageHeader, PlusIcon, Select, SelectOption, StatCard, StatusBanner, Table,
    TableAlign, TableBody, TableCell, TableEmptyRow, TableHead, TableHeader, TableRow,
};
use crate::utils::{FormGuard, Paginated, Rule};
use crate::Route;
// The enum behind `TimeEntryResponse.billing_status`.
// `mokosh_types::time_tracking` imports it privately, so it is reached here
// through its defining module.
use mokosh_types::tickets::BillingStatus;

/// A time entry (`GET /api/v1/time-entries`). The work-item names (ticket
/// number/title, project name, task title) are joined server-side,
/// so the list shows real names via `work_item_label` rather than bare ids.
///
/// Deliberately narrower and more tolerant than the server's
/// `TimeEntryResponse`. Every field is `#[serde(default)]` so a server that
/// predates a field still decodes, and the fields the server always sends are
/// widened to `Option` here for the same reason. That tolerance is a read-path
/// choice, not an accident: `time_entry_response_fields_this_page_reads` in
/// the tests below states it field by field and fails the build when the
/// shared DTO's own shape moves underneath it.
#[derive(Clone, Debug, PartialEq, Deserialize)]
struct RemoteTimeEntry {
    id: uuid::Uuid,
    date: NaiveDate,
    #[serde(default)]
    duration_minutes: i64,
    #[serde(default)]
    work_type_id: Option<uuid::Uuid>,
    /// Server-resolved work-type display name joined via a
    /// tenant-scoped LEFT JOIN on `work_types` (mokosh-types
    /// `TimeEntryResponse::work_type_name`). Preferred over the shared
    /// `use_work_types` cache for the per-row label so the list stops
    /// paying for an unrelated resource roundtrip just to turn a UUID
    /// into a word. `None` on a server that predates the field or when
    /// the LEFT JOIN missed; the hash-lookup fallback still runs.
    #[serde(default)]
    work_type_name: Option<String>,
    #[serde(default)]
    ticket_id: Option<uuid::Uuid>,
    #[serde(default)]
    project_id: Option<uuid::Uuid>,
    // Server classifier for the kind of work
    // ("ticketed" | "project" | "general"). Drives the "General" label for
    // a ticketless overhead entry. `None` on older entries the server has
    // not classified.
    #[serde(default)]
    work_category: Option<String>,
    // Work-item names joined server-side so the list can show the
    // ticket/project and task name instead of a bare "Ticket"/"Project".
    #[serde(default)]
    ticket_number: Option<String>,
    #[serde(default)]
    ticket_title: Option<String>,
    #[serde(default)]
    project_name: Option<String>,
    #[serde(default)]
    task_title: Option<String>,
    #[serde(default)]
    notes: Option<String>,
    #[serde(default)]
    is_billable: bool,
    // "client" or "employee". The only field that tells
    // the MSP's own overhead apart from a client's unticketed work, because
    // `work_category` is derived from the absence of a ticket and a project
    // and reads "general" for both. `None` on an older server,
    // which reads as client work: the behaviour before the split.
    #[serde(default)]
    entry_kind: Option<String>,
    // The shared enum, not a free `String`, so an unknown wire tag
    // fails decoding instead of reaching the UI as raw text.
    #[serde(default)]
    billing_status: BillingStatus,
    // Creation / last-edit timestamps (server `TimeEntryResponse`
    // always carries them; `Option` tolerates an older server that omits
    // them). The approvals history derives a "Logged" event from `created_at`
    // and a "Edited" event when `updated_at` is strictly later.
    #[serde(default)]
    created_at: Option<DateTime<Utc>>,
    #[serde(default)]
    updated_at: Option<DateTime<Utc>>,
}

// ============================================================================
// Request bodies
//
// The write path has no tolerance argument: a field the server no longer
// accepts, or one whose type moved, should fail THIS build rather than reach
// a running server as JSON it will reject or silently drop. These structs
// stand in for `mokosh_types::time_tracking::CreateTimeEntryRequest`,
// `UpdateTimeEntryRequest` and `RejectTimesheetRequest`, which derive only
// `Deserialize` (they are the server's input types) and so cannot be
// serialized here until mokosh-types derives both. The `*_fields_are_all_*`
// functions in the tests below are what tie each one to its shared DTO: they
// destructure the shared request exhaustively and feed the bindings into the
// body struct, so an added, removed, renamed or retyped field is a compile
// error. This is the shape `src/pages/login.rs` already uses.
// ============================================================================

/// `POST /api/v1/time-entries`.
#[derive(Debug, Serialize)]
struct CreateTimeEntryBody {
    user_id: uuid::Uuid,
    date: NaiveDate,
    duration_minutes: Option<i32>,
    work_type_id: uuid::Uuid,
    // Omitted rather than sent as null, which is what the `json!` literal this
    // replaced also did: the server reads their presence, so the wire bytes
    // have to stay the same.
    #[serde(skip_serializing_if = "Option::is_none")]
    ticket_id: Option<uuid::Uuid>,
    #[serde(skip_serializing_if = "Option::is_none")]
    project_id: Option<uuid::Uuid>,
    #[serde(skip_serializing_if = "Option::is_none")]
    task_id: Option<uuid::Uuid>,
    work_category: Option<String>,
    company_id: Option<uuid::Uuid>,
    notes: Option<String>,
    is_billable: bool,
}

/// `PUT /api/v1/time-entries/{id}`.
#[derive(Debug, Serialize)]
struct UpdateTimeEntryBody {
    date: Option<NaiveDate>,
    duration_minutes: Option<i32>,
    work_type_id: Option<uuid::Uuid>,
    notes: Option<String>,
    is_billable: Option<bool>,
    // Sent even when null: the server direct-sets both (no COALESCE), so
    // omitting them would not preserve the entry's work item.
    ticket_id: Option<uuid::Uuid>,
    project_id: Option<uuid::Uuid>,
}

/// `POST /api/v1/timesheets/{user}/{week}/reject`.
#[derive(Debug, Serialize)]
struct RejectTimesheetBody {
    reason: String,
}

/// Hard upper bound on a single entry's duration, and the fallback per-day
/// cap when the tenant has not configured one. Kept as minutes.
// SPEC-14.1.1: hard upper bound on one entry; also the fallback per-day cap.
const MAX_SINGLE_ENTRY_MINUTES: i64 = 24 * 60;
const DEFAULT_MAX_MINUTES_PER_DAY: i64 = 24 * 60;

/// A ticket, used to populate the Work Item picker. Selecting one supplies
/// both `ticket_id` and the required `company_id` for the create request.
#[derive(Clone, Debug, Deserialize)]
struct TicketOption {
    id: uuid::Uuid,
    #[serde(default)]
    ticket_number: String,
    #[serde(default)]
    title: String,
    company_id: uuid::Uuid,
}

/// A project (`GET /api/v1/projects`) offered as a work item. Only
/// projects with a `company_id` are pickable, since a time entry needs a
/// company and a project's is optional.
#[derive(Clone, Debug, Deserialize)]
struct ProjectPick {
    id: uuid::Uuid,
    #[serde(default)]
    name: String,
    #[serde(default)]
    company_id: Option<uuid::Uuid>,
}

/// A task within the selected project (`GET /api/v1/projects/:id/tasks`).
#[derive(Clone, Debug, Deserialize)]
struct TaskPick {
    id: uuid::Uuid,
    #[serde(default)]
    title: String,
}

/// A week summary (`GET /api/v1/timesheets`). The endpoint aggregates a
/// `(user, week)` over `time_entries`; the grid pivots the raw entries
/// itself, so only the week-level `approval_status` is consumed here.
#[derive(Clone, Debug, Deserialize)]
struct RemoteTimesheet {
    #[serde(default)]
    approval_status: String,
}

/// Human label for the shared `BillingStatus`. The entry row used
/// to print the raw wire tag, so a billed-ready entry read "ready_to_bill".
fn billing_status_label(status: BillingStatus) -> &'static str {
    match status {
        BillingStatus::NotBilled => "Not Billed",
        BillingStatus::ReadyToBill => "Ready to Bill",
        BillingStatus::Billed => "Billed",
        // Fully covered by a block-hours allotment
        // the customer already paid for; never reaches an invoice.
        BillingStatus::Prepaid => "Prepaid",
    }
}

/// Start of the Monday-Sunday week that contains `date`.
/// The week a period tile covers, inclusive at BOTH ends.
///
/// The upper bound is the half that was missing: `date >= week_start` with
/// nothing above it counted a future-dated entry as this week's, and a time
/// entry can be dated forward.
// SPEC-14.1.2: the Monday-Sunday week is closed at both ends, including a
// future-dated entry.
pub(crate) fn week_bounds(today: NaiveDate) -> (NaiveDate, NaiveDate) {
    let start = monday_of_week(today);
    (start, start + Duration::days(6))
}

/// Whether a dated row falls in a closed window. One predicate, because the
/// five tiles must agree about what "this week" means or the row goes back to
/// implying a scale it does not have.
pub(crate) fn in_window(date: NaiveDate, start: NaiveDate, end: NaiveDate) -> bool {
    date >= start && date <= end
}

fn monday_of_week(date: NaiveDate) -> NaiveDate {
    let offset = match date.weekday() {
        Weekday::Mon => 0,
        Weekday::Tue => 1,
        Weekday::Wed => 2,
        Weekday::Thu => 3,
        Weekday::Fri => 4,
        Weekday::Sat => 5,
        Weekday::Sun => 6,
    };
    date - Duration::days(offset)
}

/// One pivoted row of the timesheet grid: a work item, the seven day buckets
/// it accumulates, and where its name came from.
///
/// A struct rather than the `(String, Option<Route>, [i64; 7])` tuple it
/// replaces, because it has a fourth member that is easy to read as
/// one of the other two at a call site: `tooltip` is the unresolved id, set
/// only when the response named no work item.
struct TimesheetRow {
    key: WorkItemKey,
    label: String,
    tooltip: Option<String>,
    route: Option<Route>,
    buckets: [i64; 7],
}

/// The pivot's dedup key for a time entry's work item, distinct from its
/// display `label`.
///
/// Two unresolved tickets (no `ticket_number`/`ticket_title`)
/// both render the placeholder label "Ticket", so grouping pivot rows by
/// `label` merged their minutes into one row and hid the second ticket
/// entirely. The id is always distinct per ticket/project even when its
/// name is not, so the pivot groups on this instead.
#[derive(PartialEq, Eq, Clone, Copy)]
// SPEC-14.1.3: the pivot groups by work-item id, never by its display label.
enum WorkItemKey {
    Ticket(uuid::Uuid),
    Project(uuid::Uuid),
    Internal,
}

fn work_item_key(e: &RemoteTimeEntry) -> WorkItemKey {
    if let Some(tid) = e.ticket_id {
        WorkItemKey::Ticket(tid)
    } else if let Some(pid) = e.project_id {
        WorkItemKey::Project(pid)
    } else {
        WorkItemKey::Internal
    }
}

/// The timesheet grid's label for one entry, with the tooltip that explains a
/// placeholder and the route to the work item.
///
/// Reads `ticket_number` / `ticket_title` / `project_name`, which the server
/// joins into the same response. The grid used to fetch
/// the whole of `GET /tickets` and `GET /projects` and join on id, printing
/// "Ticket 4f3a1b2c" from the id itself when the list was late, truncated by
/// pagination or simply failed. That fallback LOOKED like a degraded label and
/// was indistinguishable from a tenant whose ticket had been deleted.
///
/// `task_title` is deliberately not part of the label here, unlike the entry
/// list's `work_item_label`: the label is this grid's pivot KEY, so folding
/// the task into it would split one project row into one row per task. That is
/// a change to what the grid counts, not to where a name comes from, and
/// this is only the latter.
// SPEC-14.1.4: an unresolved ticket/project shows a placeholder label and
// logs the unresolved reference, never a fabricated name from an id.
fn grid_work_item(e: &RemoteTimeEntry) -> (String, Option<String>, Option<Route>) {
    use crate::utils::unresolved_person::unresolved;
    if let Some(tid) = e.ticket_id {
        let route = Some(Route::TicketDetail {
            id: tid.to_string(),
        });
        return match (e.ticket_number.as_deref(), e.ticket_title.as_deref()) {
            (Some(n), Some(t)) if !n.is_empty() && !t.is_empty() => {
                (format!("{n}: {t}"), None, route)
            }
            (Some(n), _) if !n.is_empty() => (n.to_string(), None, route),
            _ => {
                let shown = "Ticket";
                let tooltip = unresolved("time.timesheet_ticket", "ticket", Some(tid), shown);
                (shown.to_string(), Some(tooltip), route)
            }
        };
    }
    if let Some(pid) = e.project_id {
        let route = Some(Route::ProjectDetail {
            id: pid.to_string(),
        });
        return match e.project_name.as_deref() {
            Some(name) if !name.trim().is_empty() => (format!("Project: {name}"), None, route),
            _ => {
                let shown = "Project";
                let tooltip = unresolved("time.timesheet_project", "project", Some(pid), shown);
                (shown.to_string(), Some(tooltip), route)
            }
        };
    }
    // Neither: the MSP's own time. Not an unresolved reference, so no log.
    ("Internal".to_string(), None, None)
}

/// Human label for a time entry's work item: "Ticket {n}: {title}" or
/// "{project} · {task}" using the names joined server-side.
/// A ticketless general/overhead entry shows "General". Falls
/// back to the bare kind when a name is missing, or "-" when unlinked.
/// Pivots a week's entries into per-work-item rows with seven day buckets
/// (Mon..Sun), summing duration into each (row, weekday) cell. Each row also
/// carries a link to its work item's detail page (projects,
/// and tickets too for parity), or `None` for internal time.
///
/// Grouped by `work_item_key`, not by the `grid_work_item` label,
/// so two distinct unresolved tickets (both rendering the placeholder label
/// "Ticket") land in separate rows instead of merging into one.
fn pivot_timesheet_rows(entries: &[RemoteTimeEntry], start: NaiveDate) -> Vec<TimesheetRow> {
    let mut rows: Vec<TimesheetRow> = Vec::new();
    for e in entries {
        let day_idx = (e.date - start).num_days();
        if !(0..7).contains(&day_idx) {
            continue;
        }
        let key = work_item_key(e);
        let (label, tooltip, route) = grid_work_item(e);
        let pos = match rows.iter().position(|r| r.key == key) {
            Some(p) => p,
            None => {
                rows.push(TimesheetRow {
                    key,
                    label,
                    tooltip,
                    route,
                    buckets: [0; 7],
                });
                rows.len() - 1
            }
        };
        rows[pos].buckets[day_idx as usize] += e.duration_minutes;
    }
    rows
}

// SPEC-14.1.5: entry-list label precedence: ticket, then project (with
// task), then "General" for a server-classified overhead entry, else "-".
fn work_item_label(e: &RemoteTimeEntry) -> String {
    if e.ticket_id.is_some() {
        match (e.ticket_number.as_deref(), e.ticket_title.as_deref()) {
            (Some(n), Some(t)) => format!("Ticket {n}: {t}"),
            (Some(n), None) => format!("Ticket {n}"),
            _ => "Ticket".to_string(),
        }
    } else if e.project_id.is_some() {
        let p = e
            .project_name
            .clone()
            .unwrap_or_else(|| "Project".to_string());
        match e.task_title.as_deref() {
            Some(t) if !t.is_empty() => format!("{p} · {t}"),
            _ => p,
        }
    } else if e.work_category.as_deref() == Some("general") {
        // A deliberate overhead entry (no ticket, no project),
        // classified server-side. Distinguishes it from an unlinked "-".
        "General".to_string()
    } else {
        "-".to_string()
    }
}

/// Is this the MSP's own time rather than a client's?
///
/// Employee time can never be billed (the server settles `is_billable` from
/// the kind), so a list that only knows "billable" and "non-billable" files
/// the MSP's own overhead in with client work that simply has not been billed
/// yet, and nothing on the row says which is which.
// SPEC-14.1.6: an entry is the MSP's own time only when the server's
// `entry_kind` says "employee"; absent on an older server reads as client.
fn is_employee_time(e: &RemoteTimeEntry) -> bool {
    e.entry_kind.as_deref() == Some("employee")
}

/// Client work that has not been billed, which is what the
/// "Non-Billable" figure has always meant. Employee time is non-billable by
/// construction, so it is excluded here rather than inflating
/// every tenant's unbilled client work by the whole of its own overhead.
// SPEC-14.1.7: "Non-Billable" excludes the MSP's own (employee) time.
fn is_unbilled_client_work(e: &RemoteTimeEntry) -> bool {
    !e.is_billable && !is_employee_time(e)
}

/// Does this work-item selection produce the MSP's own time?
///
/// General is the only selection that does, and it does so on every tenant:
/// the form sends the tenant's internal company when it has one and no
/// company when it does not, and the server derives `employee` from both. A
/// ticket or a project always names a client, so it never does.
///
/// One definition, because two places act on the answer: the Billable
/// checkbox, which must not offer what the server will discard, and the
/// request body, which must not send it.
// SPEC-14.1.8: "general" is the only work-item selection the server bills
// never; the Billable checkbox and the submit body both key off this.
fn work_item_is_own_time(work_item: &str) -> bool {
    work_item == "general"
}

/// Time entry list page
// SPEC-14.1.9: GET /time-entries drives the list; a reachable fetch failure
// shows the inline error with an empty table, an unreachable server shows
// ContentUnavailable instead of an empty list.
#[component]
pub fn TimeEntryListPage() -> Element {
    use_page_title("Time Entries");
    let mut entries_resource = use_resource(|| async {
        let _gen = crate::hooks::fetch::active_tenant_generation();
        // Subscribe to reachability so the list auto-refetches the
        // instant the server comes back (paired with the recovery poll).
        let _reachable = crate::hooks::use_server_reachable();
        crate::hooks::fetch::api::get_all_authed::<RemoteTimeEntry>("/time-entries")
            .await
            .inspect_err(|e| tracing::error!("time entry list load failed: {e}"))
            .ok()
    });
    // Click-to-edit a time entry via the modal below.
    let mut selected_entry = use_signal(|| None::<RemoteTimeEntry>);

    // Resolve each entry's `work_type_id` to the work type's human name for
    // display, so the list shows e.g. "On-site Support" rather than a bare
    // UUID. Reads through the shared session cache so sibling pages that
    // also need the list do not refetch.
    let work_types_resource = crate::hooks::use_work_types(true);
    let work_type_name_by_id: std::collections::HashMap<uuid::Uuid, String> = work_types_resource
        .read_unchecked()
        .clone()
        .unwrap_or_default()
        .into_iter()
        .map(|w| (w.id, w.name))
        .collect();

    let snapshot = entries_resource.read_unchecked().clone();
    // `None` while loading; `Some(None)` on fetch failure; `Some(Some(rows))`.
    let is_loading = snapshot.is_none();
    let load_failed = matches!(&snapshot, Some(None));
    let entries: Vec<RemoteTimeEntry> = snapshot.flatten().unwrap_or_default();

    // A failed load while the server is flagged down is an outage,
    // not an empty list - render the honest unavailable state (which keeps the
    // nav + banner) instead of an empty time-entry table. A fetch that fails
    // while still reachable (a 4xx) keeps the inline notice + empty state below.
    let reachable = crate::hooks::use_server_reachable();
    if load_failed && !reachable {
        return rsx! {
            crate::components::ContentUnavailable { title: "Time Entries".to_string() }
        };
    }

    // Stat cards computed from the fetched entries (no hardcoded totals).
    //
    // Every tile is scoped to the same week, and the day comes
    // from the user's own zone. Before this, `Today` and `This Week` filtered
    // on the date while `Billable`, `Non-Billable` and `Own Time` carried no
    // date predicate at all, so five identical tiles in one row sat on two
    // different scales - and the unscoped three were not even all-time, they
    // were "however many rows this client managed to fetch", which is bounded
    // by `MAX_PAGES` and drifts as a tenant's history grows.
    // SPEC-14.1.10: every stat tile (Today, This week, Billable,
    // Non-billable, Own time) is scoped to the same user-local week.
    let today = crate::utils::datetime::user_today();
    let (week_start, week_end) = week_bounds(today);
    let this_week = |e: &RemoteTimeEntry| in_window(e.date, week_start, week_end);
    let hours = crate::utils::duration::fmt_duration;
    let today_h = hours(sum_minutes(&entries, |e| e.date == today));
    let week_h = hours(sum_minutes(&entries, this_week));
    let billable_h = hours(sum_minutes(&entries, |e| this_week(e) && e.is_billable));
    let nonbillable_h = hours(sum_minutes(&entries, |e| {
        this_week(e) && is_unbilled_client_work(e)
    }));
    let own_time_h = hours(sum_minutes(&entries, |e| {
        this_week(e) && is_employee_time(e)
    }));
    let total = entries.len();

    rsx! {
        PageHeader {
            title: "Time Entries",
            subtitle: "Track and manage time spent on work",
            actions: rsx! {
                LinkButton {
                    to: Route::TimeEntryNew {},
                        variant: ButtonVariant::Primary,
                        PlusIcon { size: IconSize::Small, class: "mr-2".to_string() }
                        "Log Time"
                    }
            },
        }

        // The day's clock, breaks and breakdown. Renders
        // nothing when the timesheets module is off, which the server says
        // with a 404 on `GET /workday`.
        crate::pages::work_day::WorkDayStrip {}

        // Two groups, visibly separated, each stating its scope.
        // One row of five states a single scale, and these are two: a period
        // total and a breakdown of that period by category.
        div { class: "grid grid-cols-1 gap-5 sm:grid-cols-2 mb-5",
            StatCard { label: "Today", value: "{today_h}" }
            StatCard { label: "This week", value: "{week_h}" }
        }
        h2 { class: "mb-2 text-sm font-medium text-muted", "This week, by category" }
        div { class: "grid grid-cols-1 gap-5 sm:grid-cols-3 mb-6",
            StatCard { label: "Billable", value: "{billable_h}" }
            StatCard { label: "Non-billable", value: "{nonbillable_h}" }
            StatCard { label: "Own time", value: "{own_time_h}" }
        }

        if load_failed {
            ErrorBanner { class: "mb-6", "Could not load time entries from the server." }
        }

        DataTable {
            total_items: total,
            current_page: 1,
            per_page: if total == 0 { 25 } else { total },
            columns: 6,
            Table {
                TableHead {
                    TableRow {
                        TableHeader { "Date" }
                        TableHeader { "Work Item" }
                        TableHeader { "Work Type" }
                        TableHeader { "Description" }
                        TableHeader { "Hours" }
                        TableHeader { "Billable" }
                    }
                }
                TableBody {
                    if is_loading {
                        TableRow { TableCell { class: "text-subtle", "Loading…" } }
                    } else if entries.is_empty() {
                        // Centered across the table, not left-aligned.
                        TableEmptyRow { columns: 6, class: "text-subtle italic", "No time logged yet." }
                    } else {
                        for e in entries.iter() {
                            {
                                let hrs = hours(e.duration_minutes);
                                let note = e
                                    .notes
                                    .clone()
                                    .filter(|s| !s.is_empty())
                                    .unwrap_or_else(|| "-".to_string());
                                let status = e.billing_status;
                                let wi_label = work_item_label(e);
                                // Prefer the server-sent
                                // `work_type_name`; fall back to the
                                // shared cache lookup for a row from a
                                // server that predates the field.
                                let wt_label = e
                                    .work_type_name
                                    .clone()
                                    .filter(|s| !s.is_empty())
                                    .or_else(|| {
                                        e.work_type_id
                                            .and_then(|id| work_type_name_by_id.get(&id).cloned())
                                    })
                                    .unwrap_or_else(|| "-".to_string());
                                let entry = e.clone();
                                let row_key = e.id.to_string();
                                rsx! {
                                    TableRow {
                                        // Stable id per entry, so a re-render
                                        // from a sibling edit does not force
                                        // every row to re-mount.
                                        key: "{row_key}",
                                        clickable: true,
                                        onclick: move |_| selected_entry.set(Some(entry.clone())),
                                        TableCell { class: "text-muted", "{e.date}" }
                                        TableCell {
                                            if let Some(tid) = e.ticket_id {
                                                // Stop the link click from also opening the
                                                // row's edit modal; let it just navigate.
                                                span {
                                                    onclick: move |evt: MouseEvent| evt.stop_propagation(),
                                                    Link {
                                                        to: Route::TicketDetail { id: tid.to_string() },
                                                        class: "font-medium text-accent hover:opacity-90",
                                                        "{wi_label}"
                                                    }
                                                }
                                            } else if let Some(pid) = e.project_id {
                                                // Link the project like the ticket
                                                // above. stop_propagation so the link
                                                // navigates instead of opening the edit modal.
                                                span {
                                                    onclick: move |evt: MouseEvent| evt.stop_propagation(),
                                                    Link {
                                                        to: Route::ProjectDetail { id: pid.to_string() },
                                                        class: "font-medium text-accent hover:opacity-90",
                                                        "{wi_label}"
                                                    }
                                                }
                                            } else if e.work_category.as_deref()
                                                == Some("general")
                                            {
                                                // A ticketless overhead entry. No
                                                // detail page to link to, so render the
                                                // "General" label as plain content.
                                                span { class: "font-medium text-content", "{wi_label}" }
                                            } else {
                                                span { class: "text-subtle", "-" }
                                            }
                                        }
                                        TableCell { class: "text-muted", "{wt_label}" }
                                        TableCell { class: "max-w-xs truncate", "{note}" }
                                        TableCell { class: "font-medium", "{hrs}" }
                                        TableCell {
                                            if is_employee_time(e) {
                                                // The MSP's own time. Not
                                                // "Non-Billable", which reads as client
                                                // work nobody has billed yet; this can
                                                // never be billed at all.
                                                Badge { variant: BadgeVariant::Blue, "Own time" }
                                            } else if e.is_billable {
                                                Badge { variant: BadgeVariant::Green, "Billable" }
                                            } else {
                                                Badge { variant: BadgeVariant::Gray, "Non-Billable" }
                                            }
                                            if status != BillingStatus::NotBilled {
                                                span { class: "ml-2 text-xs text-subtle", "{billing_status_label(status)}" }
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

        if let Some(entry) = selected_entry() {
            TimeEntryEditModal {
                entry,
                onclose: move |_| selected_entry.set(None),
                onsaved: move |_| {
                    selected_entry.set(None);
                    entries_resource.restart();
                },
            }
        }
    }
}

/// Sum `duration_minutes` over the entries matching `pred`.
fn sum_minutes(entries: &[RemoteTimeEntry], pred: impl Fn(&RemoteTimeEntry) -> bool) -> i64 {
    entries
        .iter()
        .filter(|e| pred(e))
        .map(|e| e.duration_minutes)
        .sum()
}

/// Minutes rendered using the user's chosen duration format (decimal
/// "1.5h" or H:MM "1:30"); see `crate::utils::duration`.
fn fmt_hours(minutes: i64) -> String {
    crate::utils::duration::fmt_duration(minutes)
}

/// First 8 chars of a UUID, for a compact label when a name isn't loaded.
fn short_id(id: uuid::Uuid) -> String {
    id.to_string().chars().take(8).collect()
}

/// Optional ticket prefill carried on the Log Time URL
/// (`/time/new?ticket_id=<uuid>`). The ticket-detail "Log Time" affordance
/// links here so the work-item picker opens with that ticket preselected,
/// instead of dropping the user into an empty form they have to re-search.
/// Returns the `work_item` select value (`ticket:<uuid>`) or empty.
///
/// Read off the router rather than the browser URL, so the
/// desktop build gets the prefill the `Link` actually carried.
// SPEC-14.1.11: `?ticket_id=` / `?project_id=` on the Log Time route
// preselects that work item; an unparseable or absent id leaves it empty.
fn read_ticket_prefill_from_url() -> String {
    #[cfg(feature = "app")]
    {
        if let Some(search) = crate::platform::location::current_query() {
            return ticket_prefill_from(&search);
        }
    }
    String::new()
}

/// Pure core of [`read_ticket_prefill_from_url`], so the rule is testable
/// without a location.
#[cfg_attr(not(feature = "app"), allow(dead_code))]
fn ticket_prefill_from(search: &str) -> String {
    let params = crate::utils::url::QueryString::parse(search);
    let id = params.get("ticket_id").unwrap_or_default();
    if uuid::Uuid::parse_str(&id).is_ok() {
        return format!("ticket:{id}");
    }
    // Also honour `?project_id=` so the project-detail "Log
    // Time" affordance can pre-select that project in the work-item
    // picker. Mirrors the existing ticket prefill (the picker value is
    // the `project:<uuid>` / `ticket:<uuid>` discriminator).
    let pid = params.get("project_id").unwrap_or_default();
    if uuid::Uuid::parse_str(&pid).is_ok() {
        return format!("project:{pid}");
    }
    String::new()
}

/// New time entry page
#[component]
pub fn TimeEntryNewPage() -> Element {
    use_page_title("Log Time");
    let auth = crate::hooks::auth::use_auth();
    // Seed the work-item picker from `?ticket_id=` when linked from a
    // ticket; falls back to empty for direct navigation (no regression).
    let mut work_item = use_signal(read_ticket_prefill_from_url);
    let mut task = use_signal(String::new);
    let mut work_type = use_signal(String::new);
    let mut hours = use_signal(String::new);
    let mut description = use_signal(String::new);
    let mut is_billable = use_signal(|| true);
    let mut is_submitting = use_signal(|| false);
    let mut error = use_signal(String::new);
    // Per-field inline error slots, fed by the FormGuard in the submit
    // handler. The form-level `error` banner is kept for the cross-field /
    // resolution / daily-cap messages that have no single field to attach to.
    let mut work_item_error = use_signal(String::new);
    let mut work_type_error = use_signal(String::new);
    let mut hours_error = use_signal(String::new);
    let mut description_error = use_signal(String::new);

    // Work items come from two sources: tickets (supply ticket_id +
    // company_id) and projects (supply project_id + their company_id). The
    // select value is prefixed `ticket:` / `project:` to tell them apart.
    let tickets_resource = use_resource(|| async {
        let _gen = crate::hooks::fetch::active_tenant_generation();
        crate::hooks::fetch::api::get_all_authed::<TicketOption>("/tickets")
            .await
            .unwrap_or_else(|e| {
                // Best-effort: the work-item select falls back to whatever
                // other source loaded, so log why the tickets are missing.
                tracing::warn!("ticket option load failed: {e}");
                Vec::new()
            })
    });
    let projects_resource = use_resource(|| async {
        let _gen = crate::hooks::fetch::active_tenant_generation();
        crate::hooks::fetch::api::get_all_authed::<ProjectPick>("/projects")
            .await
            .unwrap_or_else(|e| {
                tracing::warn!("project option load failed: {e}");
                Vec::new()
            })
    });
    let work_types_resource = crate::hooks::use_work_types(true);
    // Tasks for the selected project (only when a project work item is
    // picked); re-runs when `work_item` changes.
    let tasks_resource = use_resource(move || {
        let wi = work_item();
        async move {
            if let Some(pid) = wi.strip_prefix("project:") {
                let pid = pid.to_string();
                let _gen = crate::hooks::fetch::active_tenant_generation();
                crate::hooks::fetch::api::get_all_authed::<TaskPick>(&format!(
                    "/projects/{pid}/tasks"
                ))
                .await
                .unwrap_or_else(|e| {
                    // Best-effort: the task select is optional, but an empty
                    // one must not look like a project with no tasks.
                    tracing::warn!("task load failed for project {pid}: {e}");
                    Vec::new()
                })
            } else {
                Vec::new()
            }
        }
    });

    // The configured per-day cap (minutes). An unset cap or any
    // fetch failure falls back to the 24h default so a settings outage never
    // blocks logging; the server still enforces the real cap.
    let cap_resource = use_resource(|| async {
        let _gen = crate::hooks::fetch::active_tenant_generation();
        #[cfg(feature = "app")]
        {
            // SPEC-14.1.12: the per-day cap setting must hold a whole number
            // of hours from 1 to 24; any other value, an unset setting, or a
            // read failure falls back to the 24h default and logs why.
            match crate::modules::tenant_settings::get("time_tracking", "max_hours_per_day").await {
                Ok(Some(value)) => {
                    match value.as_i64().filter(|h| (1..=24).contains(h)) {
                        Some(h) => h * 60,
                        None => {
                            tracing::warn!("per-day cap holds {value}, not 1..=24 hours; using the 24h default");
                            DEFAULT_MAX_MINUTES_PER_DAY
                        }
                    }
                }
                Ok(None) => {
                    tracing::debug!("no per-day cap configured, using the 24h default");
                    DEFAULT_MAX_MINUTES_PER_DAY
                }
                // A real settings failure: the 24h fallback hides it unless
                // it is logged.
                Err(e) => {
                    tracing::warn!("per-day cap load failed, using the 24h default: {e}");
                    DEFAULT_MAX_MINUTES_PER_DAY
                }
            }
        }
        #[cfg(not(feature = "app"))]
        {
            DEFAULT_MAX_MINUTES_PER_DAY
        }
    });

    // Minutes already logged by this user for today, so the cap
    // check below sees the day's running total. The page always logs against
    // today (see `date` in the submit handler). Any failure falls back to 0.
    // SPEC-14.1.13: today's running total is scoped to the user's own day
    // and paged in full; a read failure is treated as 0 and logged, which
    // skips the client pre-flight cap check but not the server's own check.
    let today_total_resource = use_resource(move || async move {
        let _gen = crate::hooks::fetch::active_tenant_generation();
        // The user's day, not the UTC one. A cap check against the
        // wrong day is the worst shape of this bug on the page - it either
        // refuses a legitimate entry or lets the day run over.
        let today = crate::utils::datetime::user_today();
        let user_id = auth.read().user.as_ref().map(|u| u.id)?;
        // Page the whole day. The old `per_page=500` was clamped
        // to 100 by the server, so a busy day undercounted its own total and
        // the cap check silently passed.
        let path = format!("/time-entries?user_id={user_id}&date_from={today}&date_to={today}");
        match crate::hooks::fetch::api::get_all_authed::<RemoteTimeEntry>(&path).await {
            Ok(rows) => Some(rows.iter().map(|e| e.duration_minutes).sum::<i64>()),
            Err(e) => {
                // `None` here is also what "still loading" looks like, so the
                // log is the only thing that says the cap pre-flight was
                // skipped because the read failed rather than not finishing.
                tracing::error!(
                    "today's logged total failed to load, skipping the per-day cap pre-flight: {e}"
                );
                None
            }
        }
    });

    let tickets = tickets_resource
        .read_unchecked()
        .clone()
        .unwrap_or_default();
    let projects = projects_resource
        .read_unchecked()
        .clone()
        .unwrap_or_default();
    let work_types = work_types_resource
        .read_unchecked()
        .clone()
        .unwrap_or_default();
    let tasks = tasks_resource.read_unchecked().clone().unwrap_or_default();

    // Snapshots captured by the submit closure for the pre-flight day-cap
    // check. Both are `Some` only once their resource resolves;
    // while loading, the pre-flight check is skipped and the server enforces.
    let cap_minutes: i64 = (*cap_resource.read_unchecked()).unwrap_or(DEFAULT_MAX_MINUTES_PER_DAY);
    let existing_today_minutes: Option<i64> = (*today_total_resource.read_unchecked()).flatten();

    // The tenant's own-company id, the company_id a
    // General / overhead entry is attributed to. Sourced from the cached
    // `/auth/me` user. `None` is no longer a dead end. The server
    // made the column nullable, so an overhead entry with no company at all
    // is a legal row the server reads as employee time. We still send the
    // own-company when the tenant has one, purely so existing overhead stays
    // attributed where it already is.
    let own_company_id: Option<uuid::Uuid> =
        auth.read().user.as_ref().and_then(|u| u.own_company_id);

    // The Select component already renders its own disabled
    // placeholder option from the `placeholder: "Select work item"` prop
    // below, so seeding a second `("", "Select a work item")` row here
    // produced two near-identical empty entries in the dropdown. Start
    // empty and let the Select's placeholder do that job.
    let mut work_item_options: Vec<SelectOption> = Vec::new();
    // A deliberate General (no ticket or project) overhead entry,
    // modeled like the required Work Type field. Always offered.
    // It was disabled on a tenant with no own-company because the column was
    // NOT NULL and there was nothing to put there, which left exactly the
    // people with no internal company unable to log their own time at all.
    // There is no longer a company to invent.
    work_item_options.push(SelectOption::new(
        "general",
        "General (no ticket or project)",
    ));
    work_item_options.extend(tickets.iter().map(|t| {
        SelectOption::new(
            format!("ticket:{}", t.id),
            format!("Ticket {}: {}", t.ticket_number, t.title),
        )
    }));
    // Only projects with a company can take a time entry (company_id is
    // required and a project's is optional).
    work_item_options.extend(
        projects.iter().filter(|p| p.company_id.is_some()).map(|p| {
            SelectOption::new(format!("project:{}", p.id), format!("Project: {}", p.name))
        }),
    );
    let mut work_type_options = vec![SelectOption::new("", "Select a work type")];
    work_type_options.extend(
        work_types
            .iter()
            .map(|w| SelectOption::new(w.id.to_string(), w.name.clone())),
    );
    let mut task_options = vec![SelectOption::new("", "No specific task")];
    task_options.extend(
        tasks
            .iter()
            .map(|t| SelectOption::new(t.id.to_string(), t.title.clone())),
    );

    let is_project_item = work_item.read().starts_with("project:");
    // A General selection is the employee's own time, whether it
    // names the tenant's internal company or no company at all, and the server
    // settles `is_billable` from the kind rather than from the request. So a
    // ticked Billable box on this selection is discarded server-side.
    let is_general_item = work_item_is_own_time(work_item.read().as_str());
    let billable_help = if is_general_item {
        "General time is your own, not a client's, so it is never billed."
    } else {
        "Mark this time entry as billable to the customer"
    };
    let tickets_for_submit = tickets.clone();
    let projects_for_submit = projects.clone();
    let err = error.read().clone();

    // N/A for ContentUnavailable - this is a write (create) form, not
    // a data-display page. The tickets / projects / work-types / tasks resources
    // above are all SECONDARY lookups that degrade to empty dropdowns, so there
    // is no primary resource whose absence means "no meaningful content". We only
    // gate the write: block the submit while the server is unreachable so a click
    // can't silently fail (`can_mutate` re-enables itself on reconnect).
    // SPEC-14.1.36: every time-tracking write (create, edit, delete, submit,
    // withdraw, approve, reject) is blocked while the server is unreachable.
    let can_mutate = crate::hooks::use_can_mutate();
    let can_write = crate::hooks::use_auth().read().can_write();

    let crumbs = vec![
        crate::components::BreadcrumbItem {
            label: "Time".to_string(),
            route: Some(Route::TimeEntryList {}),
        },
        crate::components::BreadcrumbItem {
            label: "Log Time".to_string(),
            route: None,
        },
    ];

    rsx! {
        PageHeader {
            title: "Log Time",
            subtitle: "Record time spent on work",
            breadcrumbs: rsx! {
                crate::components::Breadcrumbs { items: crumbs }
            },
        }

        Card {
            form {
                class: "space-y-6",
                onsubmit: move |e: FormEvent| {
                    e.prevent_default();
                    error.set(String::new());
                    let wi = work_item.read().clone();
                    let wtid = work_type.read().clone();
                    let hrs = hours.read().clone();
                    let desc = description.read().trim().to_string();
                    let billable = *is_billable.read();

                    // Validate every required field through the shared
                    // FormGuard so all "you forgot to fill X" failures surface at
                    // once (each in its own inline slot) and the first is focused.
                    // Description is now enforced (it carried the asterisk but was
                    // never validated). The cross-field resolution and per-day cap
                    // errors below have no single field, so they stay on the
                    // form-level banner.
                    // SPEC-14.1.14: Work item, Work type and Description are
                    // required on the Log Time form; every violation surfaces
                    // at once, each in its own field slot.
                    let mut guard = FormGuard::new();
                    work_item_error
                        .set(guard.field("work_item", &wi, "Work item", &[Rule::Required]));
                    work_type_error
                        .set(guard.field("work_type", &wtid, "Work type", &[Rule::Required]));
                    description_error
                        .set(guard.field("description", &desc, "Description", &[Rule::Required]));

                    // The Hours field is free-text (it accepts H:MM as well as
                    // decimal), so it keeps its custom parse: 0 < t <= 24h (the
                    // hard single-entry bound). It reports through
                    // the guard so it joins the same up-front pass.
                    // SPEC-14.1.15: Hours accepts decimal ("2.5") or H:MM
                    // ("1:30") free text; the parsed duration must be greater
                    // than 0 and at most 24h, or the field reports an error
                    // and the submit is blocked.
                    let duration_minutes =
                        match crate::utils::duration::parse_input_to_minutes(&hrs) {
                            Some(m) if m > 0 && m <= MAX_SINGLE_ENTRY_MINUTES => {
                                hours_error.set(String::new());
                                Some(m)
                            }
                            _ => {
                                hours_error.set(
                                    "Enter time as hours (2.5) or H:MM (1:30), greater than 0 and at most 24h."
                                        .to_string(),
                                );
                                guard.note_invalid(Some("hours"));
                                None
                            }
                        };

                    if guard.blocked() {
                        return;
                    }
                    // Past the guard: Hours parsed to a valid duration.
                    let Some(duration_minutes) = duration_minutes else {
                        return;
                    };
                    // Pre-flight per-day cap check. Once today's
                    // existing total is known, block (before the network
                    // call) any entry that would push the day over the
                    // configured cap, naming the cap and the minutes left.
                    // SPEC-14.1.16: client pre-flight blocks a submit that
                    // would push today's logged total over the configured
                    // per-day cap, naming the cap and the minutes left; the
                    // server still enforces the cap itself on every submit.
                    if let Some(existing) = existing_today_minutes {
                        if existing + duration_minutes > cap_minutes {
                            let remaining = (cap_minutes - existing).max(0);
                            error.set(format!(
                                "This entry would put today's total over the {}h/day cap. \
                                 You have {} minute(s) left to log today.",
                                cap_minutes / 60,
                                remaining,
                            ));
                            return;
                        }
                    }
                    // Resolve the work item into (ticket_id, project_id,
                    // task_id, company_id, work_category). A ticket carries
                    // its company; a project carries its own (required,
                    // which is why the picker only lists projects that have
                    // one). A "general" selection carries no work
                    // item and attributes to the tenant's own company; the
                    // server classifies it via work_category.
                    // SPEC-14.1.17: a General selection attributes to the
                    // tenant's own company when one exists, else to none,
                    // never blocked for lacking an internal company.
                    let (ticket_id, project_id, task_id, company_id, work_category) =
                        if wi == "general" {
                            // The MSP's own time. Send the tenant's
                            // own-company when it has one, and no company at
                            // all when it has none; the server reads both as
                            // employee time, so the two tenants get the same
                            // kind of row and neither is refused.
                            (None, None, None, own_company_id, "general")
                        } else if let Some(tid) = wi.strip_prefix("ticket:") {
                            match tickets_for_submit.iter().find(|t| t.id.to_string() == tid) {
                                Some(t) => {
                                    (Some(t.id), None, None, Some(t.company_id), "ticketed")
                                }
                                None => {
                                    error.set("Could not resolve the ticket.".to_string());
                                    return;
                                }
                            }
                        } else if let Some(pid) = wi.strip_prefix("project:") {
                            match projects_for_submit.iter().find(|p| p.id.to_string() == pid) {
                                Some(p) => match p.company_id {
                                    Some(cid) => {
                                        // The picker's values are
                                        // `TaskPick::id`, so an unparseable one
                                        // is a bug here, not bad user input.
                                        // Say so rather than posting a string
                                        // the server will reject.
                                        let tk = task.read().trim().to_string();
                                        let tk = if tk.is_empty() {
                                            None
                                        } else {
                                            match uuid::Uuid::parse_str(&tk) {
                                                Ok(id) => Some(id),
                                                Err(e) => {
                                                    tracing::error!("task option is not a uuid ({tk:?}): {e}");
                                                    error.set(
                                                        "Could not resolve the task; refresh the page and try again."
                                                            .to_string(),
                                                    );
                                                    return;
                                                }
                                            }
                                        };
                                        (None, Some(p.id), tk, Some(cid), "project")
                                    }
                                    // SPEC-14.1.18: only a project with a
                                    // company is pickable; a companyless one
                                    // is refused rather than sent.
                                    None => {
                                        error.set(
                                            "That project has no company; pick a ticket or a project with a company."
                                                .to_string(),
                                        );
                                        return;
                                    }
                                },
                                None => {
                                    error.set("Could not resolve the project.".to_string());
                                    return;
                                }
                            }
                        } else {
                            error.set("Please pick a work item.".to_string());
                            return;
                        };
                    let user_id = match auth.read().user.as_ref().map(|u| u.id) {
                        Some(id) => id,
                        None => {
                            error.set("Not signed in.".to_string());
                            return;
                        }
                    };
                    // The Work Type select's values are
                    // `WorkTypeOption::id`, so this only fails when the option
                    // list itself is wrong. The old `json!` body posted the raw
                    // string and let the server answer 422.
                    let work_type_id = match uuid::Uuid::parse_str(&wtid) {
                        Ok(id) => id,
                        Err(e) => {
                            tracing::error!("work-type option is not a uuid ({wtid:?}): {e}");
                            work_type_error.set(
                                "Pick a work type from the list; refresh the page if it is empty."
                                    .to_string(),
                            );
                            return;
                        }
                    };
                    // Match the server rather than send it something
                    // it will drop. The server makes employee time non-billable
                    // whatever the request says, and General is employee time.
                    let billable = billable && !work_item_is_own_time(&wi);
                    // The date this entry is BILLED under, so the
                    // UTC day was the costliest instance of the bug: a
                    // technician west of UTC logging in the evening dated the
                    // entry tomorrow. "Today" is the
                    // user's, and the server dates a time entry the same way
                    // when the request names no date.
                    let date = crate::utils::datetime::user_today();
                    // Bounded to 1..=MAX_SINGLE_ENTRY_MINUTES by the parse above,
                    // so the narrowing to the server's `i32` cannot lose a digit.
                    let duration_minutes = duration_minutes as i32;

                    is_submitting.set(true);
                    spawn(async move {
                        #[cfg(feature = "app")]
                        {
                            let body = CreateTimeEntryBody {
                                user_id,
                                date,
                                duration_minutes: Some(duration_minutes),
                                work_type_id,
                                ticket_id,
                                project_id,
                                task_id,
                                // Classify the entry so
                                // reports split overhead ("general") from
                                // client-attributable work. "ticketed" with
                                // a ticket and "project" with a project both
                                // pass the server's derive_work_category
                                // consistency check.
                                work_category: Some(work_category.to_string()),
                                // Null on a tenant with no internal
                                // company. The server treats that as a legal employee
                                // entry rather than a 400.
                                company_id,
                                notes: Some(desc),
                                is_billable: billable,
                            };
                            match crate::hooks::fetch::api::post_authed_typed::<serde_json::Value, _>(
                                "/time-entries",
                                &body,
                            )
                            .await
                            {
                                Ok(_) => {
                                    dioxus::prelude::navigator().push(Route::TimeEntryList {});
                                }
                                // Surface the server's day-cap
                                // rejection (409/422, e.g. a
                                // race past the pre-flight check) and any
                                // other validation message in the banner.
                                Err(e) => {
                                    error.set(format!(
                                        "Could not save time entry: {}",
                                        e.user_message()
                                    ));
                                }
                            }
                        }
                        is_submitting.set(false);
                    });
                },

                if !err.is_empty() {
                    ErrorBanner { "{err}" }
                }

                div { class: "grid grid-cols-1 gap-6 sm:grid-cols-2",
                    Select {
                        name: "work_item",
                        label: "Work Item",
                        options: work_item_options,
                        value: work_item.read().clone(),
                        placeholder: "Select work item",
                        required: true,
                        rules: vec![Rule::Required],
                        error: work_item_error.read().clone(),
                        onchange: move |e: FormEvent| {
                            work_item_error.set(String::new());
                            work_item.set(e.value());
                            // Reset the task when the work item changes so a
                            // stale task from a previous project isn't kept.
                            task.set(String::new());
                        },
                    }
                    Select {
                        name: "work_type",
                        label: "Work Type",
                        options: work_type_options,
                        value: work_type.read().clone(),
                        placeholder: "Select work type",
                        required: true,
                        rules: vec![Rule::Required],
                        error: work_type_error.read().clone(),
                        onchange: move |e: FormEvent| {
                            work_type_error.set(String::new());
                            work_type.set(e.value());
                        },
                    }
                }

                if is_project_item {
                    Select {
                        name: "task",
                        label: "Task (optional)",
                        options: task_options,
                        value: task.read().clone(),
                        onchange: move |e: FormEvent| task.set(e.value()),
                    }
                }

                crate::components::Input {
                    name: "hours",
                    label: "Hours",
                    // Free-text so H:MM (e.g. "0:30") can be typed; a
                    // type="number" input blocks the colon.
                    // Validation lives in the submit handler (free-text
                    // parse, not a simple `rules` rule), surfaced inline
                    // via `hours_error`.
                    r#type: "text",
                    placeholder: "2, 2.5, or 1:30",
                    help: "Decimal hours or H:MM.",
                    required: true,
                    error: hours_error.read().clone(),
                    value: hours.read().clone(),
                    oninput: move |e: FormEvent| {
                        hours_error.set(String::new());
                        hours.set(e.value());
                    },
                }

                crate::components::Textarea {
                    name: "description",
                    label: "Description",
                    placeholder: "What did you work on?",
                    rows: 3,
                    required: true,
                    rules: vec![Rule::Required],
                    error: description_error.read().clone(),
                    value: description.read().clone(),
                    oninput: move |e: FormEvent| {
                        description_error.set(String::new());
                        description.set(e.value());
                    },
                }

                crate::components::Checkbox {
                    name: "billable",
                    label: "Billable",
                    // Off and locked on General, where the server
                    // will not bill it. The signal itself is left alone, so
                    // picking a ticket or project again restores the choice.
                    checked: *is_billable.read() && !is_general_item,
                    disabled: is_general_item,
                    help: billable_help.to_string(),
                    // Drive state from the event's actual checked
                    // value (re-anchoring to the DOM) instead of inverting
                    // stored state, which could desync a controlled checkbox
                    // so clicks appeared to do nothing. Matches the working
                    // `certified` checkbox.
                    onchange: move |e: FormEvent| is_billable.set(e.checked()),
                }

                div { class: "flex justify-end space-x-3",
                    LinkButton {
                        to: Route::TimeEntryList {},
                            variant: ButtonVariant::Secondary,
                            "Cancel"
                        }
                    Button {
                        r#type: "submit",
                        variant: ButtonVariant::Primary,
                        loading: *is_submitting.read(),
                        // Block submit while the server is down or the caller is ReadOnly.
                        disabled: !can_mutate || !can_write,
                        title: (!can_mutate).then(|| "Can't save while the server is unreachable".to_string()),
                        "Save Time Entry"
                    }
                }
            }
        }
    }
}

/// Timesheets page. Builds the weekly grid by pivoting the signed-in user's
/// `time_entries` for the selected week (the `/timesheets` summary endpoint
/// returns week totals, not the per-work-item/day breakdown the grid needs),
/// shows the week's approval status, and wires the Submit action.
// SPEC-14.1.19: the weekly grid is pivoted client-side from the user's own
// time entries for the selected week, keyed by the user's local day.
#[component]
pub fn TimesheetsPage() -> Element {
    use_page_title("Timesheets");
    let auth = crate::hooks::auth::use_auth();
    // The user's day decides which week opens, so a timesheet does
    // not jump a week early for anyone east of UTC or a week late west of it.
    let today = crate::utils::datetime::user_today();
    let mut week_start = use_signal(|| monday_of_week(today));
    let mut is_submitting = use_signal(|| false);
    let mut action_msg = use_signal(String::new);
    let mut action_err = use_signal(String::new);
    // Submit-confirmation modal + certification gate, and withdraw.
    let mut show_submit_modal = use_signal(|| false);
    let mut certified = use_signal(|| false);
    let mut is_withdrawing = use_signal(|| false);

    // The selected week's entries, scoped to the signed-in user. Reading
    // `week_start`/`auth` inside makes the resource re-run when they change.
    let entries_resource = use_resource(move || async move {
        let _gen = crate::hooks::fetch::active_tenant_generation();
        // Subscribe to reachability so the week auto-refetches when
        // the server returns (paired with the recovery poll).
        let _reachable = crate::hooks::use_server_reachable();
        let start = week_start();
        let end = start + Duration::days(6);
        let user_id = auth.read().user.as_ref().map(|u| u.id)?;
        let path = format!("/time-entries?user_id={user_id}&date_from={start}&date_to={end}");
        crate::hooks::fetch::api::get_all_authed::<RemoteTimeEntry>(&path)
            .await
            .inspect_err(|e| tracing::error!("timesheet week load failed for {user_id}: {e}"))
            .ok()
    });

    // The week summary, for the approval-status badge.
    let summary_resource = use_resource(move || async move {
        let _gen = crate::hooks::fetch::active_tenant_generation();
        let start = week_start();
        let user_id = auth.read().user.as_ref().map(|u| u.id)?;
        // Not a collection read. This filters to one user's one
        // week and takes the first match, so the server's default page size
        // cannot truncate anything that would be rendered.
        let path = format!("/timesheets?user_id={user_id}&week={start}");
        // A failed read lands on the same `None` as "this week was never
        // submitted", which the badge renders as "Not submitted", so log it.
        crate::hooks::fetch::api::get_authed::<Paginated<RemoteTimesheet>>(&path)
            .await
            .map_err(|e| tracing::warn!("week approval status load failed: {e}"))
            .ok()
            .and_then(|p| p.data.into_iter().next())
    });

    let snapshot = entries_resource.read_unchecked().clone();
    // `None` while loading; `Some(None)` on fetch failure (or no signed-in
    // user yet); `Some(Some(rows))` once loaded.
    let is_loading = snapshot.is_none();
    let load_failed = matches!(&snapshot, Some(None));
    let entries: Vec<RemoteTimeEntry> = snapshot.flatten().unwrap_or_default();

    // A failed load while the server is flagged down is an outage,
    // not an empty week - render the honest unavailable state (keeping the nav
    // + banner) instead of an empty timesheet grid. A fetch that fails while
    // still reachable keeps the inline "Could not load" row below. Writes are
    // blocked while down; `can_mutate` disables Submit / Withdraw.
    let reachable = crate::hooks::use_server_reachable();
    let can_mutate = crate::hooks::use_can_mutate();
    let can_write = crate::hooks::use_auth().read().can_write();
    if load_failed && !reachable {
        return rsx! {
            crate::components::ContentUnavailable { title: "Timesheets".to_string() }
        };
    }

    let start = week_start();
    let end = start + Duration::days(6);

    let rows = pivot_timesheet_rows(&entries, start);
    let mut daily_totals = [0i64; 7];
    for row in &rows {
        for (i, m) in row.buckets.iter().enumerate() {
            daily_totals[i] += m;
        }
    }
    let grand_total: i64 = daily_totals.iter().sum();
    let has_entries = !rows.is_empty();

    let week_label = week_range_label(start, end);

    // Week-level approval status -> badge.
    let approval = summary_resource
        .read_unchecked()
        .clone()
        .flatten()
        .map(|s| s.approval_status)
        .unwrap_or_default();
    let (status_variant, status_text) = match approval.as_str() {
        "approved" => (BadgeVariant::Green, "Approved"),
        "rejected" => (BadgeVariant::Red, "Rejected"),
        "pending" => (BadgeVariant::Yellow, "Pending approval"),
        _ => (BadgeVariant::Gray, "Not submitted"),
    };
    // SPEC-14.1.20: a pending week can only be withdrawn back to draft; a
    // draft or rejected week can only be (re)submitted; an approved week can
    // be neither.
    let already_approved = approval == "approved";
    let is_pending = approval == "pending";
    // Make the empty-week state self-explanatory. The current week
    // drives the "jump back" control; the hint explains why Submit is greyed
    // out (no time logged) rather than leaving the user with a dead button.
    let current_week = monday_of_week(today);
    let is_current_week = start == current_week;
    let show_no_entries_hint = !is_pending && !already_approved && !has_entries;
    let submitting = *is_submitting.read();
    let withdrawing = *is_withdrawing.read();
    let msg = action_msg.read().clone();
    let err = action_err.read().clone();

    rsx! {
        PageHeader {
            title: "Timesheets",
            subtitle: "Weekly timesheet management",
            actions: rsx! {
                div { class: "flex items-center gap-3",
                    Badge { variant: status_variant, "{status_text}" }
                    if is_pending {
                        // Submitted, not yet approved: allow withdrawal.
                        Button {
                            variant: ButtonVariant::Secondary,
                            loading: withdrawing,
                            // Block withdraw while the server is down or the caller is ReadOnly.
                            disabled: !can_mutate || !can_write,
                            title: (!can_mutate).then(|| "Can't withdraw while the server is unreachable".to_string()),
                            onclick: move |_| {
                                action_msg.set(String::new());
                                action_err.set(String::new());
                                let start = week_start();
                                let user_id = match auth.read().user.as_ref().map(|u| u.id) {
                                    Some(id) => id,
                                    None => {
                                        action_err.set("Not signed in.".to_string());
                                        return;
                                    }
                                };
                                is_withdrawing.set(true);
                                let mut sr = summary_resource;
                                let mut er = entries_resource;
                                spawn(async move {
                                    #[cfg(feature = "app")]
                                    {
                                        let path = format!("/timesheets/{user_id}/{start}/withdraw");
                                        match crate::hooks::fetch::api::post_authed::<
                                            serde_json::Value,
                                            _,
                                        >(&path, &serde_json::json!({}))
                                            .await
                                        {
                                            Ok(_) => {
                                                action_msg
                                                    .set("Timesheet withdrawn back to draft.".to_string());
                                                sr.restart();
                                                er.restart();
                                            }
                                            Err(e) => {
                                                action_err
                                                    .set(format!("Could not withdraw timesheet: {e}"));
                                            }
                                        }
                                    }
                                    is_withdrawing.set(false);
                                });
                            },
                            "Withdraw"
                        }
                    } else {
                        // Draft / rejected: open the submit confirmation modal.
                        // Column so the disabled reason can sit
                        // directly under the button, right-aligned with it.
                        div { class: "flex flex-col items-end gap-1",
                            Button {
                                variant: ButtonVariant::Primary,
                                // Also block while the server is down or the caller is ReadOnly.
                                disabled: already_approved || !has_entries || !can_mutate || !can_write,
                                title: if already_approved {
                                    Some("This timesheet has already been approved.".to_string())
                                } else if !has_entries {
                                    Some("No time logged this week yet.".to_string())
                                } else if !can_mutate {
                                    Some("Can't submit while the server is unreachable".to_string())
                                } else {
                                    None
                                },
                                onclick: move |_| {
                                    action_msg.set(String::new());
                                    action_err.set(String::new());
                                    certified.set(false);
                                    show_submit_modal.set(true);
                                },
                                "Submit Timesheet"
                            }
                            if show_no_entries_hint {
                                span { class: "text-xs text-muted",
                                    "No time logged this week yet."
                                }
                            }
                        }
                    }
                }
            },
        }

        if !msg.is_empty() {
            StatusBanner { tone: BannerTone::Success, class: "mb-4", "{msg}" }
        }
        if !err.is_empty() {
            ErrorBanner { class: "mb-4", "{err}" }
        }

        // Week selector
        Card { class: "mb-6",
            div { class: "flex items-center justify-between",
                IconButton {
                    label: "Previous week",
                    class: "p-2 text-subtle hover:text-content",
                    onclick: move |_| {
                        action_msg.set(String::new());
                        action_err.set(String::new());
                        week_start.set(week_start() - Duration::days(7));
                    },
                    ChevronLeftIcon { class: "h-5 w-5".to_string() }
                }
                div { class: "flex flex-col items-center gap-1",
                    span { class: "text-lg font-medium text-content",
                        "{week_label}"
                    }
                    // One-click return to the current week (only
                    // shown when paged away from it), so a future/empty
                    // week is not a dead end.
                    if !is_current_week {
                        Button {
                            variant: ButtonVariant::Link,
                            size: ButtonSize::Small,
                            onclick: move |_| {
                                action_msg.set(String::new());
                                action_err.set(String::new());
                                week_start.set(current_week);
                            },
                            "Jump to current week"
                        }
                    }
                }
                IconButton {
                    label: "Next week",
                    class: "p-2 text-subtle hover:text-content",
                    onclick: move |_| {
                        action_msg.set(String::new());
                        action_err.set(String::new());
                        week_start.set(week_start() + Duration::days(7));
                    },
                    ChevronRightIcon { class: "h-5 w-5".to_string() }
                }
            }
        }

        // Weekly grid
        Card { padding: false,
            Table {
                TableHead {
                    TableRow {
                        TableHeader { "Work Item" }
                        TableHeader { align: TableAlign::Center, compact: true, class: "w-20", "Mon" }
                        TableHeader { align: TableAlign::Center, compact: true, class: "w-20", "Tue" }
                        TableHeader { align: TableAlign::Center, compact: true, class: "w-20", "Wed" }
                        TableHeader { align: TableAlign::Center, compact: true, class: "w-20", "Thu" }
                        TableHeader { align: TableAlign::Center, compact: true, class: "w-20", "Fri" }
                        TableHeader { align: TableAlign::Center, compact: true, class: "w-20", "Sat" }
                        TableHeader { align: TableAlign::Center, compact: true, class: "w-20", "Sun" }
                        TableHeader { align: TableAlign::Center, compact: true, class: "w-20", "Total" }
                    }
                }
                TableBody {
                    if is_loading {
                        // Shimmer rows in the shared grid's empty body.
                        for _ in 0..4 {
                            TableRow {
                                TableCell { colspan: Some(9),
                                    div { class: "h-4 bg-surface-2 rounded animate-pulse" }
                                }
                            }
                        }
                    } else if load_failed {
                        TableEmptyRow { columns: 9, class: "text-red-600 dark:text-red-400",
                            "Could not load timesheet. The time-tracking service may be unavailable."
                        }
                    } else if !has_entries {
                        // Empty-week prompt + one-click path to a new
                        // entry for the week. Submit stays disabled until one exists.
                        TableRow {
                            TableCell { colspan: Some(9), class: "text-center",
                                p { class: "text-sm text-muted",
                                    "No time logged this week yet. Select a time to log for this week."
                                }
                                div { class: "mt-3",
                                    LinkButton {
                                        to: Route::TimeEntryNew {},
                                            variant: ButtonVariant::Primary,
                                            PlusIcon { size: IconSize::Small, class: "mr-2".to_string() }
                                            "Log Time"
                                        }
                                }
                            }
                        }
                    } else {
                        for row in rows.iter() {
                            {
                                let TimesheetRow { key: _, label, tooltip, route, buckets } = row;
                                let row_total = buckets.iter().sum::<i64>();
                                rsx! {
                                    TableRow {
                                        TableCell {
                                            // Link the work item to its detail.
                                            // `title` carries the
                                            // unresolved id when the response
                                            // named no work item.
                                            if let Some(r) = route {
                                                Link {
                                                    to: r.clone(),
                                                    class: "font-medium text-accent hover:opacity-90",
                                                    title: tooltip.clone(),
                                                    "{label}"
                                                }
                                            } else {
                                                span { class: "text-content", title: tooltip.clone(), "{label}" }
                                            }
                                        }
                                        for m in buckets.iter() {
                                            TableCell { compact: true, class: "text-center",
                                                if *m == 0 {
                                                    span { class: "text-subtle", "-" }
                                                } else {
                                                    span { class: "text-content", "{fmt_hours(*m)}" }
                                                }
                                            }
                                        }
                                        TableCell { compact: true, class: "text-center font-medium",
                                            "{fmt_hours(row_total)}"
                                        }
                                    }
                                }
                            }
                        }
                        TableRow { class: "bg-surface-2 font-medium",
                            TableCell { "Daily Total" }
                            for m in daily_totals.iter() {
                                TableCell { compact: true, class: "text-center",
                                    if *m == 0 {
                                        span { class: "text-muted", "0" }
                                    } else {
                                        "{fmt_hours(*m)}"
                                    }
                                }
                            }
                            TableCell { compact: true, class: "text-center font-bold text-accent",
                                "{fmt_hours(grand_total)}"
                            }
                        }
                    }
                }
            }
        }

        // Submit confirmation with required certification.
        {
            // SPEC-14.1.21: submit requires the certification checkbox to be
            // checked; an unsubmitted/unchecked submit is a no-op.
            let do_submit = move |_| {
                if !certified() || submitting {
                    return;
                }
                let start = week_start();
                let user_id = match auth.read().user.as_ref().map(|u| u.id) {
                    Some(id) => id,
                    None => {
                        action_err.set("Not signed in.".to_string());
                        return;
                    }
                };
                is_submitting.set(true);
                let mut sr = summary_resource;
                let mut er = entries_resource;
                spawn(async move {
                    #[cfg(feature = "app")]
                    {
                        let path = format!("/timesheets/{user_id}/{start}/submit");
                        match crate::hooks::fetch::api::post_authed::<serde_json::Value, _>(
                            &path,
                            &serde_json::json!({}),
                        )
                        .await
                        {
                            Ok(_) => {
                                action_msg
                                    .set("Timesheet submitted for approval.".to_string());
                                show_submit_modal.set(false);
                                sr.restart();
                                er.restart();
                            }
                            Err(e) => {
                                action_err.set(format!("Could not submit timesheet: {e}"));
                            }
                        }
                    }
                    is_submitting.set(false);
                });
            };
            rsx! {
                Modal {
                    open: show_submit_modal(),
                    title: "Submit Timesheet",
                    size: crate::components::ModalSize::Medium,
                    onclose: move |_| show_submit_modal.set(false),
                    footer: rsx! {
                        Button {
                            variant: ButtonVariant::Secondary,
                            onclick: move |_| show_submit_modal.set(false),
                            "Cancel"
                        }
                        Button {
                            variant: ButtonVariant::Primary,
                            loading: submitting,
                            // Also block while the server is down or the caller is ReadOnly.
                            disabled: !certified() || !can_mutate || !can_write,
                            title: if !can_mutate {
                                Some("Can't submit while the server is unreachable".to_string())
                            } else {
                                (!certified())
                                    .then(|| "Check the certification box to submit.".to_string())
                            },
                            onclick: do_submit,
                            "Submit for Approval"
                        }
                    },
                    div { class: "space-y-4",
                        p { class: "text-sm text-content",
                            "Once submitted, this timesheet goes to your manager for approval. You can withdraw it back to draft until it is approved."
                        }
                        Checkbox {
                            name: "certify",
                            label: "I certify that the timesheet I am submitting is correct.",
                            checked: certified(),
                            onchange: move |e: FormEvent| certified.set(e.checked()),
                        }
                    }
                }
            }
        }
    }
}

// ============================================================================
// Timesheet approvals
//
// Manager/admin surface for the approval half of the timesheet workflow.
// The employee side (submit/withdraw + status badge) lives in
// `TimesheetsPage` above; submitted weeks had no reachable approve/reject
// control, so they sat in "pending" forever. This page lists every user's
// week summary (`GET /timesheets?week=` with no `user_id` -> tenant-wide),
// keeps the ones still awaiting approval, and wires Approve / Reject per row.
// ============================================================================

/// A week summary row from `GET /timesheets` (no `user_id` filter aggregates
/// every user). The badge-only `RemoteTimesheet` above drops everything but
/// the status; the approvals queue needs the user, totals and entry count to
/// render and act on a row. It also carries `week_start` (the page
/// can span a multi-week range) and the rolled decision audit (so a
/// history row labels who approved/rejected and when, plus the rejection
/// reason).
#[derive(Clone, Debug, PartialEq, Deserialize)]
struct ApprovalSummary {
    user_id: uuid::Uuid,
    #[serde(default)]
    week_start: Option<NaiveDate>,
    #[serde(default)]
    total_minutes: i64,
    #[serde(default)]
    billable_minutes: i64,
    #[serde(default)]
    entry_count: i64,
    #[serde(default)]
    approval_status: String,
    #[serde(default)]
    decided_by_id: Option<uuid::Uuid>,
    #[serde(default)]
    decided_at: Option<DateTime<Utc>>,
    #[serde(default)]
    rejection_reason: Option<String>,
}

// ============================================================================
// Reviewable submit / change / approve / reject history.
//
// A timesheet is a week aggregation over `time_entries`, so its history is
// composed client-side from data the server already exposes: each entry's
// `created_at` (a "Logged" event) and `updated_at` (an "Edited" event when it
// is strictly later), plus the week's rolled-up approve/reject decision. No new
// endpoint is needed - the reviewable sequence falls out of the existing
// `/time-entries` and `/timesheets` responses.
// ============================================================================

/// One event in a timesheet's reviewable history.
#[derive(Clone, Debug, PartialEq)]
struct HistoryEvent {
    at: DateTime<Utc>,
    kind: HistoryKind,
    /// Who performed the action (the employee for log/edit events, the
    /// approver for the decision event).
    actor: String,
    /// Short human description: the work item for a log/edit event, the
    /// rejection reason (if any) for a decision event.
    detail: String,
    /// Duration in minutes for a `Logged` event, so the view can render the
    /// hours in the user's format. `None` for edit/decision events. Kept as
    /// raw minutes (not a formatted string) so this builder stays free of the
    /// localStorage-backed duration-format pref and is unit-testable natively.
    minutes: Option<i64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HistoryKind {
    Logged,
    Edited,
    Approved,
    Rejected,
}

impl HistoryKind {
    fn label(self) -> &'static str {
        match self {
            HistoryKind::Logged => "Logged",
            HistoryKind::Edited => "Edited",
            HistoryKind::Approved => "Approved",
            HistoryKind::Rejected => "Rejected",
        }
    }

    fn variant(self) -> BadgeVariant {
        match self {
            HistoryKind::Logged => BadgeVariant::Gray,
            HistoryKind::Edited => BadgeVariant::Yellow,
            HistoryKind::Approved => BadgeVariant::Green,
            HistoryKind::Rejected => BadgeVariant::Red,
        }
    }
}

/// The week's rolled-up approve/reject decision, as the approvals summary
/// already carries it. Fed into `build_timesheet_history` only when the week
/// is actually decided.
#[derive(Clone, Debug, PartialEq)]
struct DecisionEvent {
    /// "approved" | "rejected".
    status: String,
    at: DateTime<Utc>,
    actor: String,
    reason: Option<String>,
}

/// Build the chronological submit / change / approve / reject history for one
/// timesheet week. Each entry contributes a `Logged` event at its
/// `created_at` and, when `updated_at` is strictly later, an `Edited` event;
/// the decision (if any) contributes the terminal `Approved`/`Rejected` event.
/// Events are returned oldest-first so the reader follows the progression.
// SPEC-14.1.22: history is derived, never fetched directly: a "Logged" event
// per entry's created_at, an "Edited" event only when updated_at is strictly
// later, plus the week's decision event when decided; sorted oldest-first.
fn build_timesheet_history(
    entries: &[RemoteTimeEntry],
    employee: &str,
    decision: Option<DecisionEvent>,
) -> Vec<HistoryEvent> {
    let mut events: Vec<HistoryEvent> = Vec::new();
    for e in entries {
        let label = work_item_label(e);
        if let Some(created) = e.created_at {
            events.push(HistoryEvent {
                at: created,
                kind: HistoryKind::Logged,
                actor: employee.to_string(),
                detail: label.clone(),
                minutes: Some(e.duration_minutes),
            });
        }
        // An `updated_at` strictly after `created_at` means the entry was
        // changed after it was first logged: surface that as a change event.
        if let (Some(created), Some(updated)) = (e.created_at, e.updated_at) {
            if updated > created {
                events.push(HistoryEvent {
                    at: updated,
                    kind: HistoryKind::Edited,
                    actor: employee.to_string(),
                    detail: label,
                    minutes: None,
                });
            }
        }
    }
    if let Some(d) = decision {
        let kind = if d.status == "rejected" {
            HistoryKind::Rejected
        } else {
            HistoryKind::Approved
        };
        let detail = d
            .reason
            .map(|r| r.trim().to_string())
            .filter(|r| !r.is_empty())
            .unwrap_or_default();
        events.push(HistoryEvent {
            at: d.at,
            kind,
            // SPEC-14.1.23: a blank reviewer name is reported as an
            // unresolved reference and shown as "Unknown reviewer".
            actor: if d.actor.trim().is_empty() {
                // No reviewer name on the wire and no id to key
                // on either (the server sends neither); log the substitution
                // through the shared helper so it is findable even without
                // an id to pin to.
                let shown = "Unknown reviewer".to_string();
                let _ = crate::utils::unresolved("time.decision_reviewer", "user", None, &shown);
                shown
            } else {
                d.actor
            },
            detail,
            minutes: None,
        });
    }
    // Stable oldest-first sort; equal timestamps keep insertion order (a
    // entry's Logged before its Edited).
    events.sort_by_key(|e| e.at);
    events
}

/// A tenant rounding rule (`GET /time-rounding-rules`), one of the applicable
/// "timesheet rules" surfaced alongside the approvals history.
#[derive(Clone, Debug, PartialEq, Deserialize)]
struct RoundingRuleRow {
    #[serde(default)]
    name: String,
    #[serde(default)]
    increment_minutes: i32,
    #[serde(default)]
    rounding_method: String,
    #[serde(default)]
    minimum_minutes: i32,
    #[serde(default)]
    is_default: bool,
}

/// The row a manager clicked "History" on: the natural (user, week) key plus
/// the decision fields already resolved for display.
#[derive(Clone, Debug, PartialEq)]
struct HistoryTarget {
    uid: uuid::Uuid,
    week: NaiveDate,
    employee: String,
    /// "pending" | "approved" | "rejected".
    status: String,
    decided_at: Option<DateTime<Utc>>,
    decided_by: String,
    rejection_reason: Option<String>,
}

/// Manager/admin timesheet approvals queue.
// SPEC-14.1.24: the approvals queue and its approve/reject/history actions
// require the manage-users role; the page re-checks client-side as a UX
// affordance only, the server is the real authorization boundary.
#[component]
pub fn TimesheetApprovalsPage() -> Element {
    use_page_title("Timesheet Approvals & History");
    // Resolve once for the whole row list, not once per row's
    // "decided at" cell.
    let tz = crate::utils::datetime::user_timezone();
    let pref = crate::utils::datetime::user_format_pref();
    let auth = crate::hooks::auth::use_auth();
    // Match the server's `RequireManager` gate on approve/reject (manager,
    // admin, super_admin). The page re-checks server-side, so this is a UX
    // affordance, not a security boundary.
    let can_manage = auth
        .read()
        .user
        .as_ref()
        .is_some_and(|u| u.role.can_manage_users());

    // As on the timesheet above.
    let today = crate::utils::datetime::user_today();
    let mut week_start = use_signal(|| monday_of_week(today));
    let mut action_msg = use_signal(String::new);
    let mut action_err = use_signal(String::new);
    // Per-row approve in flight (so only the pressed row shows a spinner).
    let mut approving = use_signal::<Option<uuid::Uuid>>(|| None);
    // Reject modal: the (user_id, week_start, display name) of the row being
    // rejected, plus the required reason and an in-flight flag.
    // the (uid, week) pair is the natural key now that the queue can span
    // multiple weeks in range mode.
    let mut reject_target = use_signal::<Option<(uuid::Uuid, NaiveDate, String)>>(|| None);
    let mut reject_reason = use_signal(String::new);
    let mut is_rejecting = use_signal(|| false);
    // The row whose reviewable history modal is open (None = closed).
    let mut history_target = use_signal::<Option<HistoryTarget>>(|| None);

    // Status filter (default `pending` so the action queue stays
    // first-visit) + range mode toggle. `Range` mode swaps the single-week
    // selector for a from/to date pair (default = last 12 weeks).
    let mut status_filter = use_signal(|| "pending".to_string());
    let mut range_mode = use_signal(|| false);
    let mut range_from = use_signal(|| monday_of_week(today) - Duration::weeks(11));
    let mut range_to = use_signal(|| monday_of_week(today));

    // Every user's summary for the selected scope. No `user_id` filter, so the
    // server aggregates tenant-wide. Lower roles would get a 403, so skip the
    // fetch for them entirely (the gate below renders a notice instead).
    let summaries_resource = use_resource(move || async move {
        let _gen = crate::hooks::fetch::active_tenant_generation();
        // Subscribe to reachability so the queue auto-refetches when
        // the server returns (paired with the recovery poll).
        let _reachable = crate::hooks::use_server_reachable();
        let can = auth
            .read()
            .user
            .as_ref()
            .is_some_and(|u| u.role.can_manage_users());
        if !can {
            return None;
        }
        // Build the query off the active mode. Range mode sends
        // ?from=&to= so the server scans the full span in one call;
        // single-week stays on ?week=. Status is always sent (the server
        // treats `all` the same as missing, so the SPA may default to
        // `pending` without changing the legacy contract).
        let status = status_filter.read().clone();
        let path = if *range_mode.read() {
            let from = range_from();
            let to = range_to();
            format!("/timesheets?from={from}&to={to}&status={status}")
        } else {
            let start = week_start();
            format!("/timesheets?week={start}&status={status}")
        };
        // The approval queue is the page's whole point, so it pages
        // to the end. The old `per_page=200` was clamped to 100.
        crate::hooks::fetch::api::get_all_authed::<ApprovalSummary>(&path)
            .await
            .inspect_err(|e| tracing::error!("timesheet approval queue load failed: {e}"))
            .ok()
    });

    // Names for the user_ids in the summaries. Shared roster
    // cache, not a per-page fetch.
    let can_see_users = auth
        .read()
        .user
        .as_ref()
        .is_some_and(|u| u.role.can_manage_users());
    let users_resource = crate::hooks::use_user_roster(can_see_users);

    // Read reachability before the manager / outage early returns
    // below so the hook set stays stable across renders. Both only read global
    // signals and take no post-return state.
    let reachable = crate::hooks::use_server_reachable();
    let can_mutate = crate::hooks::use_can_mutate();
    let can_write = crate::hooks::use_auth().read().can_write();

    // SPEC-14.1.24: a non-manager sees a notice in place of the queue.
    if !can_manage {
        return rsx! {
            PageHeader {
                title: "Timesheet Approvals & History",
                subtitle: "Review submitted timesheets and audit past decisions",
            }
            Card {
                p { class: "text-sm text-muted",
                    "You need a manager or admin role to review timesheets."
                }
            }
        };
    }

    let start = week_start();
    let end = start + Duration::days(6);
    let current_week = monday_of_week(today);
    let is_current_week = start == current_week;
    let week_label = week_range_label(start, end);

    let snapshot = summaries_resource.read_unchecked().clone();
    // `None` while loading; `Some(None)` on fetch failure; `Some(Some(rows))`.
    let is_loading = snapshot.is_none();
    let load_failed = matches!(&snapshot, Some(None));
    let summaries: Vec<ApprovalSummary> = snapshot.flatten().unwrap_or_default();

    // A failed load while the server is flagged down is an outage,
    // not an empty queue - render the honest unavailable state (keeping the nav
    // + banner) instead of an empty approvals table. A fetch that fails while
    // still reachable keeps the inline "Could not load" row below. Writes are
    // blocked while down; `can_mutate` disables Approve / Reject.
    if load_failed && !reachable {
        return rsx! {
            crate::components::ContentUnavailable { title: "Timesheet Approvals & History".to_string() }
        };
    }

    let users = users_resource.read_unchecked().clone().unwrap_or_default();
    let name_of = |uid: uuid::Uuid| -> String {
        users
            .iter()
            .find(|u| u.id == uid)
            .and_then(|u| u.display_name())
            .unwrap_or_else(|| format!("User {}", short_id(uid)))
    };

    // Server already filters by `status`, so the SPA renders
    // whatever it received. The legacy `pending && entries > 0` guard
    // stays applied only when the status filter is `pending` so an empty
    // never-submitted week does not pollute the action queue.
    let active_status = status_filter.read().clone();
    // SPEC-14.1.25: when the status filter is "pending", a never-submitted
    // week (no entries) is excluded from the queue even if the server
    // returns it as pending.
    let rows: Vec<ApprovalSummary> = summaries
        .iter()
        .filter(|s| {
            if active_status == "pending" {
                s.approval_status == "pending" && s.entry_count > 0
            } else {
                true
            }
        })
        .cloned()
        .collect();
    let rows_count = rows.len();
    let in_range_mode = *range_mode.read();
    let header_badge_label = format!("{rows_count} matching");

    let approving_id = *approving.read();
    let msg = action_msg.read().clone();
    let err = action_err.read().clone();

    rsx! {
        PageHeader {
            title: "Timesheet Approvals & History",
            subtitle: "Review submitted timesheets and audit past decisions",
            actions: rsx! {
                Badge { variant: BadgeVariant::Gray, "{header_badge_label}" }
            },
        }

        if !msg.is_empty() {
            StatusBanner { tone: BannerTone::Success, class: "mb-4", "{msg}" }
        }
        if !err.is_empty() {
            ErrorBanner { class: "mb-4", "{err}" }
        }

        // Status filter + range-mode toggle. The status
        // Select defaults to `pending` so the action queue stays the
        // first-visit surface; admins flip to `approved` / `all` to
        // see history. The range checkbox swaps the single-week
        // selector for a from/to date pair pre-seeded to the last
        // 12 weeks.
        Card { class: "mb-6",
            div { class: "flex flex-wrap items-end gap-4",
                div { class: "min-w-[180px]",
                    Select {
                        name: "ts_status",
                        label: "Status",
                        options: vec![
                            SelectOption::new("pending", "Pending (action queue)"),
                            SelectOption::new("approved", "Approved"),
                            SelectOption::new("rejected", "Rejected"),
                            SelectOption::new("all", "All"),
                        ],
                        value: status_filter.read().clone(),
                        onchange: move |e: FormEvent| {
                            action_msg.set(String::new());
                            action_err.set(String::new());
                            status_filter.set(e.value());
                        },
                    }
                }
                div { class: "pt-6",
                    Checkbox {
                        name: "ts_range_mode",
                        label: "Range mode",
                        checked: in_range_mode,
                        // SPEC-14.1.27: range mode's from/to query is capped
                        // server-side at a 26-week scan.
                        help: "Span multiple weeks. Server caps the scan at 26 weeks.",
                        onchange: move |e: FormEvent| {
                            action_msg.set(String::new());
                            action_err.set(String::new());
                            range_mode.set(e.checked());
                        },
                    }
                }
                if in_range_mode {
                    div { class: "min-w-[160px]",
                        crate::components::Input {
                            name: "ts_from",
                            label: "From",
                            r#type: "date".to_string(),
                            value: range_from().format("%Y-%m-%d").to_string(),
                            oninput: move |e: FormEvent| {
                                if let Ok(d) = NaiveDate::parse_from_str(&e.value(), "%Y-%m-%d") {
                                    range_from.set(monday_of_week(d));
                                }
                            },
                        }
                    }
                    div { class: "min-w-[160px]",
                        crate::components::Input {
                            name: "ts_to",
                            label: "To",
                            r#type: "date".to_string(),
                            value: range_to().format("%Y-%m-%d").to_string(),
                            oninput: move |e: FormEvent| {
                                if let Ok(d) = NaiveDate::parse_from_str(&e.value(), "%Y-%m-%d") {
                                    range_to.set(monday_of_week(d));
                                }
                            },
                        }
                    }
                }
            }
        }

        // Single-week selector. Hidden in range mode (the from/to
        // date inputs above take its place).
        if !in_range_mode {
        Card { class: "mb-6",
            div { class: "flex items-center justify-between",
                IconButton {
                    label: "Previous week",
                    class: "p-2 text-subtle hover:text-content",
                    onclick: move |_| {
                        action_msg.set(String::new());
                        action_err.set(String::new());
                        week_start.set(week_start() - Duration::days(7));
                    },
                    ChevronLeftIcon { class: "h-5 w-5".to_string() }
                }
                div { class: "flex flex-col items-center gap-1",
                    span { class: "text-lg font-medium text-content",
                        "{week_label}"
                    }
                    if !is_current_week {
                        Button {
                            variant: ButtonVariant::Link,
                            size: ButtonSize::Small,
                            onclick: move |_| {
                                action_msg.set(String::new());
                                action_err.set(String::new());
                                week_start.set(current_week);
                            },
                            "Jump to current week"
                        }
                    }
                }
                IconButton {
                    label: "Next week",
                    class: "p-2 text-subtle hover:text-content",
                    onclick: move |_| {
                        action_msg.set(String::new());
                        action_err.set(String::new());
                        week_start.set(week_start() + Duration::days(7));
                    },
                    ChevronRightIcon { class: "h-5 w-5".to_string() }
                }
            }
        }
        } // end `if !in_range_mode` single-week selector.

        DataTable {
            total_items: rows_count,
            current_page: 1,
            per_page: if rows_count == 0 { 25 } else { rows_count },
            columns: 7,
            Table {
                TableHead {
                    TableRow {
                        TableHeader { "Employee" }
                        TableHeader { "Week" }
                        TableHeader { "Status" }
                        TableHeader { "Total" }
                        TableHeader { "Billable" }
                        TableHeader { "Decision" }
                        TableHeader { "" }
                    }
                }
                TableBody {
                    if is_loading {
                        TableRow {
                            TableCell { class: "text-subtle", "Loading…" }
                        }
                    } else if load_failed {
                        TableEmptyRow { columns: 7, class: "text-red-600 dark:text-red-400",
                            "Could not load timesheets. The time-tracking service may be unavailable."
                        }
                    } else if rows.is_empty() {
                        // Centered across the table, not left-aligned.
                        TableEmptyRow { columns: 7, class: "text-subtle italic",
                            if active_status == "pending" {
                                "No timesheets awaiting approval for this scope."
                            } else {
                                "No timesheets match the current filter."
                            }
                        }
                    } else {
                        for s in rows.iter() {
                            {
                                let uid = s.user_id;
                                let row_week = s.week_start.unwrap_or(start);
                                let name = name_of(uid);
                                let name_for_reject = name.clone();
                                let total = fmt_hours(s.total_minutes);
                                let billable = fmt_hours(s.billable_minutes);
                                let row_busy = approving_id == Some(uid) || is_rejecting();
                                let row_pending = s.approval_status == "pending";
                                let (status_variant, status_label) = match s.approval_status.as_str() {
                                    "approved" => (BadgeVariant::Green, "Approved"),
                                    "rejected" => (BadgeVariant::Red, "Rejected"),
                                    "pending" => (BadgeVariant::Yellow, "Pending"),
                                    _ => (BadgeVariant::Gray, "-"),
                                };
                                let week_label_row = row_week.format("%b %-d, %Y").to_string();
                                let week_label_row_iso = row_week.to_string();
                                let decided_at_label = s
                                    .decided_at
                                    .map(|d| {
                                        crate::utils::datetime::fmt_user_dt_in(
                                            d,
                                            pref.as_deref(),
                                            tz,
                                            Some("%b %-d, %Y %H:%M %Z"),
                                        )
                                    })
                                    .unwrap_or_default();
                                let decided_at_iso = s.decided_at.map(|d| d.to_rfc3339()).unwrap_or_default();
                                let decided_by_label = s
                                    .decided_by_id
                                    .map(name_of)
                                    .unwrap_or_default();
                                let rejection = s.rejection_reason.clone().unwrap_or_default();
                                // Everything the History modal needs, cloned out
                                // of the row before it is moved into the button handler.
                                let name_for_history = name.clone();
                                let history_status = s.approval_status.clone();
                                let history_decided_at = s.decided_at;
                                let history_decided_by = decided_by_label.clone();
                                let history_reason = s.rejection_reason.clone();
                                let row_key = format!("{uid}-{row_week}");
                                rsx! {
                                    TableRow { key: "{row_key}",
                                        TableCell { class: "font-medium text-content", "{name}" }
                                        TableCell { class: "text-muted", time { datetime: "{week_label_row_iso}", "{week_label_row}" } }
                                        TableCell { Badge { variant: status_variant, "{status_label}" } }
                                        TableCell { "{total}" }
                                        TableCell { class: "text-green-600 dark:text-green-400", "{billable}" }
                                        TableCell { class: "text-xs text-muted",
                                            if row_pending {
                                                "-"
                                            } else {
                                                if !decided_by_label.is_empty() {
                                                    div { "by {decided_by_label}" }
                                                }
                                                if !decided_at_label.is_empty() {
                                                    div { time { datetime: "{decided_at_iso}", "{decided_at_label}" } }
                                                }
                                                if !rejection.is_empty() {
                                                    div { class: "italic mt-1", "\"{rejection}\"" }
                                                }
                                            }
                                        }
                                        TableCell {
                                            div { class: "flex justify-end gap-2",
                                                // History opens the reviewable
                                                // submit/change/approve/reject timeline. It is a
                                                // read-only view, so it stays enabled while the
                                                // server is down (it fetches on open) and is
                                                // present on decided rows too, so an approved
                                                // timesheet's history stays reachable.
                                                Button {
                                                    variant: ButtonVariant::Secondary,
                                                    onclick: move |_| {
                                                        action_msg.set(String::new());
                                                        action_err.set(String::new());
                                                        history_target
                                                            .set(
                                                                Some(HistoryTarget {
                                                                    uid,
                                                                    week: row_week,
                                                                    employee: name_for_history.clone(),
                                                                    status: history_status.clone(),
                                                                    decided_at: history_decided_at,
                                                                    decided_by: history_decided_by.clone(),
                                                                    rejection_reason: history_reason.clone(),
                                                                }),
                                                            );
                                                    },
                                                    "History"
                                                }
                                                if row_pending {
                                                    Button {
                                                        variant: ButtonVariant::Secondary,
                                                        // Also block while the server is down.
                                                        disabled: row_busy || !can_mutate || !can_write,
                                                        title: (!can_mutate).then(|| "Can't reject while the server is unreachable".to_string()),
                                                        onclick: move |_| {
                                                            action_msg.set(String::new());
                                                            action_err.set(String::new());
                                                            reject_reason.set(String::new());
                                                            reject_target.set(Some((uid, row_week, name_for_reject.clone())));
                                                        },
                                                        "Reject"
                                                    }
                                                    Button {
                                                        variant: ButtonVariant::Primary,
                                                        loading: approving_id == Some(uid),
                                                        // Also block while the server is down.
                                                        disabled: row_busy || !can_mutate || !can_write,
                                                        title: (!can_mutate).then(|| "Can't approve while the server is unreachable".to_string()),
                                                        onclick: move |_| {
                                                            action_msg.set(String::new());
                                                            action_err.set(String::new());
                                                            approving.set(Some(uid));
                                                            let mut sr = summaries_resource;
                                                            spawn(async move {
                                                                #[cfg(feature = "app")]
                                                                {
                                                                    let path = format!("/timesheets/{uid}/{row_week}/approve");
                                                                    match crate::hooks::fetch::api::post_authed::<
                                                                        serde_json::Value,
                                                                        _,
                                                                    >(&path, &serde_json::json!({}))
                                                                        .await
                                                                    {
                                                                        Ok(_) => {
                                                                            action_msg.set("Timesheet approved.".to_string());
                                                                            sr.restart();
                                                                        }
                                                                    Err(e) => {
                                                                        action_err
                                                                            .set(format!("Could not approve timesheet: {e}"));
                                                                    }
                                                                }
                                                            }
                                                            approving.set(None);
                                                        });
                                                    },
                                                    "Approve"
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
        } // close DataTable

        // Reject reason modal (in-app modal, not window.prompt).
        {
            let target = reject_target.read().clone();
            let open = target.is_some();
            let reject_name = target
                .as_ref()
                .map(|(_, _, n)| n.clone())
                .unwrap_or_default();
            let rejecting = is_rejecting();
            let reason_empty = reject_reason.read().trim().is_empty();
            let do_reject = move |_| {
                let Some((uid, week, _)) = reject_target.read().clone() else {
                    return;
                };
                // SPEC-14.1.26: a reject requires a non-empty reason; it is
                // sent to the server and shown to the employee.
                let reason = reject_reason.read().trim().to_string();
                if reason.is_empty() || rejecting {
                    return;
                }
                is_rejecting.set(true);
                let mut sr = summaries_resource;
                spawn(async move {
                    #[cfg(feature = "app")]
                    {
                        let path = format!("/timesheets/{uid}/{week}/reject");
                        match crate::hooks::fetch::api::post_authed::<serde_json::Value, _>(
                            &path,
                            &RejectTimesheetBody { reason },
                        )
                        .await
                        {
                            Ok(_) => {
                                action_msg
                                    .set("Timesheet rejected; the employee will see the reason.".to_string());
                                reject_target.set(None);
                                reject_reason.set(String::new());
                                sr.restart();
                            }
                            Err(e) => {
                                action_err.set(format!("Could not reject timesheet: {e}"));
                            }
                        }
                    }
                    is_rejecting.set(false);
                });
            };
            rsx! {
                Modal {
                    open,
                    title: "Reject Timesheet",
                    size: crate::components::ModalSize::Medium,
                    onclose: move |_| {
                        if !is_rejecting() {
                            reject_target.set(None);
                        }
                    },
                    footer: rsx! {
                        Button {
                            variant: ButtonVariant::Secondary,
                            disabled: rejecting,
                            onclick: move |_| {
                                if !is_rejecting() {
                                    reject_target.set(None);
                                }
                            },
                            "Cancel"
                        }
                        Button {
                            variant: ButtonVariant::Danger,
                            loading: rejecting,
                            // Also block while the server is down.
                            disabled: reason_empty || !can_mutate || !can_write,
                            title: if !can_mutate {
                                Some("Can't reject while the server is unreachable".to_string())
                            } else {
                                reason_empty
                                    .then(|| "Enter a reason to reject this timesheet.".to_string())
                            },
                            onclick: do_reject,
                            "Reject Timesheet"
                        }
                    },
                    div { class: "space-y-4",
                        p { class: "text-sm text-content",
                            "Reject {reject_name}'s timesheet for this week. A reason is required and is shown to the employee so they can correct and resubmit."
                        }
                        crate::components::Textarea {
                            name: "reject_reason",
                            label: "Reason",
                            placeholder: "Explain what needs to change before resubmitting.",
                            rows: 3,
                            required: true,
                            value: reject_reason.read().clone(),
                            oninput: move |e: FormEvent| reject_reason.set(e.value()),
                        }
                    }
                }
            }
        }

        // Reviewable submit/change/approve/reject history for the
        // clicked row. Mounted on demand so the entry + rules fetches only
        // fire when a manager actually opens the timeline.
        if let Some(t) = history_target.read().clone() {
            TimesheetHistoryModal {
                uid: t.uid,
                week: t.week,
                employee: t.employee.clone(),
                status: t.status.clone(),
                decided_at: t.decided_at,
                decided_by: t.decided_by.clone(),
                rejection_reason: t.rejection_reason.clone(),
                onclose: move |_| history_target.set(None),
            }
        }
    }
}

/// The reviewable-history modal for one (user, week) timesheet.
/// Fetches the week's entries to derive the submit/change timeline, folds in
/// the rolled-up decision, and shows the applicable timesheet rules (per-day
/// hours cap + rounding rules) alongside it. Read-only: no writes here.
#[derive(Props, Clone, PartialEq)]
struct TimesheetHistoryModalProps {
    uid: uuid::Uuid,
    week: NaiveDate,
    employee: String,
    /// "pending" | "approved" | "rejected".
    status: String,
    decided_at: Option<DateTime<Utc>>,
    decided_by: String,
    rejection_reason: Option<String>,
    onclose: EventHandler<()>,
}

// SPEC-14.1.28: the history modal is read-only; it stays enabled while the
// server is unreachable and on an already-decided week.
#[component]
fn TimesheetHistoryModal(props: TimesheetHistoryModalProps) -> Element {
    // Resolve once for the whole event list, not once per event.
    let tz = crate::utils::datetime::user_timezone();
    let pref = crate::utils::datetime::user_format_pref();
    let uid = props.uid;
    let week = props.week;
    let employee = props.employee.clone();
    let onclose = props.onclose;

    // The week's entries drive the Logged/Edited events.
    let entries_resource = use_resource(move || async move {
        let _gen = crate::hooks::fetch::active_tenant_generation();
        let end = week + Duration::days(6);
        let path = format!("/time-entries?user_id={uid}&date_from={week}&date_to={end}");
        crate::hooks::fetch::api::get_all_authed::<RemoteTimeEntry>(&path)
            .await
            .inspect_err(|e| tracing::error!("timesheet history load failed for {uid}: {e}"))
            .ok()
    });

    // AC2: the applicable per-day max-hours cap (a JSON integer setting;
    // An unset cap simply omits the line.
    let cap_resource = use_resource(|| async {
        let _gen = crate::hooks::fetch::active_tenant_generation();
        crate::modules::tenant_settings::get("time_tracking", "max_hours_per_day")
            .await
            // An unset cap and a broken settings read both omit the line, so
            // the log is the only thing that tells them apart.
            // SPEC-14.1.29: the cap line is shown only for a setting that
            // holds an integer from 1 to 24; an unset cap or a read failure
            // both silently omit the line (the failure is still logged).
            .map_err(|e| tracing::warn!("history cap load failed, omitting the cap line: {e}"))
            .ok()
            .flatten()
            .and_then(|value| value.as_i64())
            .filter(|h| (1..=24).contains(h))
    });

    // AC2: the tenant rounding rules. Rows decode through `Value` so a field
    // the client does not model cannot fail the whole list. Any failure
    // yields an empty list (the panel omits it).
    let rules_resource = use_resource(|| async {
        let _gen = crate::hooks::fetch::active_tenant_generation();
        let rows =
            crate::hooks::fetch::api::get_all_authed::<serde_json::Value>("/time-rounding-rules")
                .await
                .map_err(|e| tracing::warn!("rounding-rule load failed, omitting the rules: {e}"))
                .ok()?;
        Some(
            rows.into_iter()
                .filter_map(
                    // SPEC-14.1.30: one undecodable rounding rule is skipped
                    // and logged; it does not fail the whole rules list.
                    |item| match serde_json::from_value::<RoundingRuleRow>(item) {
                        Ok(rule) => Some(rule),
                        Err(e) => {
                            tracing::warn!("skipping an undecodable rounding rule: {e}");
                            None
                        }
                    },
                )
                .collect::<Vec<_>>(),
        )
    });

    let entries_snap = entries_resource.read_unchecked();
    let entries_loading = entries_snap.is_none();
    let entries_failed = matches!(&*entries_snap, Some(None));
    let entries: Vec<RemoteTimeEntry> = match &*entries_snap {
        Some(Some(v)) => v.clone(),
        _ => Vec::new(),
    };

    // A decided week folds its approve/reject into the timeline; a pending
    // week has no terminal event yet.
    let decision = match props.status.as_str() {
        "approved" | "rejected" => props.decided_at.map(|at| DecisionEvent {
            status: props.status.clone(),
            at,
            actor: props.decided_by.clone(),
            reason: props.rejection_reason.clone(),
        }),
        _ => None,
    };
    let events = build_timesheet_history(&entries, &employee, decision);

    let cap = (*cap_resource.read_unchecked()).flatten();
    let rules = rules_resource
        .read_unchecked()
        .clone()
        .flatten()
        .unwrap_or_default();
    let week_label = week.format("%b %-d, %Y").to_string();
    let week_label_iso = week.to_string();

    rsx! {
        Modal {
            open: true,
            title: "Timesheet History",
            size: crate::components::ModalSize::Large,
            onclose: move |_| onclose.call(()),
            footer: rsx! {
                Button {
                    variant: ButtonVariant::Secondary,
                    onclick: move |_| onclose.call(()),
                    "Close"
                }
            },
            div { class: "space-y-5",
                p { class: "text-sm text-content",
                    strong { "{employee}" }
                    " - week of "
                    time { datetime: "{week_label_iso}", "{week_label}" }
                }

                // AC1: chronological submit/change/approve/reject timeline.
                div {
                    h3 { class: "text-sm font-semibold text-content mb-2", "History" }
                    if entries_loading {
                        p { class: "text-sm text-muted", "Loading history…" }
                    } else {
                        if entries_failed {
                            ErrorBanner { "Could not load the week's entries; showing the decision only." }
                        }
                        if events.is_empty() {
                            p { class: "text-sm text-muted italic",
                                "No history recorded for this timesheet yet."
                            }
                        } else {
                            ol { class: "space-y-3",
                                for (i , ev) in events.iter().enumerate() {
                                    {
                                        let when = crate::utils::datetime::fmt_user_dt_in(
                                            ev.at,
                                            pref.as_deref(),
                                            tz,
                                            Some("%b %-d, %Y %H:%M %Z"),
                                        );
                                        let when_iso = ev.at.to_rfc3339();
                                        let kind = ev.kind;
                                        let actor = ev.actor.clone();
                                        // Fold the work item + (for a log event) the hours in
                                        // the user's duration format into one detail string.
                                        let detail = match ev.minutes {
                                            Some(m) if !ev.detail.is_empty() => {
                                                format!("{} ({})", ev.detail, fmt_hours(m))
                                            }
                                            Some(m) => fmt_hours(m),
                                            None => ev.detail.clone(),
                                        };
                                        rsx! {
                                            li { key: "{i}", class: "flex items-start gap-3",
                                                Badge { variant: kind.variant(), "{kind.label()}" }
                                                div { class: "min-w-0",
                                                    p { class: "text-sm text-content",
                                                        span { class: "font-medium", "{actor}" }
                                                        if !detail.is_empty() {
                                                            " - {detail}"
                                                        }
                                                    }
                                                    p { class: "text-xs text-subtle", time { datetime: "{when_iso}", "{when}" } }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }

                // AC2: applicable timesheet rules alongside the history.
                div { class: "border-t border-line pt-4",
                    h3 { class: "text-sm font-semibold text-content mb-2", "Timesheet rules" }
                    if cap.is_none() && rules.is_empty() {
                        p { class: "text-sm text-muted italic",
                            "No timesheet rules configured for this tenant."
                        }
                    } else {
                        ul { class: "space-y-1 text-sm text-muted",
                            if let Some(h) = cap {
                                li { "Maximum {h}h logged per day." }
                            }
                            for (i , r) in rules.iter().enumerate() {
                                {
                                    let default_marker = if r.is_default { " (default)" } else { "" };
                                    let name = if r.name.trim().is_empty() {
                                        "Rounding rule".to_string()
                                    } else {
                                        r.name.clone()
                                    };
                                    let method = if r.rounding_method.trim().is_empty() {
                                        "nearest".to_string()
                                    } else {
                                        r.rounding_method.clone()
                                    };
                                    let inc = r.increment_minutes;
                                    let min = r.minimum_minutes;
                                    rsx! {
                                        li { key: "rule-{i}",
                                            "{name}{default_marker}: round {method} to {inc} min"
                                            if min > 0 {
                                                ", minimum {min} min"
                                            }
                                            "."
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

// ============================================================================
// Time-entry edit modal
//
// Click-to-edit a logged time entry. Edits the common fields (work type,
// hours, date, description, billable) and supports delete. The work item
// (ticket/project) is intentionally NOT changeable here: the server's PUT
// direct-sets ticket_id/project_id (no COALESCE) and never recomputes
// company_id, so changing them would risk a stale company. Those ids are
// re-sent unchanged so the partial-looking update does not null them. `task_id`
// is not in the time-entry response, so it cannot be echoed; the entry's task
// is preserved server-side (COALESCE on task_id when omitted). To
// move an entry to a different work item, delete it and re-log.
// ============================================================================

#[derive(Props, Clone, PartialEq)]
struct TimeEntryEditModalProps {
    entry: RemoteTimeEntry,
    onclose: EventHandler<()>,
    onsaved: EventHandler<()>,
}

// SPEC-14.1.31: the edit modal cannot change an entry's work item (ticket or
// project); moving an entry to a different work item requires delete and
// re-log.
#[component]
fn TimeEntryEditModal(props: TimeEntryEditModalProps) -> Element {
    let entry = props.entry.clone();
    let eid = entry.id;
    let ticket_id = entry.ticket_id;
    let project_id = entry.project_id;
    let onclose = props.onclose;
    let onsaved = props.onsaved;

    let work_types_resource = crate::hooks::use_work_types(true);
    let work_types = work_types_resource
        .read_unchecked()
        .clone()
        .unwrap_or_default();
    let mut work_type_options = vec![SelectOption::new("", "Select a work type")];
    work_type_options.extend(
        work_types
            .iter()
            .map(|w| SelectOption::new(w.id.to_string(), w.name.clone())),
    );

    let mut work_type = use_signal(|| {
        entry
            .work_type_id
            .map(|v| v.to_string())
            .unwrap_or_default()
    });
    // Pre-fill in a clean, parseable shape honoring the duration-format
    // pref; avoids raw decimals like "0.16666666666666666".
    let mut hours = use_signal(|| crate::utils::duration::fmt_input(entry.duration_minutes));
    let mut date = use_signal(|| entry.date.to_string());
    let mut description = use_signal(|| entry.notes.clone().unwrap_or_default());
    let mut is_billable = use_signal(|| entry.is_billable);
    let mut saving = use_signal(|| false);
    let mut deleting = use_signal(|| false);
    let mut error = use_signal(String::new);
    // Per-field inline error slots fed by the FormGuard in
    // handle_save. The form-level `error` banner is kept for the server
    // save/delete failures, which have no single field to attach to.
    let mut work_type_error = use_signal(String::new);
    let mut hours_error = use_signal(String::new);
    let mut date_error = use_signal(String::new);

    let wi_label = work_item_label(&entry);
    // An employee entry is the MSP's own time and the server keeps it
    // non-billable server-side, so offering the checkbox here would let an
    // edit look like it changed something it cannot.
    let own_time = is_employee_time(&entry);
    let billable_help = if own_time {
        "This is your own time, not a client's, so it is never billed."
    } else {
        "Mark this time entry as billable to the customer"
    };

    let handle_save = move |_| {
        if *saving.read() || *deleting.read() {
            return;
        }
        error.set(String::new());
        let wtid = work_type.read().trim().to_string();
        let d = date.read().trim().to_string();
        let hrs = hours.read().clone();

        // Validate every required field through the shared FormGuard
        // so all "you forgot to fill X" failures surface at once (each in its
        // own inline slot) and the first invalid field is focused.
        // SPEC-14.1.32: Work type and Date are required on the edit form;
        // every violation surfaces at once, each in its own field slot.
        let mut guard = FormGuard::new();
        work_type_error.set(guard.field("edit_work_type", &wtid, "Work type", &[Rule::Required]));
        date_error.set(guard.field("edit_date", &d, "Date", &[Rule::Required]));

        // Hours is free-text (it accepts H:MM as well as decimal), so it keeps
        // its custom parse: 0 < t <= 24h. It reports through the guard so it
        // joins the same up-front pass, surfaced inline via `hours_error`.
        // SPEC-14.1.33: the edit form's Hours parse has the same bound as
        // the create form: greater than 0, at most 24h.
        let duration_minutes = match crate::utils::duration::parse_input_to_minutes(&hrs) {
            Some(m) if m > 0 && m <= 24 * 60 => {
                hours_error.set(String::new());
                Some(m)
            }
            _ => {
                hours_error.set(
                    "Enter time as hours (2.5) or H:MM (1:30), greater than 0 and at most 24h."
                        .to_string(),
                );
                guard.note_invalid(Some("edit_hours"));
                None
            }
        };

        if guard.blocked() {
            return;
        }
        // Past the guard: Hours parsed to a valid duration.
        let Some(duration_minutes) = duration_minutes else {
            return;
        };
        // Parse both ids into the shapes the server's
        // `UpdateTimeEntryRequest` declares, so a bad value stops here with a
        // message on its own field instead of being posted as a raw string.
        let date_value = match NaiveDate::parse_from_str(&d, "%Y-%m-%d") {
            Ok(v) => v,
            Err(e) => {
                tracing::warn!("unparseable date {d:?}: {e}");
                date_error.set("Enter the date as YYYY-MM-DD.".to_string());
                return;
            }
        };
        let work_type_id = match uuid::Uuid::parse_str(&wtid) {
            Ok(id) => id,
            Err(e) => {
                tracing::error!("work-type option is not a uuid ({wtid:?}): {e}");
                work_type_error.set(
                    "Pick a work type from the list; refresh the page if it is empty.".to_string(),
                );
                return;
            }
        };
        // Bounded to 1..=1440 by the parse above, so the narrowing to the
        // server's `i32` cannot lose a digit.
        let duration_minutes = duration_minutes as i32;
        saving.set(true);
        let desc = description.read().clone();
        let billable = *is_billable.read();
        spawn(async move {
            #[cfg(feature = "app")]
            {
                // Re-send ticket/project so the direct-set update keeps them.
                // `task_id` is intentionally omitted: the response does not
                // carry it, so we cannot echo the current value; the
                // server preserves task_id when it is absent (COALESCE).
                // SPEC-14.1.34: ticket_id/project_id are re-sent unchanged on
                // every edit because the server direct-sets them with no
                // COALESCE; task_id is omitted because the response does not
                // carry it, and the server preserves it when absent.
                let body = UpdateTimeEntryBody {
                    date: Some(date_value),
                    duration_minutes: Some(duration_minutes),
                    work_type_id: Some(work_type_id),
                    notes: Some(desc),
                    is_billable: Some(billable && !own_time),
                    ticket_id,
                    project_id,
                };
                match crate::hooks::fetch::api::put_authed::<serde_json::Value, _>(
                    &format!("/time-entries/{eid}"),
                    &body,
                )
                .await
                {
                    Ok(_) => onsaved.call(()),
                    Err(e) => error.set(format!("Could not save time entry: {e}")),
                }
            }
            saving.set(false);
        });
    };

    // The Delete button opens the styled ConfirmDialog instead
    // of the native window.confirm(); the DELETE fires from
    // `on_confirm_delete` once the user confirms.
    let mut confirming_delete = use_signal(|| false);
    // SPEC-14.1.35: delete requires confirmation through the styled dialog,
    // never a native confirm; the DELETE fires only on confirm.
    let handle_delete = move |_| {
        if *saving.read() || *deleting.read() {
            return;
        }
        confirming_delete.set(true);
    };
    let on_confirm_delete = move |_: ()| {
        if *deleting.read() {
            return;
        }
        deleting.set(true);
        error.set(String::new());
        spawn(async move {
            #[cfg(feature = "app")]
            {
                match crate::hooks::fetch::api::delete_authed(&format!("/time-entries/{eid}")).await
                {
                    Ok(()) => onsaved.call(()),
                    Err(e) => error.set(format!("Could not delete time entry: {e}")),
                }
            }
            deleting.set(false);
            confirming_delete.set(false);
        });
    };

    // Block save / delete while the server is unreachable so a click
    // can't silently fail. This modal is opened from TimeEntryListPage, whose
    // primary-resource outage state renders ContentUnavailable; this component
    // is a write surface with no primary resource of its own, so it only gates
    // the writes (`can_mutate` re-enables itself on reconnect).
    let can_mutate = crate::hooks::use_can_mutate();
    let can_write = crate::hooks::use_auth().read().can_write();

    rsx! {
        Modal {
            open: true,
            title: "Edit Time Entry",
            size: crate::components::ModalSize::Medium,
            onclose: move |_| onclose.call(()),
            footer: rsx! {
                Button {
                    variant: ButtonVariant::Danger,
                    loading: *deleting.read(),
                    // Block delete while the server is down or the caller lacks write access.
                    disabled: !can_mutate || !can_write,
                    title: (!can_mutate).then(|| "Can't delete while the server is unreachable".to_string()),
                    onclick: handle_delete,
                    "Delete"
                }
                div { class: "flex-1" }
                Button {
                    variant: ButtonVariant::Secondary,
                    onclick: move |_| onclose.call(()),
                    "Cancel"
                }
                Button {
                    variant: ButtonVariant::Primary,
                    loading: *saving.read(),
                    // Block save while the server is down or the caller lacks write access.
                    disabled: !can_mutate || !can_write,
                    title: (!can_mutate).then(|| "Can't save while the server is unreachable".to_string()),
                    onclick: handle_save,
                    "Save Changes"
                }
            },
            div { class: "space-y-4",
                if !error.read().is_empty() {
                    ErrorBanner { "{error.read()}" }
                }
                p { class: "text-xs text-muted",
                    "Work item: {wi_label}. To move this entry to a different work item, delete it and log again."
                }
                Select {
                    name: "edit_work_type",
                    label: "Work Type",
                    options: work_type_options,
                    value: work_type.read().clone(),
                    required: true,
                    rules: vec![Rule::Required],
                    error: work_type_error.read().clone(),
                    onchange: move |e: FormEvent| {
                        work_type_error.set(String::new());
                        work_type.set(e.value());
                    },
                }
                crate::components::Input {
                    name: "edit_hours",
                    label: "Hours",
                    // Free-text so H:MM (e.g. "0:30") can be typed; a
                    // type="number" input blocks the colon.
                    // Validation lives in the save handler (free-text parse,
                    // not a simple `rules` rule), surfaced inline via
                    // `hours_error`. Enforces 0 < t <= 24h.
                    r#type: "text",
                    placeholder: "2, 2.5, or 1:30",
                    help: "Decimal hours or H:MM.",
                    required: true,
                    error: hours_error.read().clone(),
                    value: hours.read().clone(),
                    oninput: move |e: FormEvent| {
                        hours_error.set(String::new());
                        hours.set(e.value());
                    },
                }
                crate::components::DateField {
                    name: "edit_date",
                    label: "Date",
                    required: true,
                    rules: vec![Rule::Required],
                    error: date_error.read().clone(),
                    value: date.read().clone(),
                    oninput: move |e: FormEvent| {
                        date_error.set(String::new());
                        date.set(e.value());
                    },
                }
                crate::components::Textarea {
                    name: "edit_description",
                    label: "Description",
                    rows: 3,
                    value: description.read().clone(),
                    oninput: move |e: FormEvent| description.set(e.value()),
                }
                Checkbox {
                    name: "edit_billable",
                    label: "Billable",
                    checked: *is_billable.read() && !own_time,
                    disabled: own_time,
                    help: billable_help.to_string(),
                    // Re-anchor to the event's checked value (see the
                    // create-form billable checkbox) so the toggle is reliable.
                    onchange: move |e: FormEvent| is_billable.set(e.checked()),
                }
            }
        }
        crate::components::ConfirmDialog {
            open: confirming_delete(),
            title: "Delete time entry".to_string(),
            message: "Delete this time entry? This cannot be undone.".to_string(),
            confirm_text: "Delete".to_string(),
            cancel_text: "Cancel".to_string(),
            destructive: true,
            loading: *deleting.read(),
            onconfirm: on_confirm_delete,
            oncancel: move |_| {
                if !*deleting.read() {
                    confirming_delete.set(false);
                }
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ticket_prefill_comes_off_the_query_the_link_carried() {
        // The string the router hands back on the desktop for
        // `Link { to: "/time/new?ticket_id=..." }`.
        assert_eq!(
            ticket_prefill_from("?ticket_id=11111111-1111-1111-1111-111111111111"),
            "ticket:11111111-1111-1111-1111-111111111111"
        );
        assert_eq!(
            ticket_prefill_from("?project_id=22222222-2222-2222-2222-222222222222"),
            "project:22222222-2222-2222-2222-222222222222"
        );
    }

    #[test]
    fn ticket_prefill_is_empty_without_a_usable_id() {
        assert_eq!(ticket_prefill_from(""), "");
        assert_eq!(ticket_prefill_from("?ticket_id=not-a-uuid"), "");
        assert_eq!(ticket_prefill_from("?other=1"), "");
    }

    /// A bare entry with everything unset; each test overrides only the
    /// fields it exercises so `work_item_label`'s branch under test is clear.
    fn entry() -> RemoteTimeEntry {
        RemoteTimeEntry {
            id: uuid::Uuid::nil(),
            date: NaiveDate::from_ymd_opt(2026, 6, 18).unwrap(),
            duration_minutes: 60,
            work_type_id: None,
            work_type_name: None,
            ticket_id: None,
            project_id: None,
            work_category: None,
            ticket_number: None,
            ticket_title: None,
            project_name: None,
            task_title: None,
            notes: None,
            is_billable: false,
            entry_kind: None,
            billing_status: BillingStatus::NotBilled,
            created_at: None,
            updated_at: None,
        }
    }

    // A ticketless entry the server classified as "general" reads
    // as "General", not the bare "-" used for a truly unlinked entry.
    #[test]
    fn work_item_label_general_entry_reads_general() {
        let e = RemoteTimeEntry {
            work_category: Some("general".to_string()),
            ..entry()
        };
        assert_eq!(work_item_label(&e), "General");
    }

    // An entry with no work item and no category stays "-" (no regression):
    // "General" is reserved for the explicit server classification.
    #[test]
    fn work_item_label_unlinked_entry_reads_dash() {
        assert_eq!(work_item_label(&entry()), "-");
    }

    // ---- Whose time is it --------------------------------------------------

    // The MSP's own time is the kind, never the category: `work_category` is
    // derived from the absence of a ticket and a project, so it says "general"
    // for the employee's overhead AND for a client's unticketed phone call.
    #[test]
    fn the_category_does_not_say_whose_time_it_is() {
        let own = RemoteTimeEntry {
            work_category: Some("general".to_string()),
            entry_kind: Some("employee".to_string()),
            ..entry()
        };
        let clients = RemoteTimeEntry {
            work_category: Some("general".to_string()),
            entry_kind: Some("client".to_string()),
            ..entry()
        };
        assert_eq!(work_item_label(&own), work_item_label(&clients));
        assert!(is_employee_time(&own));
        assert!(!is_employee_time(&clients));
    }

    // An older server sends no `entry_kind` at all. That must
    // read as client work, which is what every entry was before the split, and
    // not blank the row or reclassify it.
    #[test]
    fn a_server_that_sends_no_kind_reads_as_client_work() {
        assert!(!is_employee_time(&entry()));
        assert!(is_unbilled_client_work(&entry()));
    }

    // The "Non-Billable" total means client work nobody has billed. Employee
    // time is non-billable by construction, so leaving it in
    // would grow that figure by the whole of the tenant's own overhead while
    // still calling it client work.
    #[test]
    fn the_unbilled_client_total_leaves_out_the_msps_own_hours() {
        let billed = RemoteTimeEntry {
            duration_minutes: 60,
            is_billable: true,
            entry_kind: Some("client".to_string()),
            ..entry()
        };
        let unbilled = RemoteTimeEntry {
            duration_minutes: 30,
            is_billable: false,
            entry_kind: Some("client".to_string()),
            ..entry()
        };
        let own = RemoteTimeEntry {
            duration_minutes: 90,
            is_billable: false,
            entry_kind: Some("employee".to_string()),
            ..entry()
        };
        let rows = vec![billed, unbilled, own];

        assert_eq!(sum_minutes(&rows, |e| e.is_billable), 60);
        assert_eq!(sum_minutes(&rows, is_unbilled_client_work), 30);
        assert_eq!(sum_minutes(&rows, is_employee_time), 90);
    }

    // General is the employee's own time on EVERY tenant, including one with
    // an internal company to attribute it to: the form sends that company and
    // the server derives `employee` from it just as it does from no company at
    // all. This is what locks the Billable checkbox and what strips the flag
    // out of the request body, so the two cannot drift apart.
    #[test]
    fn general_is_own_time_and_a_work_item_never_is() {
        assert!(work_item_is_own_time("general"));
        assert!(!work_item_is_own_time(
            "ticket:2a1c9d5e-0000-0000-0000-000000000000"
        ));
        assert!(!work_item_is_own_time(
            "project:2a1c9d5e-0000-0000-0000-000000000000"
        ));
        assert!(!work_item_is_own_time(""));
    }

    // Ticket and project labels are unchanged by the general branch.
    #[test]
    fn work_item_label_ticket_and_project_unchanged() {
        let ticketed = RemoteTimeEntry {
            ticket_id: Some(uuid::Uuid::nil()),
            ticket_number: Some("123".to_string()),
            ticket_title: Some("Fix login".to_string()),
            // A real ticketed entry also carries the category; the label must
            // still prefer the ticket, not fall through to "General".
            work_category: Some("ticketed".to_string()),
            ..entry()
        };
        assert_eq!(work_item_label(&ticketed), "Ticket 123: Fix login");

        let project = RemoteTimeEntry {
            project_id: Some(uuid::Uuid::nil()),
            project_name: Some("Migration".to_string()),
            task_title: Some("Cutover".to_string()),
            work_category: Some("project".to_string()),
            ..entry()
        };
        assert_eq!(work_item_label(&project), "Migration · Cutover");
    }

    // ---- Reviewable history assembly --------------------------------------

    fn ts(y: i32, mo: u32, d: u32, h: u32, mi: u32) -> DateTime<Utc> {
        NaiveDate::from_ymd_opt(y, mo, d)
            .unwrap()
            .and_hms_opt(h, mi, 0)
            .unwrap()
            .and_utc()
    }

    // A logged-then-approved timesheet yields two events, oldest-first, with
    // the employee as the log actor and the reviewer on the decision.
    #[test]
    fn history_logs_then_approves_in_order() {
        let e = RemoteTimeEntry {
            created_at: Some(ts(2026, 6, 15, 9, 0)),
            updated_at: Some(ts(2026, 6, 15, 9, 0)),
            ..entry()
        };
        let decision = Some(DecisionEvent {
            status: "approved".to_string(),
            at: ts(2026, 6, 18, 14, 30),
            actor: "Manager Meg".to_string(),
            reason: None,
        });
        let h = build_timesheet_history(&[e], "Employee Ed", decision);
        assert_eq!(h.len(), 2);
        assert_eq!(h[0].kind, HistoryKind::Logged);
        assert_eq!(h[0].actor, "Employee Ed");
        // The log event carries the raw minutes for the view to format.
        assert_eq!(h[0].minutes, Some(60));
        assert_eq!(h[1].kind, HistoryKind::Approved);
        assert_eq!(h[1].minutes, None);
        assert_eq!(h[1].actor, "Manager Meg");
        // Oldest-first.
        assert!(h[0].at < h[1].at);
    }

    // An entry whose `updated_at` is strictly later than `created_at` emits a
    // distinct "Edited" change event between the log and the decision.
    #[test]
    fn history_surfaces_an_edit_as_a_change_event() {
        let e = RemoteTimeEntry {
            created_at: Some(ts(2026, 6, 15, 9, 0)),
            updated_at: Some(ts(2026, 6, 16, 11, 0)),
            ..entry()
        };
        let decision = Some(DecisionEvent {
            status: "rejected".to_string(),
            at: ts(2026, 6, 17, 8, 0),
            actor: "Manager Meg".to_string(),
            reason: Some("Fix Tuesday".to_string()),
        });
        let h = build_timesheet_history(&[e], "Employee Ed", decision);
        let kinds: Vec<HistoryKind> = h.iter().map(|ev| ev.kind).collect();
        assert_eq!(
            kinds,
            vec![
                HistoryKind::Logged,
                HistoryKind::Edited,
                HistoryKind::Rejected
            ]
        );
        // The rejection reason rides along on the decision event's detail.
        assert_eq!(h[2].detail, "Fix Tuesday");
    }

    // No edit event when the entry was never changed after logging.
    #[test]
    fn history_omits_edit_when_unchanged() {
        let e = RemoteTimeEntry {
            created_at: Some(ts(2026, 6, 15, 9, 0)),
            updated_at: Some(ts(2026, 6, 15, 9, 0)),
            ..entry()
        };
        let h = build_timesheet_history(&[e], "Ed", None);
        assert_eq!(h.len(), 1);
        assert_eq!(h[0].kind, HistoryKind::Logged);
    }

    // AC3: an approved timesheet's history still assembles (the decision
    // event persists) even when the week's entries could not be loaded.
    #[test]
    fn history_survives_after_approval_with_no_entries() {
        let decision = Some(DecisionEvent {
            status: "approved".to_string(),
            at: ts(2026, 6, 18, 14, 30),
            actor: "Manager Meg".to_string(),
            reason: None,
        });
        let h = build_timesheet_history(&[], "Ed", decision);
        assert_eq!(h.len(), 1);
        assert_eq!(h[0].kind, HistoryKind::Approved);
    }

    // A blank reviewer name degrades to a readable placeholder, never empty.
    #[test]
    fn history_decision_actor_falls_back_when_blank() {
        let decision = Some(DecisionEvent {
            status: "approved".to_string(),
            at: ts(2026, 6, 18, 14, 30),
            actor: "   ".to_string(),
            reason: None,
        });
        let h = build_timesheet_history(&[], "Ed", decision);
        assert_eq!(h[0].actor, "Unknown reviewer");
    }

    // Multiple entries sort into one interleaved oldest-first timeline.
    #[test]
    fn history_interleaves_multiple_entries_by_time() {
        let a = RemoteTimeEntry {
            created_at: Some(ts(2026, 6, 15, 9, 0)),
            updated_at: Some(ts(2026, 6, 17, 9, 0)),
            ..entry()
        };
        let b = RemoteTimeEntry {
            created_at: Some(ts(2026, 6, 16, 9, 0)),
            updated_at: Some(ts(2026, 6, 16, 9, 0)),
            ..entry()
        };
        let h = build_timesheet_history(&[a, b], "Ed", None);
        // a.created (15) < b.created (16) < a.updated (17)
        let times: Vec<DateTime<Utc>> = h.iter().map(|ev| ev.at).collect();
        assert_eq!(
            times,
            vec![
                ts(2026, 6, 15, 9, 0),
                ts(2026, 6, 16, 9, 0),
                ts(2026, 6, 17, 9, 0)
            ]
        );
        assert_eq!(h[0].kind, HistoryKind::Logged);
        assert_eq!(h[1].kind, HistoryKind::Logged);
        assert_eq!(h[2].kind, HistoryKind::Edited);
    }

    /// The entry row printed the raw wire tag while
    /// `billing_status` was a `String`. The match is exhaustive over the
    /// shared enum, so a new variant fails to compile rather than leaking.
    #[test]
    fn billing_status_labels_every_shared_variant() {
        assert_eq!(billing_status_label(BillingStatus::NotBilled), "Not Billed");
        assert_eq!(
            billing_status_label(BillingStatus::ReadyToBill),
            "Ready to Bill"
        );
        assert_eq!(billing_status_label(BillingStatus::Billed), "Billed");
        assert_eq!(billing_status_label(BillingStatus::Prepaid), "Prepaid");
    }

    /// The wire tags the server sends must decode into the shared enum; an
    /// unknown tag is a decode failure, not a silently rendered string.
    #[test]
    fn billing_status_decodes_from_the_wire_tags() {
        let decoded: RemoteTimeEntry = serde_json::from_value(serde_json::json!({
            "id": uuid::Uuid::nil(),
            "date": "2026-06-18",
            "billing_status": "ready_to_bill",
        }))
        .expect("wire tag decodes");
        assert_eq!(decoded.billing_status, BillingStatus::ReadyToBill);
        // The prepaid value decodes, so a prepaid entry renders.
        let prepaid: RemoteTimeEntry = serde_json::from_value(serde_json::json!({
            "id": uuid::Uuid::nil(),
            "date": "2026-06-18",
            "billing_status": "prepaid",
        }))
        .expect("prepaid decodes");
        assert_eq!(prepaid.billing_status, BillingStatus::Prepaid);
        assert_eq!(billing_status_label(prepaid.billing_status), "Prepaid");

        assert!(
            serde_json::from_value::<RemoteTimeEntry>(serde_json::json!({
                "id": uuid::Uuid::nil(),
                "date": "2026-06-18",
                "billing_status": "invoiced",
            }))
            .is_err()
        );
    }

    // ---- The shared-DTO contract -----------------------------------------
    //
    // `mokosh_types::time_tracking` derives `Deserialize` on the request types
    // and `Serialize` on the response types, which is the server's half of the
    // wire and the opposite of what a client needs, so this page cannot use
    // them directly. These functions are the substitute: each destructures the
    // shared DTO exhaustively and feeds the bindings into the struct this page
    // actually sends or decodes, so a field added, removed, renamed or retyped
    // on mokosh-server fails this build instead of drifting silently. They are
    // never called; compiling them is the whole check. Same shape as the
    // gate in `src/pages/login.rs`.

    #[allow(dead_code)]
    fn create_request_fields_are_all_considered(
        req: mokosh_types::time_tracking::CreateTimeEntryRequest,
    ) {
        let mokosh_types::time_tracking::CreateTimeEntryRequest {
            user_id,
            date,
            start_time,
            end_time,
            duration_minutes,
            worked_minutes,
            billable_minutes,
            work_type_id,
            ticket_id,
            project_id,
            work_category,
            task_id,
            entry_kind,
            company_id,
            notes,
            is_billable,
            hourly_rate,
        } = req;
        let _ = CreateTimeEntryBody {
            user_id,
            date,
            duration_minutes,
            work_type_id,
            ticket_id,
            project_id,
            task_id,
            work_category,
            company_id,
            notes,
            is_billable,
        };
        // Deliberately not sent by the Log Time form: it posts a duration
        // rather than a (start, end) pair, leaves the worked / billed split
        // and the rate to the server's rounding rules, and lets the server derive
        // `entry_kind` from the company and the work item.
        let _ = (
            start_time,
            end_time,
            worked_minutes,
            billable_minutes,
            entry_kind,
            hourly_rate,
        );
    }

    #[allow(dead_code)]
    fn update_request_fields_are_all_considered(
        req: mokosh_types::time_tracking::UpdateTimeEntryRequest,
    ) {
        let mokosh_types::time_tracking::UpdateTimeEntryRequest {
            date,
            start_time,
            end_time,
            duration_minutes,
            worked_minutes,
            billable_minutes,
            work_type_id,
            ticket_id,
            project_id,
            work_category,
            task_id,
            notes,
            is_billable,
            hourly_rate,
        } = req;
        let _ = UpdateTimeEntryBody {
            date,
            duration_minutes,
            work_type_id,
            notes,
            is_billable,
            ticket_id,
            project_id,
        };
        // Deliberately not sent by the edit modal: the work item is not
        // changeable there, so `work_category` must not be re-derived; the
        // response carries no `task_id` to echo and the server preserves it when
        // absent; the rest is the server's rounding and rate work.
        let _ = (
            start_time,
            end_time,
            worked_minutes,
            billable_minutes,
            work_category,
            task_id,
            hourly_rate,
        );
    }

    #[allow(dead_code)]
    fn reject_request_fields_are_all_considered(
        req: mokosh_types::time_tracking::RejectTimesheetRequest,
    ) {
        let mokosh_types::time_tracking::RejectTimesheetRequest { reason } = req;
        let _ = RejectTimesheetBody { reason };
    }

    #[allow(dead_code)]
    fn time_entry_response_fields_this_page_reads(
        resp: mokosh_types::time_tracking::TimeEntryResponse,
    ) {
        let mokosh_types::time_tracking::TimeEntryResponse {
            id,
            user_id,
            date,
            start_time,
            end_time,
            duration_minutes,
            worked_minutes,
            billable_minutes,
            work_type_id,
            ticket_id,
            project_id,
            work_category,
            task_id,
            entry_kind,
            company_id,
            notes,
            is_billable,
            billing_status,
            hourly_rate,
            total_amount,
            approval_status,
            created_at,
            updated_at,
            ticket_number,
            ticket_title,
            project_name,
            task_title,
            user_name,
            work_type_name,
        } = resp;
        // The one widening: the server types minutes as `i32` and this page
        // sums a day's and a week's worth as `i64`. Annotated so the widening
        // is checked rather than assumed.
        let minutes: i32 = duration_minutes;
        // Every `Some(...)` below is a field the server always sends that this
        // page still decodes as optional. That is the stated read-path
        // tolerance: a server that predates the field degrades one column to
        // empty instead of failing the whole list to decode.
        let _ = RemoteTimeEntry {
            id,
            date,
            duration_minutes: i64::from(minutes),
            work_type_id: Some(work_type_id),
            work_type_name,
            ticket_id,
            project_id,
            work_category,
            ticket_number,
            ticket_title,
            project_name,
            task_title,
            notes,
            is_billable,
            entry_kind: Some(entry_kind),
            billing_status,
            created_at: Some(created_at),
            updated_at: Some(updated_at),
        };
        // Carried by the response but not rendered by this page: the row shows
        // one user's own time, the worked / billed split and the money are
        // reporting and invoicing concerns, and the approval state is read
        // from the timesheet rollup rather than per entry.
        let _ = (
            user_id,
            start_time,
            end_time,
            worked_minutes,
            billable_minutes,
            task_id,
            company_id,
            hourly_rate,
            total_amount,
            approval_status,
            user_name,
        );
    }

    #[allow(dead_code)]
    fn timesheet_summary_fields_this_page_reads(
        resp: mokosh_types::time_tracking::TimesheetSummaryResponse,
    ) {
        let mokosh_types::time_tracking::TimesheetSummaryResponse {
            user_id,
            week_start,
            total_minutes,
            billable_minutes,
            entry_count,
            approval_status,
            decided_by_id,
            decided_at,
            rejection_reason,
        } = resp;
        // The badge-only decode on the timesheet grid.
        let _ = RemoteTimesheet {
            approval_status: approval_status.clone(),
        };
        let _ = ApprovalSummary {
            user_id,
            week_start: Some(week_start),
            total_minutes,
            billable_minutes,
            entry_count,
            approval_status,
            decided_by_id,
            decided_at,
            rejection_reason,
        };
    }

    #[allow(dead_code)]
    fn work_type_fields_this_page_reads(resp: mokosh_types::time_tracking::WorkTypeResponse) {
        let mokosh_types::time_tracking::WorkTypeResponse {
            id,
            name,
            description,
            default_billable,
            default_rate,
            is_active,
            sort_order,
        } = resp;
        let _ = crate::hooks::WorkTypeRow { id, name };
        // The Work Type select needs a value and a label; the rest is the
        // Settings page's business.
        let _ = (
            description,
            default_billable,
            default_rate,
            is_active,
            sort_order,
        );
    }

    #[allow(dead_code)]
    fn rounding_rule_fields_this_page_reads(
        resp: mokosh_types::time_tracking::TimeRoundingRuleResponse,
    ) {
        let mokosh_types::time_tracking::TimeRoundingRuleResponse {
            id,
            name,
            increment_minutes,
            rounding_method,
            minimum_minutes,
            is_default,
        } = resp;
        let _ = RoundingRuleRow {
            name,
            increment_minutes,
            rounding_method,
            minimum_minutes,
            is_default,
        };
        // The rules are listed, never linked to or edited from here.
        let _ = id;
    }

    /// The tolerance the assertion above states, exercised.
    /// A response from a server that predates `entry_kind` and the
    /// later timestamps still decodes; the missing fields read as `None`
    /// rather than failing the whole list.
    #[test]
    fn an_older_servers_entry_still_decodes_with_the_new_fields_absent() {
        let decoded: RemoteTimeEntry = serde_json::from_value(serde_json::json!({
            "id": uuid::Uuid::nil(),
            "date": "2026-06-18",
            "duration_minutes": 60,
            "is_billable": true,
        }))
        .expect("an older server's entry decodes");
        assert_eq!(decoded.entry_kind, None);
        assert_eq!(decoded.created_at, None);
        assert_eq!(decoded.updated_at, None);
        assert_eq!(decoded.work_type_id, None);
        assert_eq!(decoded.duration_minutes, 60);
    }

    /// The write path has the opposite rule: what goes on the wire is exactly
    /// the shape `CreateTimeEntryRequest` declares. The work-item ids are
    /// omitted rather than nulled so the server's `derive_work_category`
    /// consistency check sees a general entry as general.
    #[test]
    fn a_general_entry_posts_no_work_item_keys() {
        let body = CreateTimeEntryBody {
            user_id: uuid::Uuid::nil(),
            date: NaiveDate::from_ymd_opt(2026, 6, 18).expect("valid date"),
            duration_minutes: Some(60),
            work_type_id: uuid::Uuid::nil(),
            ticket_id: None,
            project_id: None,
            task_id: None,
            work_category: Some("general".to_string()),
            company_id: None,
            notes: Some("Overhead".to_string()),
            is_billable: false,
        };
        let json = serde_json::to_value(&body).expect("body serializes");
        assert!(json.get("ticket_id").is_none());
        assert!(json.get("project_id").is_none());
        assert!(json.get("task_id").is_none());
        // A tenant with no internal company sends an explicit null, which
        // The server accepts that as employee time.
        assert_eq!(json["company_id"], serde_json::Value::Null);
        assert_eq!(json["date"], "2026-06-18");
    }

    /// The week a tile covers is closed at both ends.
    ///
    /// The old predicate was `date >= week_start` with nothing above it, so
    /// an entry dated next month counted as this week's. Time entries can be
    /// dated forward, so that was reachable rather than theoretical.
    #[test]
    fn the_week_is_bounded_at_both_ends() {
        let wednesday = NaiveDate::from_ymd_opt(2026, 6, 17).expect("valid date");
        let (start, end) = week_bounds(wednesday);
        assert_eq!(
            start,
            NaiveDate::from_ymd_opt(2026, 6, 15).unwrap(),
            "Monday"
        );
        assert_eq!(end, NaiveDate::from_ymd_opt(2026, 6, 21).unwrap(), "Sunday");
        assert!(in_window(start, start, end), "the first day is in");
        assert!(in_window(end, start, end), "and so is the last");
        assert!(!in_window(start - Duration::days(1), start, end));
        assert!(
            !in_window(end + Duration::days(1), start, end),
            "a future-dated entry is not this week"
        );
        // A Monday and a Sunday resolve to their own week, not the next or
        // previous one.
        assert_eq!(week_bounds(start).0, start);
        assert_eq!(week_bounds(end).0, start);
    }

    /// Every tile is scoped to the same window, so the row reads as one
    /// scale. Before this the category tiles carried no date predicate and
    /// summed every row the client had fetched.
    #[test]
    fn every_tile_covers_the_same_week() {
        let today = NaiveDate::from_ymd_opt(2026, 6, 17).expect("valid date");
        let (start, end) = week_bounds(today);
        // Built from the wire shape rather than a struct literal: the same
        // decode the list itself does, so a field renamed on the server
        // fails here too.
        let entry = |date: NaiveDate, minutes: i64, billable: bool, kind: &str| {
            serde_json::from_value::<RemoteTimeEntry>(serde_json::json!({
                "id": uuid::Uuid::nil(),
                "date": date.format("%Y-%m-%d").to_string(),
                "duration_minutes": minutes,
                "is_billable": billable,
                "entry_kind": kind,
            }))
            .expect("an entry decodes")
        };
        let entries = vec![
            entry(today, 60, true, "client"),
            entry(today, 30, false, "client"),
            entry(today, 15, false, "employee"),
            // Last week and next week: in the fetched list, out of the window.
            entry(start - Duration::days(1), 480, true, "client"),
            entry(end + Duration::days(1), 480, true, "client"),
        ];
        let this_week = |e: &RemoteTimeEntry| in_window(e.date, start, end);

        assert_eq!(sum_minutes(&entries, this_week), 105, "the week's total");
        assert_eq!(
            sum_minutes(&entries, |e| this_week(e) && e.is_billable),
            60,
            "the 8h either side is not this week's billable time"
        );
        assert_eq!(
            sum_minutes(&entries, |e| this_week(e) && is_unbilled_client_work(e)),
            30
        );
        assert_eq!(
            sum_minutes(&entries, |e| this_week(e) && is_employee_time(e)),
            15
        );
        // And the three categories partition the week's total, which is what
        // makes them readable as a breakdown of the tile above them.
        assert_eq!(60 + 30 + 15, 105);
    }

    /// No surface on this page may compute a day from the UTC
    /// clock. "Today" is where the person is, and this
    /// file had five instances of the UTC day - one of them deciding the date
    /// a billable time entry is filed under. A source scan, because the
    /// helper is one call away and nothing else would notice its return.
    #[test]
    fn no_day_on_this_page_comes_from_the_utc_clock() {
        let src = include_str!("time.rs");
        let body = &src[..src
            .find("fn no_day_on_this_page_comes_from_the_utc_clock")
            .expect("this test")];
        assert!(
            !body.contains("Utc::now().date_naive()"),
            "a day here must come from crate::utils::datetime::user_today(), \
             which reads the user's own timezone"
        );
    }
}

/// "Week of May 4-10, 2026", or "Week of Apr 27 - May 3, 2026" when the week
/// crosses a month boundary (and "Dec 29, 2025 - Jan 4, 2026" across a year).
fn week_range_label(start: NaiveDate, end: NaiveDate) -> String {
    let month = |d: NaiveDate| crate::utils::datetime::month_name(d.month());
    if start.year() != end.year() {
        format!(
            "Week of {} {}, {} - {} {}, {}",
            month(start),
            start.day(),
            start.year(),
            month(end),
            end.day(),
            end.year()
        )
    } else if start.month() != end.month() {
        format!(
            "Week of {} {} - {} {}, {}",
            month(start),
            start.day(),
            month(end),
            end.day(),
            start.year()
        )
    } else {
        format!(
            "Week of {} {}-{}, {}",
            month(start),
            start.day(),
            end.day(),
            start.year()
        )
    }
}

#[cfg(test)]
mod week_label_tests {
    use super::*;

    fn d(y: i32, m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, day).unwrap()
    }

    #[test]
    fn same_month() {
        assert_eq!(
            week_range_label(d(2026, 5, 4), d(2026, 5, 10)),
            "Week of May 4-10, 2026"
        );
    }

    #[test]
    fn crossing_month_names_both() {
        let l = week_range_label(d(2026, 4, 27), d(2026, 5, 3));
        assert!(l.contains("April") && l.contains("May"), "{l}");
    }

    #[test]
    fn crossing_year_names_both_years() {
        let l = week_range_label(d(2025, 12, 29), d(2026, 1, 4));
        assert!(l.contains("2025") && l.contains("2026"), "{l}");
    }
}

/// The timesheet grid labels a row from the work-item names the
/// server joins into each entry, not from `GET /tickets` and
/// `GET /projects`.
#[cfg(test)]
mod work_item_tests {
    use super::{grid_work_item, RemoteTimeEntry};

    fn entry(json: &str) -> RemoteTimeEntry {
        serde_json::from_str(json).expect("deserialise time entry")
    }

    const TICKET: &str = "33333333-3333-4333-8333-333333333333";
    const PROJECT: &str = "44444444-4444-4444-8444-444444444444";

    #[test]
    fn a_ticket_row_reads_its_number_and_title_from_the_entry() {
        let e = entry(&format!(
            r#"{{"id":"11111111-1111-4111-8111-111111111111","date":"2026-10-12","ticket_id":"{TICKET}","ticket_number":"TKT-1042","ticket_title":"Printer offline"}}"#
        ));
        let (label, tooltip, route) = grid_work_item(&e);
        assert_eq!(label, "TKT-1042: Printer offline");
        assert!(tooltip.is_none());
        assert!(route.is_some(), "the row still links out");
    }

    /// The masking this removes: the old grid printed "Ticket 4f3a1b2c" built
    /// from the id when its `/tickets` fetch was late, truncated by pagination
    /// or failed, which looked like a label rather than a failure.
    #[test]
    fn a_ticket_with_no_name_is_a_placeholder_carrying_the_id() {
        let e = entry(&format!(
            r#"{{"id":"11111111-1111-4111-8111-111111111111","date":"2026-10-12","ticket_id":"{TICKET}"}}"#
        ));
        let (label, tooltip, route) = grid_work_item(&e);
        assert_eq!(label, "Ticket");
        assert_eq!(
            tooltip.as_deref(),
            Some(&format!("Unresolved ticket {TICKET}")[..])
        );
        assert!(route.is_some());
    }

    #[test]
    fn a_project_row_reads_its_name_from_the_entry() {
        let e = entry(&format!(
            r#"{{"id":"11111111-1111-4111-8111-111111111111","date":"2026-10-12","project_id":"{PROJECT}","project_name":"Office move"}}"#
        ));
        let (label, tooltip, _) = grid_work_item(&e);
        assert_eq!(label, "Project: Office move");
        assert!(tooltip.is_none());
    }

    #[test]
    fn a_project_with_no_name_is_a_placeholder_carrying_the_id() {
        let e = entry(&format!(
            r#"{{"id":"11111111-1111-4111-8111-111111111111","date":"2026-10-12","project_id":"{PROJECT}"}}"#
        ));
        let (label, tooltip, _) = grid_work_item(&e);
        assert_eq!(label, "Project");
        assert_eq!(
            tooltip.as_deref(),
            Some(&format!("Unresolved project {PROJECT}")[..])
        );
    }

    /// Neither a ticket nor a project is the MSP's own time. Nothing failed to
    /// resolve, so there is no tooltip and no log line.
    #[test]
    fn an_entry_with_no_work_item_is_internal_and_is_not_logged() {
        let e = entry(r#"{"id":"11111111-1111-4111-8111-111111111111","date":"2026-10-12"}"#);
        let (label, tooltip, route) = grid_work_item(&e);
        assert_eq!(label, "Internal");
        assert!(tooltip.is_none());
        assert!(route.is_none());
    }

    /// A number with no title still labels the row with the number, which is
    /// a real state: the server joins both columns, and a ticket's title can
    /// be empty while its number cannot.
    #[test]
    fn a_number_without_a_title_is_still_a_name() {
        let e = entry(&format!(
            r#"{{"id":"11111111-1111-4111-8111-111111111111","date":"2026-10-12","ticket_id":"{TICKET}","ticket_number":"TKT-7"}}"#
        ));
        let (label, tooltip, _) = grid_work_item(&e);
        assert_eq!(label, "TKT-7");
        assert!(tooltip.is_none());
    }
}

#[cfg(test)]
mod pivot_tests {
    use super::{pivot_timesheet_rows, RemoteTimeEntry};
    use chrono::NaiveDate;

    fn entry(json: &str) -> RemoteTimeEntry {
        serde_json::from_str(json).expect("deserialise time entry")
    }

    const TICKET_A: &str = "33333333-3333-4333-8333-333333333333";
    const TICKET_B: &str = "55555555-5555-4555-8555-555555555555";

    /// Two distinct unresolved tickets (both missing
    /// `ticket_number`/`ticket_title`, so both render the same placeholder
    /// label "Ticket") must not merge into one pivot row.
    #[test]
    fn two_unresolved_tickets_get_separate_rows_with_their_own_minutes_and_route() {
        let a = entry(&format!(
            r#"{{"id":"11111111-1111-4111-8111-111111111111","date":"2026-10-12","ticket_id":"{TICKET_A}","duration_minutes":60}}"#
        ));
        let b = entry(&format!(
            r#"{{"id":"22222222-2222-4222-8222-222222222222","date":"2026-10-13","ticket_id":"{TICKET_B}","duration_minutes":45}}"#
        ));
        let start = NaiveDate::parse_from_str("2026-10-12", "%Y-%m-%d").unwrap();

        let rows = pivot_timesheet_rows(&[a, b], start);

        assert_eq!(rows.len(), 2, "each distinct ticket id gets its own row");
        assert_eq!(rows[0].label, "Ticket");
        assert_eq!(rows[0].buckets, [60, 0, 0, 0, 0, 0, 0]);
        assert_eq!(rows[1].label, "Ticket");
        assert_eq!(rows[1].buckets, [0, 45, 0, 0, 0, 0, 0]);
        assert_ne!(
            rows[0].route, rows[1].route,
            "each row still links to its own ticket's detail page"
        );
    }
}

#[cfg(test)]
mod readonly_gate_tests {
    /// every mutate control this file gates on `can_mutate`
    /// must also gate on `can_write`, so a ReadOnly caller sees it
    /// disabled even while the server is reachable. Slices off this
    /// module's own source first, since it quotes the exact patterns it
    /// checks for.
    fn code() -> String {
        let src = include_str!("time.rs");
        let end = src.find("mod readonly_gate_tests").unwrap();
        src[..end].split_whitespace().collect::<Vec<_>>().join(" ")
    }

    #[test]
    fn readonly_role_disables_every_target_control() {
        let code = code();
        assert_eq!(
            code.matches("let can_write = crate::hooks::use_auth().read().can_write();")
                .count(),
            4,
            "TimeEntryNewPage, TimesheetsPage, TimesheetApprovalsPage and \
             TimeEntryEditModal must each read can_write"
        );
        assert_eq!(
            code.matches("disabled: !can_mutate || !can_write,").count(),
            4,
            "Save Time Entry, Withdraw, and the edit modal's Delete and Save \
             Changes buttons must combine can_mutate with can_write"
        );
        assert_eq!(
            code.matches("disabled: row_busy || !can_mutate || !can_write,")
                .count(),
            2,
            "the row-level Approve and Reject buttons must combine \
             can_mutate with can_write"
        );
        assert_eq!(
            code.matches("disabled: reason_empty || !can_mutate || !can_write,")
                .count(),
            1,
            "the reject-confirm button must combine can_mutate with can_write"
        );
        assert_eq!(
            code.matches(
                "disabled: already_approved || !has_entries || !can_mutate || !can_write,"
            )
            .count(),
            1,
            "the Submit Timesheet trigger button must combine can_mutate with can_write"
        );
        assert_eq!(
            code.matches("disabled: !certified() || !can_mutate || !can_write,")
                .count(),
            1,
            "the submit-confirmation modal's Submit for Approval button must \
             combine can_mutate with can_write"
        );
    }

    /// Renders real fixtures for a ReadOnly role and checks the `disabled`
    /// attribute actually lands in the output, rather than trusting only the
    /// source-string check above. Covers the controls that render on the
    /// very first synchronous pass, with no resource needing to resolve:
    /// `TimeEntryNewPage`'s Save button, `TimesheetsPage`'s Submit Timesheet
    /// trigger (reached by the default "not pending, not approved" state a
    /// failed/loading summary fetch also produces), and the self-contained
    /// `TimeEntryEditModal`'s Delete and Save Changes buttons. Withdraw (only
    /// drawn once the week's approval status resolves to "pending") and the
    /// submit-confirmation modal's own Submit for Approval button (only drawn
    /// after a click opens it) need state this static-render harness cannot
    /// reach without a mocked server, so they stay on the grep check above.
    mod render_tests {
        use super::super::{TimeEntryEditModal, TimeEntryNewPage, TimesheetsPage};
        use crate::hooks::auth::AuthContext;
        use dioxus::prelude::*;
        use mokosh_types::auth::{CurrentUser, UserRole};

        fn fixture_user(role: UserRole) -> CurrentUser {
            serde_json::from_value(serde_json::json!({
                "id": "11111111-1111-1111-1111-111111111111",
                "tenant_id": "22222222-2222-2222-2222-222222222222",
                "email": "fixture@example.com",
                "first_name": "Fixture",
                "last_name": "User",
                "role": role,
                "timezone": "UTC",
                "avatar_url": null,
            }))
            .expect("fixture CurrentUser must deserialize")
        }

        fn fixture_entry() -> super::super::RemoteTimeEntry {
            serde_json::from_value(serde_json::json!({
                "id": "33333333-3333-3333-3333-333333333333",
                "date": "2026-01-05",
            }))
            .expect("fixture RemoteTimeEntry must deserialize")
        }

        thread_local! {
            static FIXTURE_ROLE: std::cell::Cell<UserRole> = const { std::cell::Cell::new(UserRole::Technician) };
        }

        #[derive(Clone, Routable, Debug, PartialEq)]
        enum TestRoute {
            #[route("/")]
            Root {},
        }

        #[derive(Clone, Copy, PartialEq)]
        enum Target {
            NewPage,
            TimesheetsPage,
            EditModal,
        }

        thread_local! {
            static FIXTURE_TARGET: std::cell::Cell<Target> = const { std::cell::Cell::new(Target::NewPage) };
        }

        #[component]
        fn Root() -> Element {
            let role = FIXTURE_ROLE.with(|r| r.get());
            use_context_provider(|| {
                Signal::new(AuthContext {
                    user: Some(fixture_user(role)),
                    ..AuthContext::default()
                })
            });
            crate::components::use_page_title_provider();
            crate::hooks::use_work_types_provider();
            match FIXTURE_TARGET.with(|t| t.get()) {
                Target::NewPage => rsx! { TimeEntryNewPage {} },
                Target::TimesheetsPage => rsx! { TimesheetsPage {} },
                Target::EditModal => rsx! {
                    TimeEntryEditModal {
                        entry: fixture_entry(),
                        onclose: move |_| {},
                        onsaved: move |_| {},
                    }
                },
            }
        }

        fn render(target: Target, role: UserRole) -> String {
            FIXTURE_TARGET.with(|t| t.set(target));
            FIXTURE_ROLE.with(|r| r.set(role));
            let mut dom = VirtualDom::new(|| rsx! { Router::<TestRoute> {} });
            dom.rebuild_in_place();
            dioxus_ssr::render(&dom)
        }

        #[test]
        fn readonly_caller_sees_save_time_entry_disabled() {
            let out = render(Target::NewPage, UserRole::ReadOnly);
            assert!(
                out.contains("disabled=\"true\""),
                "a ReadOnly caller must see Save Time Entry rendered disabled; got: {out}"
            );
        }

        #[test]
        fn write_capable_caller_sees_save_time_entry_enabled() {
            let out = render(Target::NewPage, UserRole::Admin);
            assert!(
                !out.contains("disabled=\"true\""),
                "an Admin caller must not see Save Time Entry disabled; got: {out}"
            );
        }

        #[test]
        fn readonly_caller_sees_submit_timesheet_disabled() {
            let out = render(Target::TimesheetsPage, UserRole::ReadOnly);
            assert!(
                out.contains("disabled=\"true\""),
                "a ReadOnly caller must see Submit Timesheet rendered disabled \
                 even with no time logged for the week; got: {out}"
            );
        }

        #[test]
        fn readonly_caller_sees_edit_modal_buttons_disabled() {
            let out = render(Target::EditModal, UserRole::ReadOnly);
            assert_eq!(
                out.matches("disabled=\"true\"").count(),
                2,
                "a ReadOnly caller must see both Delete and Save Changes \
                 rendered disabled; got: {out}"
            );
        }

        #[test]
        fn write_capable_caller_sees_edit_modal_buttons_enabled() {
            let out = render(Target::EditModal, UserRole::Admin);
            assert!(
                !out.contains("disabled=\"true\""),
                "an Admin caller must not see either edit-modal button disabled; got: {out}"
            );
        }
    }
}
