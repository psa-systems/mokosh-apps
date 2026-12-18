//! View + edit surfaces for saved dashboards.
//!
//! The read-only render pipeline: layout JSONB ->
//! typed `DashboardLayout` -> CSS-grid placement of widget cards.
//!
//! The editor (toggle, per-widget grid-coord inputs,
//! add-from-catalog, save round-trip through `PATCH /dashboards/{id}`)
//! and replaces the placeholder bodies with real data fetches against
//! existing PSA endpoints. The editor uses number inputs rather than
//! drag-and-drop to avoid a heavy dnd dependency for the v1; the
//! acceptance criteria explicitly accept this shape.

use chrono::{Datelike, Duration, Utc, Weekday};
use dioxus::prelude::*;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::components::{
    use_page_title, AlertType, Button, ButtonVariant, Card, Input, PageHeader, StatCard, Table,
    TableBody, TableCell, TableHead, TableHeader, TableRow,
};
use crate::utils::Paginated;

/// Layout JSONB shape the SPA owns. The server stores `layout` as an
/// opaque `serde_json::Value`; this struct is the canonical schema the
/// view + editor surfaces deserialise from. Unknown widget keys render
/// as an "Unknown widget" placeholder so a forward-compatible server
/// row never blank-screens the page.
// SPEC-14.4.22: layout schema the server stores as opaque JSONB; an
// unknown widget_key still deserializes and renders as a placeholder.
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
pub struct DashboardLayout {
    #[serde(default)]
    pub widgets: Vec<WidgetSpec>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub struct WidgetSpec {
    pub widget_key: String,
    #[serde(default = "default_grid_one")]
    pub grid_col: u32,
    #[serde(default = "default_grid_one")]
    pub grid_row: u32,
    #[serde(default = "default_grid_span")]
    pub grid_col_span: u32,
    #[serde(default = "default_grid_one")]
    pub grid_row_span: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filter_scope: Option<serde_json::Value>,
}

// SPEC-14.4.22: col/row default to 1; the span defaults to 4.
fn default_grid_one() -> u32 {
    1
}
fn default_grid_span() -> u32 {
    4
}

// `Default` is required so this row can back a
// `use_remote_resource::<SavedDashboardRow>` (the hook's `T: Default` bound);
// the default row is only ever produced for a non-outage failure the hook
// degrades to `Ready(default)`, never rendered as real content.
#[derive(Clone, Debug, Default, Deserialize)]
struct SavedDashboardRow {
    #[allow(dead_code)]
    id: Uuid,
    name: String,
    #[serde(default)]
    layout: serde_json::Value,
}

#[derive(Clone, Debug, Default, Serialize)]
struct UpdateLayoutBody {
    layout: serde_json::Value,
}

/// Catalog of supported widget keys. Used by both the renderer and
/// the editor's add-widget panel.
pub struct WidgetCatalogEntry {
    pub key: &'static str,
    pub title: &'static str,
    pub placeholder: &'static str,
}

// SPEC-14.4.23: the fixed set of widget keys the editor and renderer know.
pub const WIDGET_CATALOG: &[WidgetCatalogEntry] = &[
    WidgetCatalogEntry {
        key: "tickets_by_status",
        title: "Tickets by status",
        placeholder: "Open tickets grouped by priority bucket.",
    },
    WidgetCatalogEntry {
        key: "time_this_week",
        title: "Time this week",
        placeholder: "Hours logged Monday through today.",
    },
    WidgetCatalogEntry {
        key: "sla_at_risk",
        title: "SLA at risk",
        placeholder: "Tickets approaching SLA breach.",
    },
    WidgetCatalogEntry {
        key: "open_invoices",
        title: "Open invoices",
        placeholder: "Invoices in sent / overdue state.",
    },
    WidgetCatalogEntry {
        key: "recent_audit_log",
        title: "Recent audit log",
        placeholder: "Last 5 audit events in the tenant.",
    },
];

pub fn catalog_lookup(key: &str) -> Option<&'static WidgetCatalogEntry> {
    WIDGET_CATALOG.iter().find(|w| w.key == key)
}

/// View one saved dashboard by id. Toggles into the editor inline.
// SPEC-14.4.21: /dashboards/:id/view shows one saved dashboard with an
// inline editor toggle.
#[component]
pub fn SavedDashboardViewPage(id: String) -> Element {
    let version = use_signal(|| 0u32);
    // Computed once in the body (a plain reactive flag read) so the
    // editor's Save re-enables itself on reconnect. Read before any early
    // return, per the rules of hooks.
    let can_mutate = crate::hooks::use_can_mutate();
    // Hide the editor for a ReadOnly caller; the server also refuses the
    // PATCH, but the editor should never render for a role that can't save.
    let can_write = crate::hooks::use_auth().read().can_write();
    let id_for_fetch = id.clone();
    // The saved dashboard row is this page's PRIMARY resource - if
    // it fails to load, there is nothing meaningful to render. Move to
    // `use_remote_resource` so an outage surfaces the honest unavailable state
    // instead of a perpetual "Loading…". The fetcher returns the raw
    // `Result` (no `.ok()`); the `version` subscription stays inside the
    // closure so a Save still refetches, and the hook adds the
    // reachability + tenant-generation deps itself.
    let row_resource = crate::hooks::use_remote_resource(move || {
        let id = id_for_fetch.clone();
        async move {
            let _ = version.read();
            crate::hooks::fetch::api::get_authed::<SavedDashboardRow>(&format!("/dashboards/{id}"))
                .await
        }
    });
    // Set the tab title (the saved dashboard's name once loaded)
    // unconditionally, BEFORE the unavailable early return, per the rules of
    // hooks. The persistent AppShell reads it.
    let title = row_resource
        .ready()
        .map(|d| d.name.clone())
        .unwrap_or_else(|| "Dashboard".to_string());
    use_page_title(&title);
    // SPEC-14.4.25: a load failure on the primary resource renders
    // ContentUnavailable rather than a perpetual loading state.
    if row_resource.is_unavailable() {
        return rsx! {
            crate::components::ContentUnavailable { title: "Dashboard".to_string() }
        };
    }
    // `into_ready()` keeps the Loading (None) vs Ready (Some) distinction the
    // old `.flatten()` provided, so a still-loading page keeps its "Loading…"
    // header rather than flashing an empty editor.
    let row = row_resource.into_ready();

    rsx! {
        match row {
            Some(d) => render_saved_dashboard_body(d, version, can_mutate, can_write),
            None => rsx! {
                PageHeader {
                    // The same trail as the loaded branch, so the crumbs do not
                    // appear a beat after the header (that is exactly the
                    // kind of reflow to avoid).
                    title: "Dashboard".to_string(),
                    subtitle: "Loading…".to_string(),
                    breadcrumbs: rsx! {
                        crate::components::Breadcrumbs {
                            items: vec![
                                crate::components::BreadcrumbItem {
                                    label: "Dashboards".to_string(),
                                    route: Some(crate::Route::SavedDashboards {}),
                                },
                                crate::components::BreadcrumbItem {
                                    label: "Dashboard".to_string(),
                                    route: None,
                                },
                            ],
                        }
                    },
                }
            },
        }
    }
}

/// `/dashboard` entrypoint. Hits `/dashboards/default` first so a user
/// who pinned a saved layout lands on it; absence of a pinned row
/// renders the v1 hardcoded dashboard as the fallback.
/// A contact-plane session has no `/dashboards/*` surface
/// (those are staff-scoped saved layouts). Dispatch to the staff body
/// or short-circuit to the hardcoded `DashboardPage` (which itself
/// branches to the contact-summary path) BEFORE any hook fires, so
/// the hooks-before-return guard stays green: the staff body
/// lives in its own component and runs its hooks unconditionally.
// SPEC-14.4.21: /dashboard resolves to a pinned saved dashboard, or the
// hardcoded dashboard if the caller has none pinned.
#[component]
pub fn DefaultDashboardPage() -> Element {
    #[cfg(feature = "web")]
    if crate::hooks::fetch::api::has_contact_session()
        && crate::hooks::fetch::api::current_access_token().is_none()
    {
        return rsx! { crate::pages::dashboard::DashboardPage {} };
    }
    rsx! { StaffDefaultDashboardBody {} }
}

#[component]
fn StaffDefaultDashboardBody() -> Element {
    // The pinned-default lookup is this page's PRIMARY resource.
    // On an outage the old `.ok().flatten()` collapsed a failed fetch to
    // `None`, which silently fell through to the hardcoded dashboard and hid
    // the outage as "no pin". `use_remote_resource` keeps the failure so we
    // render the honest unavailable state instead. The fetcher returns the raw
    // `Result<Option<_>, _>`; a real absence still resolves to `Ready(None)`.
    let default_resource = crate::hooks::use_remote_resource(|| async {
        crate::hooks::fetch::api::get_authed::<Option<SavedDashboardRow>>("/dashboards/default")
            .await
    });
    // Set the tab title unconditionally, BEFORE the unavailable
    // early return (rules of hooks). A pinned dashboard shows its own name; the
    // hardcoded fallback (None branch -> DashboardPage) sets "Dashboard" itself.
    let title = default_resource
        .ready()
        .and_then(|pinned| pinned.as_ref())
        .map(|d| d.name.clone())
        .unwrap_or_else(|| "Dashboard".to_string());
    use_page_title(&title);
    // SPEC-14.4.26: an outage renders ContentUnavailable; a genuine absence
    // of a pinned dashboard (Ready(None)) falls through to the hardcoded
    // dashboard below instead.
    if default_resource.is_unavailable() {
        // This is the /dashboard entrypoint, so no self-referential link.
        return rsx! {
            crate::components::ContentUnavailable {
                title: "Dashboard".to_string(),
                show_dashboard_link: false,
            }
        };
    }
    let pinned = default_resource.value_or_default();

    match pinned {
        Some(d) => rsx! { {render_read_only(d)} },
        None => rsx! { crate::pages::dashboard::DashboardPage {} },
    }
}

/// `SavedDashboardViewPage`'s body dispatch: a `ReadOnly` caller (no
/// `can_write`) gets the same `render_read_only` the pinned-default path
/// already uses, since the server would refuse their PATCH anyway; everyone
/// else keeps the editor behind the existing `can_mutate` reachability gate.
/// Pulled out of `SavedDashboardViewPage` so the gate is testable with
/// `dioxus_ssr` without standing up the page's resource fetch.
fn render_saved_dashboard_body(
    d: SavedDashboardRow,
    version: Signal<u32>,
    can_mutate: bool,
    can_write: bool,
) -> Element {
    if can_write {
        render_with_editor(d, version, can_mutate)
    } else {
        render_read_only(d)
    }
}

fn render_read_only(d: SavedDashboardRow) -> Element {
    let layout: DashboardLayout = serde_json::from_value(d.layout.clone()).unwrap_or_default();
    rsx! {
        PageHeader {
            title: d.name,
            subtitle: "Saved dashboard".to_string(),
        }
        {render_grid(&layout)}
    }
}

// SPEC-14.4.27: only Save is blocked while unreachable; Cancel and the
// draft-editing controls stay enabled since they never reach the server.
fn render_with_editor(d: SavedDashboardRow, mut version: Signal<u32>, can_mutate: bool) -> Element {
    let initial: DashboardLayout = serde_json::from_value(d.layout.clone()).unwrap_or_default();
    let mut editing = use_signal(|| false);
    let mut draft = use_signal(|| initial.clone());
    let mut dirty = use_signal(|| false);
    let dashboard_id = d.id;
    let name = d.name.clone();

    // SPEC-14.4.28: save round-trips the draft layout through
    // PATCH /dashboards/{id} and bumps `version` to refetch on success.
    let on_save = move |_| {
        let layout = draft.read().clone();
        spawn(async move {
            let body = UpdateLayoutBody {
                layout: serde_json::to_value(&layout).unwrap_or(serde_json::json!({})),
            };
            match crate::hooks::fetch::api::patch_authed::<SavedDashboardRow, _>(
                &format!("/dashboards/{dashboard_id}"),
                &body,
            )
            .await
            {
                Ok(_) => {
                    crate::hooks::toast::push_toast(AlertType::Success, "Layout saved");
                    editing.set(false);
                    dirty.set(false);
                    version += 1;
                }
                Err(e) => {
                    crate::hooks::toast::push_toast(AlertType::Error, format!("Save failed: {e}"));
                }
            }
        });
    };

    let on_cancel = move |_| {
        draft.set(initial.clone());
        dirty.set(false);
        editing.set(false);
    };

    let on_edit = move |_| editing.set(true);

    let mut on_add_widget = move |key: &'static str| {
        let next_row = draft
            .read()
            .widgets
            .iter()
            .map(|w| w.grid_row)
            .max()
            .unwrap_or(0)
            + 1;
        draft.write().widgets.push(WidgetSpec {
            widget_key: key.to_string(),
            grid_col: 1,
            grid_row: next_row,
            grid_col_span: 6,
            grid_row_span: 1,
            filter_scope: None,
        });
        dirty.set(true);
    };

    let actions = if *editing.read() {
        rsx! {
            div { class: "inline-flex gap-2",
                // Cancel only resets the in-memory draft (no server call), so
                // it stays enabled while down; only Save writes to the server.
                Button { variant: ButtonVariant::Secondary, onclick: on_cancel, "Cancel" }
                // Save is the only control that writes to the server
                // (PATCH /dashboards/{id}); block it while the server is
                // unreachable so the click cannot silently fail.
                Button {
                    variant: ButtonVariant::Primary,
                    onclick: on_save,
                    disabled: !can_mutate,
                    title: (!can_mutate).then(|| "Can't save the layout while the server is unreachable".to_string()),
                    "Save layout"
                }
            }
        }
    } else {
        rsx! {
            Button { variant: ButtonVariant::Secondary, onclick: on_edit, "Edit layout" }
        }
    };

    // The trail this screen never had.
    let crumbs = vec![
        crate::components::BreadcrumbItem {
            label: "Dashboards".to_string(),
            route: Some(crate::Route::SavedDashboards {}),
        },
        crate::components::BreadcrumbItem {
            label: name.clone(),
            route: None,
        },
    ];
    rsx! {
        PageHeader {
            title: name,
            subtitle: "Saved dashboard".to_string(),
            actions: actions,
            breadcrumbs: rsx! {
                crate::components::Breadcrumbs { items: crumbs }
            },
        }
        if *editing.read() {
            // The add-widget buttons, the per-widget coord inputs,
            // and Remove all mutate the in-memory `draft` only (never the
            // server); they are persisted solely by the disabled Save, so they
            // stay enabled while down - mirroring invitations.rs, where the invite
            // form inputs stay editable and only the submit is blocked.
            Card { title: "Add widget".to_string(),
                div { class: "flex flex-wrap gap-2",
                    for entry in WIDGET_CATALOG.iter() {
                        {
                            let key = entry.key;
                            rsx! {
                                Button {
                                    variant: ButtonVariant::Secondary,
                                    onclick: move |_| on_add_widget(key),
                                    "+ {entry.title}"
                                }
                            }
                        }
                    }
                }
            }
            {render_editor_grid(draft, dirty)}
        } else {
            {render_grid(&draft.read())}
        }
    }
}

fn render_grid(layout: &DashboardLayout) -> Element {
    if layout.widgets.is_empty() {
        return rsx! {
            div { class: "p-6 text-center text-muted",
                "This dashboard has no widgets yet. Click 'Edit layout' to add some."
            }
        };
    }
    rsx! {
        div { class: "grid grid-cols-12 gap-4",
            for (idx, w) in layout.widgets.iter().enumerate() {
                {render_widget_cell(w, idx)}
            }
        }
    }
}

fn render_editor_grid(draft: Signal<DashboardLayout>, dirty: Signal<bool>) -> Element {
    let widgets = draft.read().widgets.clone();
    if widgets.is_empty() {
        return rsx! {
            div { class: "p-6 text-center text-muted mt-4",
                "Empty layout. Add a widget from the catalog above."
            }
        };
    }
    rsx! {
        div { class: "grid grid-cols-12 gap-4 mt-4",
            for (idx, w) in widgets.iter().enumerate() {
                {render_widget_editor_cell(w.clone(), idx, draft, dirty)}
            }
        }
    }
}

fn render_widget_cell(w: &WidgetSpec, idx: usize) -> Element {
    let entry = catalog_lookup(&w.widget_key);
    // SPEC-14.4.22: an unrecognized widget_key still renders, as a
    // placeholder, instead of blank-screening the page.
    let title = entry.map(|e| e.title).unwrap_or_else(|| {
        // A widget_key the catalog does not know is an
        // unresolved reference, not a legitimately-blank widget. Log
        // it via the string-keyed sibling of `unresolved`.
        let _ = crate::utils::unresolved_by_key(
            "dashboards.widget_catalog",
            "widget_key",
            &w.widget_key,
            "Unknown widget",
        );
        "Unknown widget"
    });
    let style = grid_style(w);
    let key = format!("w-{idx}-{}", w.widget_key);
    // `time_this_week` renders as a `StatCard`, which already carries its own
    // card chrome (border, shadow, padding) and label, so wrapping it in
    // another titled `Card` would double up both.
    if w.widget_key == "time_this_week" {
        return rsx! {
            div { key: "{key}", style: "{style}",
                {render_widget_body(&w.widget_key)}
            }
        };
    }
    rsx! {
        div { key: "{key}", style: "{style}",
            Card { title: title.to_string(),
                {render_widget_body(&w.widget_key)}
            }
        }
    }
}

fn render_widget_editor_cell(
    w: WidgetSpec,
    idx: usize,
    mut draft: Signal<DashboardLayout>,
    mut dirty: Signal<bool>,
) -> Element {
    let entry = catalog_lookup(&w.widget_key);
    let title = entry.map(|e| e.title).unwrap_or_else(|| {
        let _ = crate::utils::unresolved_by_key(
            "dashboards.widget_catalog_editor",
            "widget_key",
            &w.widget_key,
            "Unknown widget",
        );
        "Unknown widget"
    });
    let style = grid_style(&w);
    let key = format!("e-{idx}-{}", w.widget_key);

    let on_remove = move |_| {
        draft.write().widgets.remove(idx);
        dirty.set(true);
    };

    rsx! {
        div { key: "{key}", style: "{style}",
            Card { title: title.to_string(),
                div { class: "grid grid-cols-2 gap-2 text-sm",
                    Input {
                        name: "{key}-col",
                        label: "Col",
                        r#type: "number",
                        min: "1",
                        max: "12",
                        value: "{w.grid_col}",
                        oninput: move |e: FormEvent| {
                            if let Ok(v) = e.value().parse::<u32>() {
                                if let Some(s) = draft.write().widgets.get_mut(idx) {
                                    s.grid_col = v.max(1);
                                }
                                dirty.set(true);
                            }
                        },
                    }
                    Input {
                        name: "{key}-row",
                        label: "Row",
                        r#type: "number",
                        min: "1",
                        value: "{w.grid_row}",
                        oninput: move |e: FormEvent| {
                            if let Ok(v) = e.value().parse::<u32>() {
                                if let Some(s) = draft.write().widgets.get_mut(idx) {
                                    s.grid_row = v.max(1);
                                }
                                dirty.set(true);
                            }
                        },
                    }
                    Input {
                        name: "{key}-w",
                        label: "Width",
                        r#type: "number",
                        min: "1",
                        max: "12",
                        value: "{w.grid_col_span}",
                        oninput: move |e: FormEvent| {
                            if let Ok(v) = e.value().parse::<u32>() {
                                if let Some(s) = draft.write().widgets.get_mut(idx) {
                                    s.grid_col_span = v.clamp(1, 12);
                                }
                                dirty.set(true);
                            }
                        },
                    }
                    Input {
                        name: "{key}-h",
                        label: "Height",
                        r#type: "number",
                        min: "1",
                        value: "{w.grid_row_span}",
                        oninput: move |e: FormEvent| {
                            if let Ok(v) = e.value().parse::<u32>() {
                                if let Some(s) = draft.write().widgets.get_mut(idx) {
                                    s.grid_row_span = v.max(1);
                                }
                                dirty.set(true);
                            }
                        },
                    }
                }
                div { class: "flex justify-end mt-3",
                    Button { variant: ButtonVariant::Danger, onclick: on_remove, "Remove" }
                }
            }
        }
    }
}

fn render_widget_body(key: &str) -> Element {
    match key {
        "tickets_by_status" => rsx! { WidgetTicketsByStatus {} },
        "time_this_week" => rsx! { WidgetTimeThisWeek {} },
        "sla_at_risk" => rsx! { WidgetSlaAtRisk {} },
        "open_invoices" => rsx! { WidgetOpenInvoices {} },
        "recent_audit_log" => rsx! { WidgetRecentAuditLog {} },
        _ => rsx! {
            p { class: "text-sm text-muted italic", "Unknown widget key." }
        },
    }
}

// SPEC-14.4.24: col/row floor at 1, col_span clamps to the 12-column grid,
// row_span has no upper bound.
fn grid_style(w: &WidgetSpec) -> String {
    let col_start = w.grid_col.max(1);
    let row_start = w.grid_row.max(1);
    let col_span = w.grid_col_span.clamp(1, 12);
    let row_span = w.grid_row_span.max(1);
    format!("grid-column: {col_start} / span {col_span}; grid-row: {row_start} / span {row_span};")
}

// ---------------------------------------------------------------------------
// Per-widget components. Each hits one tiny existing endpoint through
// `use_remote_resource` so a request in flight, a failed fetch,
// and a genuinely empty result render as three distinct states instead of
// the identical zero a bare `use_resource` + `.ok().unwrap_or_default()`
// produced for all three.
// ---------------------------------------------------------------------------

/// Shimmer placeholder shown while a widget's fetch is in flight. Sized to a
/// tile's body rather than a full page, unlike `CardGridSkeleton` /
/// `DetailSkeleton`.
fn widget_loading() -> Element {
    rsx! {
        div { class: "space-y-2",
            div { class: "h-4 w-2/3 bg-surface-2 rounded animate-pulse" }
            div { class: "h-4 w-1/2 bg-surface-2 rounded animate-pulse" }
        }
    }
}

/// Inline failure shown when a widget's fetch could not load because the
/// server is unreachable. Scoped to the one tile so a slow/down endpoint
/// does not blank the whole grid (see the issue's "one shared loading
/// state" alternative, rejected for the same reason).
fn widget_failed() -> Element {
    rsx! {
        p { class: "text-sm text-red-700 dark:text-red-400", "Couldn't load this widget." }
    }
}

// SPEC-14.4.29: loading, unavailable, and empty render as three distinct
// states; SPEC-14.4.30: backed by the shared dashboard-report aggregate.
#[component]
fn WidgetTicketsByStatus() -> Element {
    let report = crate::hooks::use_dashboard_report();
    if report.is_loading() {
        return widget_loading();
    }
    if report.is_unavailable() {
        return widget_failed();
    }
    let r = report.value_or_default();
    if r.open_by_priority.is_empty() {
        return rsx! { p { class: "text-sm text-muted italic", "No open tickets." } };
    }
    rsx! {
        ul { class: "text-sm space-y-1",
            for b in r.open_by_priority.iter() {
                li { class: "flex justify-between",
                    span { class: "text-muted", "{b.label}" }
                    span { class: "font-medium", "{b.count}" }
                }
            }
        }
    }
}

#[component]
fn WidgetTimeThisWeek() -> Element {
    // One request to `/time-entries/summary?date_from=<monday>` for
    // the sum the tile prints, rather than paging the whole week's rows and
    // adding them client-side. The old paginating loop could issue up to 100
    // round trips to answer "one number"; the paging recurrence guard (below
    // in the test module) is kept but keyed on the summary endpoint. Named
    // without the symbol the guard greps for so the test's substring check
    // does not trip on the historical reference.
    // SPEC-14.4.30: backed by the server-side summary aggregate, not a
    // client-side paging loop.
    let summary = crate::hooks::use_remote_resource(|| async {
        let week_start = monday_of_week(Utc::now().date_naive());
        crate::hooks::fetch::api::get_authed::<TimeEntrySummaryLite>(&format!(
            "/time-entries/summary?date_from={week_start}"
        ))
        .await
    });
    if summary.is_loading() {
        return widget_loading();
    }
    if summary.is_unavailable() {
        return widget_failed();
    }
    let minutes = summary.value_or_default().minutes;
    let hours = format!("{:.1}", minutes as f64 / 60.0);
    rsx! {
        StatCard {
            label: "Time this week",
            value: "{hours} h",
            caption: "Logged since Monday.",
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
struct TimeEntrySummaryLite {
    #[serde(default)]
    minutes: i64,
}

#[component]
fn WidgetSlaAtRisk() -> Element {
    let report = crate::hooks::use_dashboard_report();
    if report.is_loading() {
        return widget_loading();
    }
    if report.is_unavailable() {
        return widget_failed();
    }
    let r = report.value_or_default();
    rsx! {
        div { class: "flex justify-between text-sm",
            span { class: "text-yellow-700 dark:text-yellow-300", "At risk" }
            span { class: "font-medium", "{r.sla_warnings}" }
        }
        div { class: "flex justify-between text-sm mt-1",
            span { class: "text-red-700 dark:text-red-400", "Breached" }
            span { class: "font-medium", "{r.sla_breached}" }
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
struct InvoiceSummaryLite {
    #[serde(default)]
    count: i64,
    #[serde(default)]
    total: rust_decimal::Decimal,
}

#[component]
fn WidgetOpenInvoices() -> Element {
    // One request to
    // `/invoices/summary?status=sent` returns the count and the summed balance
    // directly, so the widget no longer pages the whole filtered collection to
    // derive the two numbers it prints. The paging recurrence guard below
    // is kept but keyed on the summary endpoint.
    // SPEC-14.4.30: backed by the server-side summary aggregate.
    let summary = crate::hooks::use_remote_resource(|| async {
        crate::hooks::fetch::api::get_authed::<InvoiceSummaryLite>("/invoices/summary?status=sent")
            .await
    });
    if summary.is_loading() {
        return widget_loading();
    }
    if summary.is_unavailable() {
        return widget_failed();
    }
    let s = summary.value_or_default();
    let count = s.count;
    let total = s.total;
    rsx! {
        StatCard {
            label: "Open invoices",
            value: "{count}",
            caption: "Outstanding invoices, total {total}.",
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
struct AuditEntryLite {
    #[serde(default)]
    action: String,
    #[serde(default)]
    entity_type: String,
    occurred_at: chrono::DateTime<Utc>,
}

#[component]
fn WidgetRecentAuditLog() -> Element {
    // Resolve once for the whole row list, not once per row.
    let tz = crate::utils::datetime::user_timezone();
    let pref = crate::utils::datetime::user_format_pref();
    // SPEC-14.4.30: fixed first-page, 5-row request.
    let entries = crate::hooks::use_remote_resource(|| async {
        crate::hooks::fetch::api::get_authed::<Paginated<AuditEntryLite>>(
            "/audit-log?page=1&per_page=5",
        )
        .await
        .map(|p| p.data)
    });
    if entries.is_loading() {
        return widget_loading();
    }
    if entries.is_unavailable() {
        return widget_failed();
    }
    let rows = entries.value_or_default();
    if rows.is_empty() {
        return rsx! { p { class: "text-sm text-muted italic", "No audit events yet." } };
    }
    rsx! {
        Table {
            TableHead {
                TableRow {
                    TableHeader { "When" }
                    TableHeader { "Action" }
                    TableHeader { "Entity" }
                }
            }
            TableBody {
                for e in rows.iter() {
                    {
                        let when = crate::utils::datetime::fmt_user_dt_in(
                            e.occurred_at,
                            pref.as_deref(),
                            tz,
                            Some("%m/%d %H:%M"),
                        );
                        let when_iso = e.occurred_at.to_rfc3339();
                        rsx! {
                            TableRow {
                                TableCell { class: "text-muted", time { datetime: "{when_iso}", "{when}" } }
                                TableCell { "{e.action}" }
                                TableCell { "{e.entity_type}" }
                            }
                        }
                    }
                }
            }
        }
    }
}

fn monday_of_week(date: chrono::NaiveDate) -> chrono::NaiveDate {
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

#[cfg(not(target_arch = "wasm32"))]
#[cfg(test)]
mod readonly_gate_tests {
    use super::{render_saved_dashboard_body, SavedDashboardRow};
    use dioxus::prelude::*;
    use uuid::Uuid;

    // A non-empty layout, so `render_grid`'s own "Click 'Edit layout' to add
    // some." empty-state copy (shown in BOTH branches) can never be mistaken
    // for the editor toggle button the assertions below look for.
    fn sample_row() -> SavedDashboardRow {
        SavedDashboardRow {
            id: Uuid::nil(),
            name: "Ops".to_string(),
            layout: serde_json::json!({
                "widgets": [
                    { "widget_key": "tickets_by_status" },
                ],
            }),
        }
    }

    #[component]
    fn TestBody(can_write: bool, can_mutate: bool) -> Element {
        let version = use_signal(|| 0u32);
        render_saved_dashboard_body(sample_row(), version, can_mutate, can_write)
    }

    fn render(can_write: bool, can_mutate: bool) -> String {
        let mut dom = VirtualDom::new_with_props(
            TestBody,
            TestBodyProps {
                can_write,
                can_mutate,
            },
        );
        dom.rebuild_in_place();
        dioxus_ssr::render(&dom)
    }

    /// Pins the acceptance criterion: a `ReadOnly` session (`can_write` is
    /// false) renders without an "Edit layout" control, via the same
    /// `render_saved_dashboard_body` dispatch `SavedDashboardViewPage` calls.
    #[test]
    fn read_only_session_renders_without_edit_layout_control() {
        let out = render(false, true);
        assert!(
            !out.contains("Edit layout"),
            "a ReadOnly session must not see the editor toggle: {out}"
        );
    }

    /// Companion: a caller who can write still gets the editor toggle, so
    /// the gate above is not just always rendering `render_read_only`.
    #[test]
    fn write_session_still_sees_edit_layout_control() {
        let out = render(true, true);
        assert!(
            out.contains("Edit layout"),
            "a write-capable session must still see the editor toggle: {out}"
        );
    }
}

#[cfg(test)]
mod open_invoices_tests {
    /// This module's own source, minus this test module: the assertion below
    /// names the very call it requires, so scanning the whole file would make
    /// it match itself.
    fn production_src() -> &'static str {
        const SRC: &str = include_str!("dashboards_view.rs");
        SRC.split_once("#[cfg(test)]")
            .map(|(before, _)| before)
            .expect("this file has a test module")
    }

    fn widget_body(name: &str) -> String {
        let after = production_src()
            .split(&format!("fn {name}"))
            .nth(1)
            .unwrap_or_else(|| panic!("{name} is defined in this file"));
        after[..after.find("\nfn ").unwrap_or(after.len())].to_string()
    }

    /// Paging recurrence guard: `WidgetOpenInvoices`
    /// now reads the server-side aggregate at `/invoices/summary` instead of
    /// paging every row to derive the count and sum. The two historic
    /// regressions this guard watches for are both still blocked: a page of
    /// `/invoices` presented as the whole set (the original bug), and a bare
    /// `get_all_authed` loop (which the summary endpoint replaced).
    #[test]
    fn widget_open_invoices_reads_the_summary_endpoint() {
        let body = widget_body("WidgetOpenInvoices");
        assert!(
            body.contains("/invoices/summary"),
            "must read the server-side aggregate, not a page of /invoices: {body}"
        );
        assert!(
            !body.contains("get_all_authed"),
            "the paging loop is what the summary endpoint removes; reintroducing it \
             defeats the summary endpoint: {body}"
        );
        assert!(
            !body.contains("per_page"),
            "a per_page spelling here is a sign a page cap crept back: {body}"
        );
    }

    /// Companion to the open-invoices guard: the time-this-week widget must
    /// also read the server-side aggregate rather than paging the whole week.
    #[test]
    fn widget_time_this_week_reads_the_summary_endpoint() {
        let body = widget_body("WidgetTimeThisWeek");
        assert!(
            body.contains("/time-entries/summary"),
            "must read the server-side aggregate, not a page of /time-entries: {body}"
        );
        assert!(
            !body.contains("get_all_authed"),
            "the paging loop is what the summary endpoint removes: {body}"
        );
    }
}
