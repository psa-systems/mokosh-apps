//! Asset management pages (CMDB), wired to the assets API.
//!
//! SPEC-13.7.1: this file is the implementing site for the asset list,
//! detail, relationships, credentials, configuration-items, audit-log,
//! related-tickets and report-issue endpoint calls cited at their own
//! call sites below.

use std::collections::HashMap;

use dioxus::prelude::*;
use serde::Deserialize;

use crate::components::{
    asset_status_badge, button_class, use_page_title, Badge, BadgeVariant, Button, ButtonSize,
    ButtonVariant, Card, DataTable, ErrorBanner, FilterPill, FilterPillBar, IconSize, Input,
    LinkButton, Modal, PageHeader, PencilIcon, PlusIcon, Popover, PopoverRole, SearchInput, Select,
    SelectOption, Table, TableBody, TableCell, TableEmptyRow, TableHead, TableHeader, TableRow,
    Textarea, TrashIcon,
};
use crate::components::{ChangeHistoryEntry, ChangeLine};
use crate::hooks::dropdown_nav::use_dropdown_nav;
use crate::utils::{FormGuard, Paginated, Rule};
use crate::Route;

/// Both asset screens' existing wording for an asset with no company. Kept as
/// it was: only where the name comes from changed, not the copy.
const NO_COMPANY: &str = "-";

/// The company shown on an asset row or detail panel, from the name the
/// response carried rather than a client-side join.
///
/// Takes the surface so the two screens log distinctly: the list and the
/// detail reach the same unresolved id by different routes, and a log line
/// that cannot say which one it came from sends a reader to the wrong page.
fn asset_company(surface: &str, a: &RemoteAsset) -> crate::utils::unresolved_person::CompanyRef {
    crate::utils::unresolved_person::resolve_company(
        surface,
        a.company_name.as_deref(),
        a.company_id,
    )
}

/// Render an asset's type name from the server-sent
/// field. `None` name with a `Some` id logs an unresolved reference through
/// the shared helper (same shape as the company and user resolutions above);
/// an asset with no type id at all renders as a plain dash and is not logged
/// (not every asset carries a type).
fn asset_type_label(surface: &str, name: Option<&str>, id: Option<uuid::Uuid>) -> String {
    match name.filter(|n| !n.trim().is_empty()) {
        Some(n) => n.to_string(),
        None => match id {
            Some(id) => {
                let _ = crate::utils::unresolved(surface, "asset type", Some(id), "-");
                "-".to_string()
            }
            None => "-".to_string(),
        },
    }
}

/// An asset (`GET /api/v1/assets`).
// SPEC-13.2.1: every optional CMDB field below decodes with
// `#[serde(default)]` so a response omitting one still decodes.
#[derive(Clone, Debug, Deserialize)]
struct RemoteAsset {
    id: uuid::Uuid,
    #[serde(default)]
    name: String,
    #[serde(default)]
    asset_tag: Option<String>,
    #[serde(default)]
    asset_type_id: Option<uuid::Uuid>,
    /// Asset-type display name resolved server-side
    /// in the same query that returns the row, so this page stops joining
    /// against a separately fetched `/asset-types` list to label rows.
    /// `None` only when the server-side JOIN missed; `#[serde(default)]`
    /// keeps the response readable against an older server too.
    #[serde(default)]
    asset_type_name: Option<String>,
    #[serde(default)]
    company_id: Option<uuid::Uuid>,
    // The owning company's name, resolved server-side by a LEFT JOIN in the
    // same query that returns the row. Both asset
    // screens used to join `company_id` against a separately fetched
    // /contacts/companies list instead, so a late or truncated list printed
    // "-" for an asset whose company the response had already named.
    #[serde(default)]
    company_name: Option<String>,
    #[serde(default)]
    status: String,
    #[serde(default)]
    manufacturer: Option<String>,
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    serial_number: Option<String>,
    #[serde(default)]
    warranty_expiry: Option<String>,
    #[serde(default)]
    purchase_date: Option<String>,
    // CMDB expansion fields. Each `#[serde(default)]` so an
    // older server that doesn't ship the column still deserialises
    // (the server-side migration adds them as nullable). The bare
    // `assigned_user_id` UUID is kept on the wire shape but the UI
    // only reads `assigned_user_name`; `#[allow(dead_code)]` documents
    // it as preserved-for-roundtripping rather than dropped.
    #[serde(default)]
    #[allow(dead_code)]
    assigned_user_id: Option<uuid::Uuid>,
    #[serde(default)]
    assigned_user_name: Option<String>,
    // An asset can alternatively be issued to a contact of
    // its company. Server (PR #1077) resolves both ids and names via
    // tenant-scoped LEFT JOINs; a row with neither reads as unassigned.
    #[serde(default)]
    #[allow(dead_code)]
    contact_id: Option<uuid::Uuid>,
    #[serde(default)]
    contact_name: Option<String>,
    #[serde(default)]
    ip_address: Option<String>,
    #[serde(default)]
    hostname: Option<String>,
    #[serde(default)]
    mac_address: Option<String>,
    #[serde(default)]
    installed_date: Option<String>,
    #[serde(default)]
    department: Option<String>,
    #[serde(default)]
    in_transit_ticket_id: Option<uuid::Uuid>,
    // per-CI lifecycle position (planned /
    // in_service / retired, or a tenant-coined value). Free-text so
    // a tenant can coin a stage; `None` renders as "Unknown".
    #[serde(default)]
    itil_lifecycle_stage: Option<String>,
    #[serde(default)]
    created_at: Option<String>,
    #[serde(default)]
    updated_at: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
struct CompanyOpt {
    id: uuid::Uuid,
    #[serde(default)]
    name: String,
}

/// Minimal contact shape for the "Issued to a contact" picker
/// in the asset edit modal. The server's `/contacts?company_id=<id>` endpoint
/// returns a richer `ContactResponse`; this reads only the three fields the
/// picker needs so an older server that drops optional fields still decodes.
#[derive(Clone, Debug, PartialEq, Deserialize)]
struct ContactOpt {
    id: uuid::Uuid,
    #[serde(default)]
    first_name: String,
    #[serde(default)]
    last_name: String,
}

impl ContactOpt {
    fn display(&self) -> String {
        let full = format!("{} {}", self.first_name, self.last_name)
            .trim()
            .to_string();
        if full.is_empty() {
            self.id.to_string()
        } else {
            full
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
struct RemoteRelationship {
    // The relationship row's own id, needed to address it for
    // `DELETE /asset-relationships/{id}` from the Remove control. Optional so a
    // response that omits it simply renders without a Remove button rather than
    // failing to deserialize the whole list.
    #[serde(default)]
    id: Option<uuid::Uuid>,
    #[serde(default)]
    child_asset_id: Option<uuid::Uuid>,
    #[serde(default)]
    relationship_type: String,
}

/// Secret-free credential summary (`GET /assets/:id/credentials`).
#[derive(Clone, Debug, Deserialize)]
struct CredSummary {
    id: uuid::Uuid,
    #[serde(default)]
    name: String,
    #[serde(default)]
    credential_type: String,
    #[serde(default)]
    url: Option<String>,
}

/// Decrypted credential from the audited reveal (`GET /credentials/:id`).
#[derive(Clone, Debug, Deserialize)]
struct RevealedCred {
    #[serde(default)]
    username: String,
    #[serde(default)]
    password: String,
    #[serde(default)]
    notes: Option<String>,
}

/// Secret-free configuration-item summary.
#[derive(Clone, Debug, Deserialize)]
struct ConfigSummary {
    id: uuid::Uuid,
    #[serde(default)]
    name: String,
    #[serde(default)]
    category: Option<String>,
}

/// Decrypted configuration item from the audited reveal.
#[derive(Clone, Debug, Deserialize)]
struct RevealedConfig {
    #[serde(default)]
    value: String,
}

#[derive(Clone, Debug, Deserialize)]
struct AuditEntry {
    #[serde(default)]
    action: String,
    #[serde(default)]
    performed_at: Option<String>,
    #[serde(default)]
    performed_by_id: Option<uuid::Uuid>,
    /// The actor's display name, sent alongside `performed_by_id`
    /// so the client no longer needs the roster to print it.
    #[serde(default)]
    performed_by_name: Option<String>,
    #[serde(default)]
    changes: Option<serde_json::Value>,
}

/// Render-side state for the asset Change History panel. Lets
/// the panel distinguish "still loading", "loaded, no entries", and
/// "fetch failed" - previously every fetch outcome collapsed into a
/// silent empty list that rendered "No history yet" even on permission
/// or network failures.
// SPEC-13.5.2: independently tracks Loading, Ready and Failed rather than
// collapsing a failure into an empty history.
#[derive(Clone, Debug)]
enum AuditPanelState {
    Loading,
    Ready(Vec<AuditEntry>),
    Failed(String),
}

/// User option for resolving audit actor ids to display names (`/auth/users`).
/// The shared roster row, not a page-local fetch shape.
type UserOpt = crate::hooks::UserRow;

/// Shallow ticket row for the "Related Tickets" section on the
/// asset detail page. Hits `GET /tickets?asset_id=<id>` and renders the
/// few fields a technician needs to recognise a ticket without leaving
/// the asset view: number, title, status, priority.
#[derive(Clone, Debug, Deserialize)]
struct RelatedTicket {
    id: uuid::Uuid,
    #[serde(default)]
    ticket_number: String,
    #[serde(default)]
    title: String,
    status: RelatedTicketStatus,
    priority: RelatedTicketPriority,
}

#[derive(Clone, Debug, Deserialize)]
struct RelatedTicketStatus {
    #[serde(default)]
    name: String,
}

#[derive(Clone, Debug, Deserialize)]
struct RelatedTicketPriority {
    #[serde(default)]
    name: String,
}

/// The before/after value of one changed column. `update_asset`
/// stores these as an array in the audit row's `changes` column.
#[derive(Clone, Debug, Deserialize)]
struct FieldChange {
    #[serde(default)]
    field: String,
    #[serde(default)]
    old: Option<serde_json::Value>,
    #[serde(default)]
    new: Option<serde_json::Value>,
}

/// "Feb 28, 2025 3:45 PM" from an ISO datetime; falls back to the date-only
/// formatter, then the raw string. Used for audit timestamps.
/// Honours the per-user format pref when set.
/// Takes `pref`/`tz` explicitly so the detail page resolves the
/// user's timezone once per render pass instead of once per audit entry.
fn fmt_datetime(s: &Option<String>, pref: Option<&str>, tz: chrono_tz::Tz) -> String {
    match s {
        Some(ts) => chrono::DateTime::parse_from_rfc3339(ts)
            .map(|dt| {
                let utc = dt.with_timezone(&chrono::Utc);
                crate::utils::datetime::fmt_user_dt_in(utc, pref, tz, Some("%b %-d, %Y %-I:%M %p"))
            })
            .unwrap_or_else(|_| fmt_date(s)),
        None => "-".to_string(),
    }
}

/// The headline for one asset audit entry.
///
/// An asset's `changes` is an object `{event: ...}` for a reveal operation and
/// an array of `{field, old, new}` for an edit, so the event name is
/// what this page has in place of the changed-column list the other panes use.
fn audit_headline(e: &AuditEntry) -> String {
    let label = crate::modules::audit::action_label(&e.action);
    let event = e
        .changes
        .as_ref()
        .and_then(|c| c.get("event"))
        .and_then(|v| v.as_str())
        .unwrap_or("");
    if event.is_empty() {
        label
    } else {
        format!("{label}: {event}")
    }
}

/// The renderable before/after lines for one asset audit entry. An entry whose
/// `changes` is the reveal-operation object rather than an edit array decodes
/// to nothing, which renders no detail and no toggle.
fn change_lines(e: &AuditEntry) -> Vec<ChangeLine> {
    e.changes
        .as_ref()
        .and_then(|c| serde_json::from_value::<Vec<FieldChange>>(c.clone()).ok())
        .unwrap_or_default()
        .iter()
        .filter_map(|c| ChangeLine::build(&c.field, &c.old, &c.new))
        .collect()
}

/// Resolve an asset audit entry's actor: the server-sent name,
/// then the roster.
fn audit_actor(users: &[UserOpt], e: &AuditEntry) -> crate::utils::unresolved_person::PersonRef {
    crate::utils::unresolved_person::resolve_person(
        "asset_audit",
        e.performed_by_name.as_deref(),
        &e.performed_by_id,
        None,
        users,
    )
}

/// `""` to `None`, otherwise `Some(trimmed)`. Lets an edit form send `null`
/// for a cleared optional field instead of an empty string.
fn opt_str(s: &str) -> Option<String> {
    let t = s.trim();
    if t.is_empty() {
        None
    } else {
        Some(t.to_string())
    }
}

/// "Feb 28, 2025" from an ISO date string; "-" when absent.
fn fmt_date(s: &Option<String>) -> String {
    match s {
        Some(d) => chrono::NaiveDate::parse_from_str(d, "%Y-%m-%d")
            .map(|nd| nd.format("%b %-d, %Y").to_string())
            .unwrap_or_else(|_| d.clone()),
        None => "-".to_string(),
    }
}

/// The four bucket states the asset-detail Warranty row keys
/// its "Needs refresh" badge on.
#[derive(Clone, Copy, PartialEq, Eq)]
enum WarrantyRefreshStatus {
    /// The warranty date is unset or unparseable.
    Unknown,
    /// More than `WARRANTY_REFRESH_THRESHOLD_DAYS` until expiry.
    Healthy,
    /// Within `WARRANTY_REFRESH_THRESHOLD_DAYS` of expiry.
    ExpiringSoon,
    /// Warranty date is in the past.
    Expired,
}

const WARRANTY_REFRESH_THRESHOLD_DAYS: i64 = 30;

/// Rows per page on the asset list, sent to the server rather than
/// applied to what came back.
// SPEC-13.3.1: the asset list fetch requests 25 rows per page.
const PER_PAGE: usize = 25;

/// Compute the refresh-status bucket from a server-formatted (`YYYY-MM-DD`)
/// warranty date string compared to today (in the user's timezone, via
/// `user_today`). Pure read-only - the field's not mutated, the cue is
/// derived at render time, no scheduled job needed.
fn warranty_refresh_status(s: &Option<String>) -> WarrantyRefreshStatus {
    let Some(raw) = s else {
        return WarrantyRefreshStatus::Unknown;
    };
    let Ok(date) = chrono::NaiveDate::parse_from_str(raw, "%Y-%m-%d") else {
        return WarrantyRefreshStatus::Unknown;
    };
    let today = crate::utils::datetime::user_today();
    let days_until = (date - today).num_days();
    if days_until < 0 {
        WarrantyRefreshStatus::Expired
    } else if days_until <= WARRANTY_REFRESH_THRESHOLD_DAYS {
        WarrantyRefreshStatus::ExpiringSoon
    } else {
        WarrantyRefreshStatus::Healthy
    }
}

/// Phase 1 asset-search DSL (MAPPS-xxxx MR2).
///
/// Splits the typed search string into a free-text remainder + zero or
/// more [`FilterPill`]s the server receives as structured filters. The
/// visible input keeps the user's full text (so an operator's typing
/// is never surprising); the fetch strips recognised tokens from `q`
/// and promotes them to `filters` so pg_trgm matches the actual words
/// and the structured facet does the equality / tag / within work.
///
/// Recognised shapes (plan doc docs/mokosh-assets/02-search-redesign.md):
/// - `status:active` -> status eq active
/// - `tag:kiosk` -> tags contains_tag kiosk
/// - `warranty:30` -> warranty_expiry within {days: 30}
/// - `eol:expired` -> end_of_life before today
/// - `dept:Sales` or `department:Sales` -> department eq Sales
/// - `manuf:dell` / `make:dell` -> manufacturer eq dell
/// - `model:latitude` -> model eq latitude
///
/// Anything the parser does not recognise stays as free text. Company /
/// assigned-user DSL tokens need a resolver round trip (name -> uuid)
/// and are deliberately deferred to the facet-popover MR; the dropdowns
/// already cover the common company case.
/// Companies-aware variant. The host passes the already-fetched company
/// list so the parser can resolve `company:"Main Street Dental"` to the
/// `company` pill the structured search expects (uuid value). A name
/// that does not resolve falls back to free text, matching the handling
/// of unknown keys so the fetch still returns something sensible rather
/// than a silent empty; the typed value is also returned in
/// `unresolved_companies` so the page can surface a quiet "no company
/// named <x>" hint next to the search box.
// SPEC-13.2.2: parses the `status:`, `tag:`, `warranty:<days>`, `eol:expired`,
// `dept:`/`department:`, `manuf:`/`make:`/`manufacturer:`, `model:` and
// `company:"<name>"` tokens; an unrecognised key or unparseable value falls
// through to free text below rather than rejecting the query.
fn parse_asset_dsl_with_companies(
    input: &str,
    companies: &[(String, uuid::Uuid)],
) -> (String, Vec<FilterPill>, Vec<String>) {
    let mut free = Vec::<String>::new();
    let mut pills = Vec::<FilterPill>::new();
    let mut unresolved_companies = Vec::<String>::new();
    let tokens = tokenise_dsl(input);
    for raw in tokens {
        let (key, value) = match raw.split_once(':') {
            Some((k, v)) if !v.is_empty() => (k.to_ascii_lowercase(), v.to_string()),
            _ => {
                free.push(raw);
                continue;
            }
        };
        let mut recognised_key = true;
        let pill: Option<FilterPill> = match key.as_str() {
            "status" => Some(FilterPill::eq(
                "status",
                format!("Status: {}", humanise(&value)),
                serde_json::Value::String(value.clone()),
            )),
            "tag" => Some(FilterPill {
                field: "tags".to_string(),
                op: "contains_tag".to_string(),
                values: vec![serde_json::Value::String(value.clone())],
                label: format!("Tag: {value}"),
            }),
            "warranty" => value.parse::<i64>().ok().map(|days| FilterPill {
                field: "warranty_expiry".to_string(),
                op: "within".to_string(),
                values: vec![serde_json::json!({"days": days})],
                label: format!("Warranty <= {days}d"),
            }),
            "eol" if value.eq_ignore_ascii_case("expired") => Some(FilterPill {
                field: "end_of_life".to_string(),
                op: "before".to_string(),
                values: vec![serde_json::Value::String("NOW".to_string())],
                label: "End of life passed".to_string(),
            }),
            "dept" | "department" => Some(FilterPill::eq(
                "department",
                format!("Dept: {value}"),
                serde_json::Value::String(value.clone()),
            )),
            "manuf" | "make" | "manufacturer" => Some(FilterPill::eq(
                "manufacturer",
                format!("Make: {value}"),
                serde_json::Value::String(value.clone()),
            )),
            "model" => Some(FilterPill::eq(
                "model",
                format!("Model: {value}"),
                serde_json::Value::String(value.clone()),
            )),
            "company" => {
                // Strip surrounding quotes so `company:"Main Street Dental"`
                // and `company:MainStreet` both work. Match case-insensitively.
                let typed = strip_quotes(&value).to_string();
                let needle = typed.to_ascii_lowercase();
                let resolved = companies
                    .iter()
                    .find(|(name, _)| name.to_ascii_lowercase() == needle)
                    .map(|(name, id)| {
                        FilterPill::eq(
                            "company",
                            format!("Co: {name}"),
                            serde_json::Value::String(id.to_string()),
                        )
                    });
                if resolved.is_none() && !typed.is_empty() {
                    unresolved_companies.push(typed);
                }
                resolved
            }
            _ => {
                recognised_key = false;
                None
            }
        };
        match pill {
            Some(p) => pills.push(p),
            None => {
                // Un-recognised key, OR recognised key with an un-usable
                // value (e.g. `warranty:soon`, or `company:"<unknown>"`):
                // keep the token as free text so pg_trgm can still see it.
                let _ = recognised_key;
                free.push(raw);
            }
        }
    }
    (free.join(" "), pills, unresolved_companies)
}

/// Split the input on whitespace, but keep quoted substrings together so
/// `company:"Main Street Dental"` is one token, not three.
fn tokenise_dsl(input: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_quotes = false;
    for ch in input.chars() {
        match ch {
            '"' => {
                in_quotes = !in_quotes;
                cur.push(ch);
            }
            c if c.is_whitespace() && !in_quotes => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
            }
            _ => cur.push(ch),
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

fn strip_quotes(s: &str) -> &str {
    let trimmed = s.trim();
    trimmed
        .strip_prefix('"')
        .and_then(|t| t.strip_suffix('"'))
        .unwrap_or(trimmed)
}

/// Builds the legacy GET `/assets` fallback path from the page's current
/// paging state, the URL-derived `company_id` (set when the operator
/// arrived via a company's "View All assets" link), the active filter
/// pills, and the free-text search remainder. Server-side `AssetFilter`
/// accepts company_id, asset_type_id, site_id,
/// assigned_user_id, status, department, manufacturer, model, tag,
/// warranty_within_days, end_of_life_before, q. Each SPA pill field + op
/// lowers to the matching query param here. An unknown field or op still
/// logs at debug so a future SPA-only pill the server has not caught up
/// to becomes visible.
///
/// An explicit `("company", "eq")` pill takes precedence over the
/// URL-derived `company_id`: if both are present, only the pill's value
/// is appended, so the request never carries two `company_id` params.
fn build_legacy_assets_path(
    current_page: usize,
    url_company_id: Option<String>,
    filters: &[FilterPill],
    q: &str,
) -> String {
    let mut path = format!("/assets?page={current_page}&per_page={PER_PAGE}");
    let has_company_pill = filters.iter().any(|p| p.field == "company" && p.op == "eq");
    if !has_company_pill {
        if let Some(company_id) = url_company_id {
            path.push_str(&format!("&company_id={company_id}"));
        }
    }
    for p in filters {
        let first_str = p.values.first().and_then(|v| v.as_str());
        let encoded_first = first_str.map(crate::utils::url::encode_uri_component);
        match (p.field.as_str(), p.op.as_str()) {
            ("status", "eq") => {
                if let Some(e) = &encoded_first {
                    path.push_str(&format!("&status={e}"));
                }
            }
            ("asset_type", "eq") => {
                if let Some(e) = &encoded_first {
                    path.push_str(&format!("&asset_type_id={e}"));
                }
            }
            ("company", "eq") => {
                if let Some(e) = &encoded_first {
                    path.push_str(&format!("&company_id={e}"));
                }
            }
            ("site", "eq") => {
                if let Some(e) = &encoded_first {
                    path.push_str(&format!("&site_id={e}"));
                }
            }
            ("assigned_user", "eq") => {
                if let Some(e) = &encoded_first {
                    path.push_str(&format!("&assigned_user_id={e}"));
                }
            }
            ("department", "eq") => {
                if let Some(e) = &encoded_first {
                    path.push_str(&format!("&department={e}"));
                }
            }
            ("manufacturer", "eq") => {
                if let Some(e) = &encoded_first {
                    path.push_str(&format!("&manufacturer={e}"));
                }
            }
            ("model", "eq") => {
                if let Some(e) = &encoded_first {
                    path.push_str(&format!("&model={e}"));
                }
            }
            ("tags", "contains_tag") => {
                if let Some(e) = &encoded_first {
                    path.push_str(&format!("&tag={e}"));
                }
            }
            ("warranty_expiry", "within") => {
                // Shape: values[0] = { "days": N }.
                if let Some(days) = p
                    .values
                    .first()
                    .and_then(|v| v.get("days"))
                    .and_then(|v| v.as_i64())
                {
                    path.push_str(&format!("&warranty_within_days={days}"));
                }
            }
            ("end_of_life", "before") => {
                // The SPA ships `"NOW"` as a sentinel for "today"
                // so the chip label stays stable; the server wants
                // a concrete date. Resolve to the operator's local
                // date before serialising.
                let v = first_str.unwrap_or_default();
                let resolved = if v.eq_ignore_ascii_case("NOW") {
                    chrono::Local::now().date_naive().to_string()
                } else {
                    v.to_string()
                };
                let encoded = crate::utils::url::encode_uri_component(&resolved);
                path.push_str(&format!("&end_of_life_before={encoded}"));
            }
            (field, op) => {
                tracing::debug!(
                    field,
                    op,
                    "legacy /assets fallback drops unsupported pill; the server contract has not caught up to this (field, op) pair",
                );
            }
        }
    }
    if !q.is_empty() {
        path.push_str(&format!(
            "&q={}",
            crate::utils::url::encode_uri_component(q)
        ));
    }
    path
}

fn humanise(v: &str) -> String {
    v.replace('_', " ")
        .split_whitespace()
        .map(|w| {
            let mut c = w.chars();
            match c.next() {
                None => String::new(),
                Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Facet counts the sidebar renders (one key per `AssetFacetsResponse` row).
#[derive(Clone, Debug, Default, PartialEq, serde::Deserialize)]
struct AssetFacetsResponseWire {
    #[serde(default)]
    status: Vec<FacetValueCountWire>,
    #[serde(default)]
    asset_type: Vec<FacetValueCountWire>,
    #[serde(default)]
    company: Vec<FacetValueCountWire>,
    #[serde(default)]
    department: Vec<FacetValueCountWire>,
    #[serde(default)]
    manufacturer: Vec<FacetValueCountWire>,
    #[serde(default)]
    warranty_expiring_in_30_days: i64,
    #[serde(default)]
    end_of_life_passed: i64,
}

#[derive(Clone, Debug, PartialEq, serde::Deserialize)]
struct FacetValueCountWire {
    value: serde_json::Value,
    #[serde(default)]
    label: Option<String>,
    count: i64,
}

/// Operator-persisted column visibility. Default is
/// every column visible; a stored row keyed with the new "v1" suffix so
/// a future column add (or rename) does not read an older bitmap as its
/// own. The key is deliberately per-tenant-blind: operators who switch
/// tenants keep their column layout, since it is a layout preference,
/// not a tenant decision.
// SPEC-13.3.3: persists under this key, independent of the active tenant,
// defaulting to every optional column visible.
const COLUMN_PREFS_KEY: &str = "mokosh:assets:columns:v1";

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum AssetColumn {
    Type,
    Company,
    SerialTag,
    Status,
}

impl AssetColumn {
    const ALL: &'static [AssetColumn] = &[
        AssetColumn::Type,
        AssetColumn::Company,
        AssetColumn::SerialTag,
        AssetColumn::Status,
    ];
    fn tag(self) -> &'static str {
        match self {
            AssetColumn::Type => "type",
            AssetColumn::Company => "company",
            AssetColumn::SerialTag => "serial",
            AssetColumn::Status => "status",
        }
    }
    fn label(self) -> &'static str {
        match self {
            AssetColumn::Type => "Type",
            AssetColumn::Company => "Company",
            AssetColumn::SerialTag => "Serial / Tag",
            AssetColumn::Status => "Status",
        }
    }
    fn from_tag(t: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|c| c.tag() == t)
    }
}

fn load_column_visibility() -> std::collections::HashSet<AssetColumn> {
    let stored = crate::platform::prefs::get(COLUMN_PREFS_KEY).unwrap_or_default();
    if stored.is_empty() {
        return AssetColumn::ALL.iter().copied().collect();
    }
    stored
        .split(',')
        .filter_map(AssetColumn::from_tag)
        .collect()
}

fn save_column_visibility(set: &std::collections::HashSet<AssetColumn>) {
    let tags: Vec<&str> = AssetColumn::ALL
        .iter()
        .filter(|c| set.contains(c))
        .map(|c| c.tag())
        .collect();
    crate::platform::prefs::set(COLUMN_PREFS_KEY, &tags.join(","));
}

#[derive(Props, Clone, PartialEq)]
struct FacetCountChipRowProps {
    facets: AssetFacetsResponseWire,
    companies: Vec<CompanyOpt>,
    types: Vec<crate::hooks::asset_types::AssetTypeRow>,
    onadd: EventHandler<FilterPill>,
}

/// Compact chip row showing the top three values per facet beside their
/// counts. Clicking a chip adds that `FilterPill`; the page replaces
/// any existing pill with the same `field`.
#[component]
fn FacetCountChipRow(props: FacetCountChipRowProps) -> Element {
    let FacetCountChipRowProps {
        facets,
        companies,
        types,
        onadd,
    } = props;
    let top = |xs: &[FacetValueCountWire]| xs.iter().take(3).cloned().collect::<Vec<_>>();
    let status = top(&facets.status);
    let type_counts = top(&facets.asset_type);
    let company_counts = top(&facets.company);
    let dept = top(&facets.department);
    let manuf = top(&facets.manufacturer);
    let warranty = facets.warranty_expiring_in_30_days;
    let eol = facets.end_of_life_passed;
    rsx! {
        {
            status.into_iter().map(|v| {
                let value_str = v.value.as_str().map(String::from).unwrap_or_default();
                let display = v.label.clone().unwrap_or_else(|| humanise(&value_str));

                rsx! {
                    FacetCountChip {
                        key: "status-{value_str}",
                        label: format!("Status: {display}  {}", v.count),
                        onclick: move |_| onadd.call(FilterPill::eq(
                            "status",
                            format!("Status: {display}"),
                            serde_json::Value::String(value_str.clone()),
                        )),
                    }
                }
            })
        }
        {
            type_counts.into_iter().map(|v| {
                let value_str = v.value.as_str().map(String::from).unwrap_or_default();
                let display = v.label.clone().or_else(|| {
                    types.iter()
                        .find(|t| t.id.to_string() == value_str)
                        .map(|t| t.name.clone())
                }).unwrap_or_else(|| value_str.clone());

                rsx! {
                    FacetCountChip {
                        key: "type-{value_str}",
                        label: format!("Type: {display}  {}", v.count),
                        onclick: move |_| onadd.call(FilterPill::eq(
                            "asset_type",
                            format!("Type: {display}"),
                            serde_json::Value::String(value_str.clone()),
                        )),
                    }
                }
            })
        }
        {
            company_counts.into_iter().map(|v| {
                let value_str = v.value.as_str().map(String::from).unwrap_or_default();
                let display = v.label.clone().or_else(|| {
                    companies.iter()
                        .find(|c| c.id.to_string() == value_str)
                        .map(|c| c.name.clone())
                }).unwrap_or_else(|| value_str.clone());

                rsx! {
                    FacetCountChip {
                        key: "company-{value_str}",
                        label: format!("Co: {display}  {}", v.count),
                        onclick: move |_| onadd.call(FilterPill::eq(
                            "company",
                            format!("Co: {display}"),
                            serde_json::Value::String(value_str.clone()),
                        )),
                    }
                }
            })
        }
        {
            dept.into_iter().map(|v| {
                let value_str = v.value.as_str().map(String::from).unwrap_or_default();
                let display = v.label.clone().unwrap_or_else(|| value_str.clone());

                rsx! {
                    FacetCountChip {
                        key: "dept-{value_str}",
                        label: format!("Dept: {display}  {}", v.count),
                        onclick: move |_| onadd.call(FilterPill::eq(
                            "department",
                            format!("Dept: {display}"),
                            serde_json::Value::String(value_str.clone()),
                        )),
                    }
                }
            })
        }
        {
            manuf.into_iter().map(|v| {
                let value_str = v.value.as_str().map(String::from).unwrap_or_default();
                let display = v.label.clone().unwrap_or_else(|| value_str.clone());

                rsx! {
                    FacetCountChip {
                        key: "manuf-{value_str}",
                        label: format!("Make: {display}  {}", v.count),
                        onclick: move |_| onadd.call(FilterPill::eq(
                            "manufacturer",
                            format!("Make: {display}"),
                            serde_json::Value::String(value_str.clone()),
                        )),
                    }
                }
            })
        }
        if warranty > 0 {
            FacetCountChip {
                key: "{warranty}-warranty-30",
                label: format!("Warranty <=30d  {warranty}"),
                onclick: move |_| onadd.call(FilterPill {
                    field: "warranty_expiry".to_string(),
                    op: "within".to_string(),
                    values: vec![serde_json::json!({"days": 30})],
                    label: "Warranty <= 30d".to_string(),
                }),
            }
        }
        if eol > 0 {
            FacetCountChip {
                key: "{eol}-eol-passed",
                label: format!("EOL passed  {eol}"),
                onclick: move |_| onadd.call(FilterPill {
                    field: "end_of_life".to_string(),
                    op: "before".to_string(),
                    values: vec![serde_json::Value::String("NOW".to_string())],
                    label: "End of life passed".to_string(),
                }),
            }
        }
    }
}

#[derive(Props, Clone, PartialEq)]
struct FacetCountChipProps {
    label: String,
    onclick: EventHandler<()>,
}

#[component]
fn FacetCountChip(props: FacetCountChipProps) -> Element {
    rsx! {
        button {
            r#type: "button",
            class: "inline-flex items-center rounded-md border border-line bg-surface px-2 py-1 \
                    text-xs text-content hover:bg-surface-2",
            onclick: move |_| props.onclick.call(()),
            "{props.label}"
        }
    }
}

#[derive(Props, Clone, PartialEq)]
struct ColumnVisibilityPopoverProps {
    visible: std::collections::HashSet<AssetColumn>,
    onchange: EventHandler<std::collections::HashSet<AssetColumn>>,
}

#[component]
fn ColumnVisibilityPopover(props: ColumnVisibilityPopoverProps) -> Element {
    // Disclosure of ordinary checkboxes, not a command menu, so it goes
    // through Popover's menu-less role and gets Escape-to-close from
    // use_dropdown_nav the same way OverflowActions does.
    let mut nav = use_dropdown_nav("column-visibility").menu();
    let row_count = AssetColumn::ALL.len();
    rsx! {
        div { class: "relative inline-block",
            Popover {
                open: nav.is_open(),
                label: "Columns",
                role: PopoverRole::None,
                trigger_class: button_class(ButtonVariant::Secondary, ButtonSize::Medium),
                trigger: rsx! { "Columns" },
                width: "w-48",
                ontoggle: move |_| {
                    if nav.is_open() {
                        nav.close();
                    } else {
                        nav.open();
                    }
                },
                onclose: move |_| nav.close(),
                onkeydown: move |e: KeyboardEvent| {
                    nav.keydown_menu(&e, row_count);
                },
                for col in AssetColumn::ALL.iter().copied() {
                    {
                        let checked = props.visible.contains(&col);
                        let visible = props.visible.clone();
                        let onchange = props.onchange;
                        rsx! {
                            label {
                                key: "col-{col.tag()}",
                                class: "flex items-center gap-2 text-sm px-2 py-1 rounded \
                                        hover:bg-surface-2 cursor-pointer",
                                input {
                                    r#type: "checkbox",
                                    checked,
                                    onchange: move |e: FormEvent| {
                                        let mut next = visible.clone();
                                        if e.checked() {
                                            next.insert(col);
                                        } else {
                                            next.remove(&col);
                                        }
                                        onchange.call(next);
                                    },
                                }
                                "{col.label()}"
                            }
                        }
                    }
                }
            }
        }
    }
}

/// Asset list page
#[component]
pub fn AssetListPage() -> Element {
    // Row-level navigation for the list below.
    let navigator = use_navigator();
    let mut search = use_signal(String::new);
    // `company:"<name>"` DSL tokens whose names did not match
    // any fetched company. Written by the asset-list closure (the facets
    // closure parses the same input but is deliberately read-only here so
    // the two closures cannot drift); rendered as a one-line hint below
    // the search box.
    let mut unresolved_dsl_companies: Signal<Vec<String>> = use_signal(Vec::new);
    // Phase 2 asset inline edit: a row click opens the drawer over the
    // list when `assets:inline_edit` is on; otherwise the pre-phase-2
    // navigation to `AssetDetail` stays in place.
    // SPEC-13.4.5: `assets:inline_edit` gates the drawer, not list/detail read
    // access (see the row-click branch below for the drawer-vs-navigate split).
    let inline_edit_enabled = crate::hooks::capabilities::use_capability("assets:inline_edit");
    let mut open_drawer: Signal<Option<uuid::Uuid>> = use_signal(|| None);
    // Phase 3 asset catalog: "Bulk create" button + signature banner
    // on top of the list, both gated on `use_capability("assets:catalog")`.
    // SPEC-13.1.2, SPEC-13.4.5: `assets:catalog` gates "Bulk create" / the
    // SignatureBanner only, not read access to the list itself.
    let catalog_enabled = crate::hooks::capabilities::use_capability("assets:catalog");
    let mut bulk_catalog_open = use_signal(|| false);
    // Page-scoped bulk selection (built on
    // `use_bulk_selection`). Drives the per-row checkbox, the
    // `SelectAllHeader`, and the `BulkActionsBar` "Bulk edit" verb
    // below; the bar opens a modal whose submit fires N parallel
    // `PUT /assets/{id}` calls.
    let mut selection = crate::components::use_bulk_selection();
    let mut bulk_modal_open = use_signal(|| false);
    let mut bulk_change_status = use_signal(|| false);
    let mut bulk_status = use_signal(|| "active".to_string());
    let mut bulk_change_company = use_signal(|| false);
    let mut bulk_company_id = use_signal(String::new);
    let mut bulk_company_name = use_signal(String::new);
    let mut bulk_submitting = use_signal(|| false);
    let mut bulk_error = use_signal(String::new);
    // Bulk-delete confirmation state for the assets list.
    // Mirrors the Tickets bulk-delete pattern: snapshot
    // the selection at click time so a mid-dialog uncheck cannot
    // smuggle a row past the prompt.
    let mut bulk_delete_confirm = use_signal::<Option<Vec<String>>>(|| None);
    let mut bulk_delete_running = use_signal(|| false);

    // Scope to one company when a context card's "View All" passes
    // `?company_id=<uuid>`.
    // Primary resource. Kept as a hand-rolled `use_resource` (not
    // `use_remote_resource`) because the bulk edit / delete flows call
    // `assets_resource.restart()`. The fetcher keeps `.ok()` (NOT
    // `.unwrap_or_default()`) so a failed load stays distinguishable from an
    // empty list, letting the outage render ContentUnavailable below, and it
    // subscribes to reachability so the list auto-refetches on reconnect.
    let mut page = use_signal(|| 1usize);
    // One page at a time, with the search sent to the server.
    // This used to fetch every asset in the tenant so the browser
    // could filter them, which was correct and unbounded. The search is `q`,
    // which the server matches against serial numbers as well as names - without
    // that, moving the filter here would have silently dropped serial search,
    // and a serial is what an operator pastes in off the hardware.
    //
    // Every reactive input is read INSIDE the closure: Dioxus only re-runs a
    // resource when a signal read within it changes, so a value captured
    // outside would leave the resource serving page 1 for ever.
    // Debounce the search dependency so a burst of keystrokes
    // fires one full-page refetch per pause in typing rather than one per
    // keystroke.
    // SPEC-13.6.1: debounce the free-text search 300ms after the last
    // keystroke before refetching.
    let search_debounced = crate::hooks::use_debounced_signal(search, 300);
    // Phase 1 asset search v2: structured filter pills. The dropdowns
    // below write into this vector; a chip in the bar removes an entry.
    // The fetch below tries POST /assets/search (new, structured) first
    // and falls back to GET /assets?q= on 404 (the server returns 404
    // when the `assets_search_v2` toggle is off).
    let mut pills: Signal<Vec<FilterPill>> = use_signal(Vec::new);
    // Column visibility: load once; writes persist (platform::prefs).
    let mut visible_columns: Signal<std::collections::HashSet<AssetColumn>> =
        use_signal(load_column_visibility);
    // Loaded before the asset list so both the DSL `company:"<name>"`
    // resolver and the fallback's `company_id=` serialisation can read
    // the current set. Read inside each resource closure that depends
    // on it so Dioxus re-runs the fetch when companies land.
    // SPEC-13.5.1: the company-filter fetch logs its own failure (via
    // `list_or_empty`) and renders no banner, degrading to an empty list.
    let companies_resource = use_resource(|| async {
        // SPEC-13.6.3: read inside the async closure.
        let _gen = crate::hooks::fetch::active_tenant_generation();
        crate::hooks::fetch::list_or_empty(
            "asset company filter option",
            crate::hooks::fetch::api::get_all_authed::<CompanyOpt>("/contacts/companies").await,
        )
    });

    // Promote `?company_id=<uuid>` into a visible pill the first time the
    // companies list resolves. The structured `POST /assets/search` ignores
    // query-string fields, so without this the "View All" link from a
    // company's assets card lands on the unfiltered tenant-wide list even
    // though the URL names the company. Seeded once (guarded by
    // `seeded_url_company`) so clicking the pill's X does not instantly
    // re-add it.
    // SPEC-13.1.1: URL-derived company scope rides as a pill.
    let mut seeded_url_company = use_signal(|| false);
    use_effect(move || {
        if *seeded_url_company.read() {
            return;
        }
        let Some(companies) = companies_resource.read_unchecked().clone() else {
            return;
        };
        seeded_url_company.set(true);
        let Some(cid_str) = crate::utils::url::current_query_param("company_id") else {
            return;
        };
        let Ok(cid) = uuid::Uuid::parse_str(&cid_str) else {
            return;
        };
        if pills.read().iter().any(|p| p.field == "company_id") {
            return;
        }
        let label = companies
            .iter()
            .find(|c| c.id == cid)
            .map(|c| c.name.clone())
            .unwrap_or_else(|| cid_str.clone());
        pills
            .write()
            .push(FilterPill::eq("company_id", label, serde_json::json!(cid)));
    });

    // SPEC-13.1.1, SPEC-13.7.1: primary search resource, structured
    // `POST /assets/search` with a legacy `GET /assets` fallback on 404.
    let mut assets_resource = use_resource(move || {
        let typed = search_debounced.read().trim().to_string();
        let current_page = (*page.read()).max(1);
        let manual_pills: Vec<FilterPill> = pills.read().clone();
        let companies_now: Vec<CompanyOpt> = companies_resource
            .read_unchecked()
            .clone()
            .unwrap_or_default();
        let company_lookup: Vec<(String, uuid::Uuid)> = companies_now
            .iter()
            .map(|c| (c.name.clone(), c.id))
            .collect();
        // Phase 1 DSL: strip recognised tokens from the text buffer and
        // promote them to pills. The visible input is unchanged; the
        // fetch sees `q = free_remainder` + `filters = manual + dsl`.
        let (q, dsl_pills, unresolved) = parse_asset_dsl_with_companies(&typed, &company_lookup);
        if *unresolved_dsl_companies.read() != unresolved {
            unresolved_dsl_companies.set(unresolved);
        }
        let mut filters = manual_pills;
        for p in dsl_pills {
            if !filters.iter().any(|m| m.field == p.field && m.op == p.op) {
                filters.push(p);
            }
        }
        async move {
            // SPEC-13.6.3: read inside the async closure so a tenant switch
            // invalidates and reruns this in-flight fetch.
            let _gen = crate::hooks::fetch::active_tenant_generation();
            // SPEC-13.6.4: track reachability so the list auto-refetches on
            // reconnect.
            let _reachable = crate::hooks::use_server_reachable();
            // Try the structured search first. The contact-plane bearer
            // selection stays implicit via `get_authed_any` / `post_authed_typed`.
            let path_new = format!("/assets/search?page={current_page}&per_page={PER_PAGE}");
            let body = serde_json::json!({
                "q": if q.is_empty() { serde_json::Value::Null } else { serde_json::Value::String(q.clone()) },
                "filters": filters.iter().map(|p| serde_json::json!({
                    "field": p.field,
                    "op": p.op,
                    "values": p.values,
                })).collect::<Vec<_>>(),
            });
            match crate::hooks::fetch::api::post_authed_typed::<Paginated<RemoteAsset>, _>(
                &path_new, &body,
            )
            .await
            {
                Ok(p) => Some(p),
                Err(crate::hooks::fetch::api::ApiError::Status { code: 404, .. }) => {
                    // Feature toggle off (or old server). Fall back to the
                    // legacy GET /assets?q= path so the list still works.
                    // Server-side `AssetFilter` accepts
                    // company_id, asset_type_id, site_id, assigned_user_id,
                    // status, department, manufacturer, model, tag,
                    // warranty_within_days, end_of_life_before, q. Each
                    // SPA pill field + op lowers to the matching query
                    // param here. An unknown field or op still logs at
                    // debug so a future SPA-only pill the server has
                    // not caught up to becomes visible.
                    let path = build_legacy_assets_path(
                        current_page,
                        crate::utils::url::current_query_param("company_id"),
                        &filters,
                        &q,
                    );
                    // SPEC-13.5.1: log the list fetch's own failure.
                    crate::hooks::fetch::api::get_authed_any::<Paginated<RemoteAsset>>(&path)
                        .await
                        .inspect_err(|e| tracing::error!("asset list load failed: {e}"))
                        .ok()
                }
                Err(e) => {
                    // SPEC-13.5.1: log the list fetch's own failure.
                    tracing::error!("asset list load failed: {e}");
                    None
                }
            }
        }
    });
    // Phase 1 asset-search v2: facet counts rail. One POST per
    // (q, filters) change. Non-blocking: the list renders without
    // waiting on this; a 404 means the toggle is off and nothing shows.
    // SPEC-13.1.1, SPEC-13.7.1: the separate facets resource
    // (`POST /assets/search/facets`); SPEC-13.5.1: fails silently, no banner.
    let facets_resource = use_resource(move || {
        let typed = search_debounced.read().trim().to_string();
        let manual_pills: Vec<FilterPill> = pills.read().clone();
        let companies_now: Vec<CompanyOpt> = companies_resource
            .read_unchecked()
            .clone()
            .unwrap_or_default();
        let company_lookup: Vec<(String, uuid::Uuid)> = companies_now
            .iter()
            .map(|c| (c.name.clone(), c.id))
            .collect();
        let (q, dsl_pills, _unresolved) = parse_asset_dsl_with_companies(&typed, &company_lookup);
        let mut filters = manual_pills;
        for p in dsl_pills {
            if !filters.iter().any(|m| m.field == p.field && m.op == p.op) {
                filters.push(p);
            }
        }
        async move {
            // SPEC-13.6.3: read inside the async closure.
            let _gen = crate::hooks::fetch::active_tenant_generation();
            let body = serde_json::json!({
                "q": if q.is_empty() { serde_json::Value::Null } else { serde_json::Value::String(q) },
                "filters": filters.iter().map(|p| serde_json::json!({
                    "field": p.field,
                    "op": p.op,
                    "values": p.values,
                })).collect::<Vec<_>>(),
            });
            crate::hooks::fetch::api::post_authed_typed::<AssetFacetsResponseWire, _>(
                "/assets/search/facets",
                &body,
            )
            .await
            .inspect_err(|e| tracing::warn!("asset facets load failed: {e}"))
            .ok()
        }
    });
    let facets_snapshot: Option<AssetFacetsResponseWire> =
        facets_resource.read_unchecked().clone().flatten();
    // Shared asset-types cache, not a per-page fetch.
    let types_resource = crate::hooks::use_asset_types(true);

    let snapshot = assets_resource.read_unchecked().clone();
    let is_loading = snapshot.is_none();
    let load_failed = matches!(&snapshot, Some(None));
    let page_envelope = snapshot.flatten();
    let total = page_envelope
        .as_ref()
        .map(|p| p.meta.total as usize)
        .unwrap_or_default();
    let assets: Vec<RemoteAsset> = page_envelope.map(|p| p.data).unwrap_or_default();
    let types = types_resource.read_unchecked().clone().unwrap_or_default();

    // The per-row type-name display is served off the response's
    // own `asset_type_name` now, so the `types_resource` lookup
    // table that used to compensate for its absence is gone. The resource
    // itself stays for the create/edit form `<select>` option list below.
    //
    // The fetched company list stays for the OPTION lists below
    // (the create form, the bulk-edit company field and the catalog UI) and
    // for the `company:` search-DSL pill, which resolves a typed name to an
    // id. What went is the display join: the row's company name now comes
    // from the response.
    let companies = companies_resource
        .read_unchecked()
        .clone()
        .unwrap_or_default();

    use_page_title("Assets");

    // A failed primary load while the server is flagged down is an
    // outage, not an empty CMDB - render the honest unavailable state (which
    // keeps the nav + banner) instead of an empty assets table. A fetch that
    // fails while still reachable (a 4xx) keeps the inline "Could not load"
    // notice below. `can_mutate` disables the bulk write controls while down.
    // SPEC-13.5.1: full-page unavailable state vs inline ErrorBanner below,
    // keyed on reachability.
    let reachable = crate::hooks::use_server_reachable();
    let can_mutate = crate::hooks::use_can_mutate();
    let auth = crate::hooks::use_auth();
    let can_write = use_memo(move || auth.read().can_write());
    if load_failed && !reachable {
        return rsx! {
            crate::components::ContentUnavailable { title: "Assets".to_string() }
        };
    }

    // No client-side filter. The rows are the page the server
    // matched, and `total` is its count of every match - not of this page.
    let filtered: Vec<&RemoteAsset> = assets.iter().collect();

    // SPEC-13.1.2: this render composes the search box, filter bar,
    // column-visibility control, row selection + bulk edit/delete, and
    // (capability-gated) "Bulk create" + SignatureBanner together.
    rsx! {
        // Phase 2 asset inline edit: a right-side drawer slides over
        // the list when `assets:inline_edit` is on. Esc or backdrop
        // closes; a save refetches the list so the row reads back the
        // new values.
        if let Some(open_id) = *open_drawer.read() {
            crate::pages::asset_drawer::AssetDrawer {
                asset_id: open_id,
                onclose: move |_| {
                    open_drawer.set(None);
                    // SPEC-13.9.7: refetch the list after the drawer closes.
                    assets_resource.restart();
                },
            }
        }

        PageHeader {
            title: "Assets",
            subtitle: "Configuration items and customer assets",
            actions: rsx! {
                if can_write() {
                    if catalog_enabled {
                        Button {
                            variant: ButtonVariant::Secondary,
                            class: "mr-2".to_string(),
                            onclick: move |_| bulk_catalog_open.set(true),
                            "Bulk create"
                        }
                    }
                    LinkButton {
                        to: Route::AssetNew {},
                            variant: ButtonVariant::Primary,
                            PlusIcon { size: IconSize::Small, class: "mr-2".to_string() }
                            "New Asset"
                        }
                }
            },
        }

        // SPEC-13.1.2: "Bulk create" + SignatureBanner, gated on
        // `assets:catalog` above.
        if catalog_enabled {
            crate::pages::asset_catalog_ui::SignatureBanner {
                onsave: move |_cand: crate::pages::asset_catalog_ui::SignatureCandidate| {
                    // Phase 3 MR2 wires the Save-as-template modal. For
                    // now, clicking the banner opens the bulk-create
                    // modal pre-populated by typing; the model row the
                    // operator eventually picks will be the auto_derived
                    // one from this signature.
                    bulk_catalog_open.set(true);
                },
            }
        }
        crate::pages::asset_catalog_ui::AssetBulkCreateModal {
            open: bulk_catalog_open(),
            companies: companies.iter().map(|c| crate::pages::asset_catalog_ui::CompanyOpt {
                id: c.id,
                name: c.name.clone(),
            }).collect::<Vec<_>>(),
            onclose: move |_| bulk_catalog_open.set(false),
            oncreated: move |count: usize| {
                crate::hooks::toast::push_toast(
                    crate::components::AlertType::Success,
                    format!("Created {count} assets."),
                );
                // SPEC-13.9.7: refetch the list after a catalog create.
                assets_resource.restart();
            },
        }

        // Scope indicator.
        crate::components::ContextFilterBanner {
            scope: crate::components::ContextFilterScope::Assets,
        }

        Card { class: "mb-6",
            // Phase 1 asset search v2: three facet dropdowns + a pill
            // bar. Selecting a dropdown adds a pill and refetches; the
            // "x" on a pill removes it. The dropdowns reset to blank
            // once the pill is in the bar so the operator can add
            // another `status in [...]`-style pill by picking a second
            // value (future MR teaches the chip itself to carry the
            // `in` op and multi-select).
            div { class: "flex flex-col sm:flex-row gap-4",
                div { class: "flex-1",
                    SearchInput {
                        value: search.read().clone(),
                        placeholder: "Search by name, serial, hostname, IP, MAC…",
                        // SPEC-13.6.1: reset the current page to 1 on a
                        // search-text change.
                        oninput: move |e: FormEvent| {
                            search.set(e.value());
                            page.set(1);
                        },
                    }
                }
                {
                    let mut pills_sig = pills;
                    let types_opts = types.clone();
                    let companies_opts = companies.clone();
                    // Each Select mirrors the currently-active eq pill for
                    // that field, so an operator who picked "Active" sees
                    // "Active" in the dropdown rather than "Any status" with
                    // only the pill reflecting the state. Clearing the pill
                    // (via its × or the "Clear all" link) resets the display
                    // to "Any ...".
                    let pill_value = |field: &str| -> String {
                        pills_sig
                            .read()
                            .iter()
                            .find(|p| p.field == field && p.op == "eq")
                            .and_then(|p| p.values.first().and_then(|v| v.as_str()).map(String::from))
                            .unwrap_or_default()
                    };
                    let current_status = pill_value("status");
                    let current_type = pill_value("asset_type");
                    let current_company = pill_value("company");
                    rsx! {
                        Select {
                            name: "filter-status".to_string(),
                            label: "Status".to_string(),
                            value: current_status,
                            placeholder: "Any status".to_string(),
                            // SPEC-13.2.1: the five asset-status options.
                            options: vec![
                                SelectOption::new("active", "Active"),
                                SelectOption::new("in_stock", "In Stock"),
                                SelectOption::new("in_repair", "In Repair"),
                                SelectOption::new("retired", "Retired"),
                                SelectOption::new("inactive", "Inactive"),
                            ],
                            onchange: move |e: FormEvent| {
                                let v = e.value();
                                if v.is_empty() { return; }
                                let label = match v.as_str() {
                                    "active" => "Active".to_string(),
                                    "in_stock" => "In Stock".to_string(),
                                    "in_repair" => "In Repair".to_string(),
                                    "retired" => "Retired".to_string(),
                                    "inactive" => "Inactive".to_string(),
                                    _ => v.clone(),
                                };
                                let mut next = pills_sig.read().clone();
                                next.retain(|p| p.field != "status");
                                next.push(FilterPill::eq("status", label, serde_json::Value::String(v)));
                                pills_sig.set(next);
                                page.set(1);
                            },
                        }
                        Select {
                            name: "filter-type".to_string(),
                            label: "Type".to_string(),
                            value: current_type,
                            placeholder: "Any type".to_string(),
                            options: types_opts
                                .iter()
                                .map(|t| SelectOption::new(t.id.to_string(), t.name.clone()))
                                .collect::<Vec<_>>(),
                            onchange: move |e: FormEvent| {
                                let v = e.value();
                                if v.is_empty() { return; }
                                let label = types_opts
                                    .iter()
                                    .find(|t| t.id.to_string() == v)
                                    .map(|t| t.name.clone())
                                    .unwrap_or_else(|| v.clone());
                                let mut next = pills_sig.read().clone();
                                next.retain(|p| p.field != "asset_type");
                                next.push(FilterPill::eq("asset_type", label, serde_json::Value::String(v)));
                                pills_sig.set(next);
                                page.set(1);
                            },
                        }
                        Select {
                            name: "filter-company".to_string(),
                            label: "Company".to_string(),
                            value: current_company,
                            placeholder: "Any company".to_string(),
                            options: companies_opts
                                .iter()
                                .map(|c| SelectOption::new(c.id.to_string(), c.name.clone()))
                                .collect::<Vec<_>>(),
                            onchange: move |e: FormEvent| {
                                let v = e.value();
                                if v.is_empty() { return; }
                                let label = companies_opts
                                    .iter()
                                    .find(|c| c.id.to_string() == v)
                                    .map(|c| c.name.clone())
                                    .unwrap_or_else(|| v.clone());
                                let mut next = pills_sig.read().clone();
                                next.retain(|p| p.field != "company");
                                next.push(FilterPill::eq("company", label, serde_json::Value::String(v)));
                                pills_sig.set(next);
                                page.set(1);
                            },
                        }
                    }
                }
            }
            {
                let unresolved = unresolved_dsl_companies.read().clone();
                (!unresolved.is_empty()).then(|| {
                    let names = unresolved
                        .iter()
                        .map(|n| format!("`{n}`"))
                        .collect::<Vec<_>>()
                        .join(", ");
                    let label = if unresolved.len() == 1 {
                        format!("No company named {names}.")
                    } else {
                        format!("No companies named {names}.")
                    };
                    rsx! { div { class: "mt-1 text-xs text-amber-700 dark:text-amber-400", "{label}" } }
                })
            }
            {
                let mut pills_sig = pills;
                let current = pills.read().clone();
                rsx! {
                    FilterPillBar {
                        pills: current,
                        class: "mt-3".to_string(),
                        onremove: move |i: usize| {
                            let mut next = pills_sig.read().clone();
                            if i < next.len() {
                                next.remove(i);
                                pills_sig.set(next);
                                page.set(1);
                            }
                        },
                        onclear: move |_| {
                            pills_sig.set(Vec::new());
                            page.set(1);
                        },
                    }
                }
            }
        }

        if load_failed {
            ErrorBanner { class: "mb-6", "Could not load assets from the server." }
        }

        // Bulk-edit + bulk-delete affordances.
        // Both render only when at least one asset is selected.
        if can_write() {
            crate::components::BulkActionsBar {
                selection,
                label: "asset".to_string(),
                Button {
                    variant: ButtonVariant::Primary,
                    // Block bulk edit while the server is down.
                    // SPEC-13.4.9: disable the mutating control while
                    // `use_can_mutate()` reports the server unreachable.
                    disabled: !can_mutate,
                    title: (!can_mutate).then(|| "Can't bulk edit while the server is unreachable".to_string()),
                    onclick: move |_| {
                        // Reset per-open form state.
                        bulk_change_status.set(false);
                        bulk_change_company.set(false);
                        bulk_company_id.set(String::new());
                        bulk_company_name.set(String::new());
                        bulk_error.set(String::new());
                        bulk_modal_open.set(true);
                    },
                    "Bulk edit"
                }
                Button {
                    variant: ButtonVariant::Danger,
                    // Block bulk delete while the server is down.
                    disabled: bulk_delete_running() || !can_mutate,
                    title: (!can_mutate).then(|| "Can't delete while the server is unreachable".to_string()),
                    onclick: move |_| {
                        let ids: Vec<String> = selection.read().iter().cloned().collect();
                        if !ids.is_empty() {
                            bulk_delete_confirm.set(Some(ids));
                        }
                    },
                    "Delete selected"
                }
            }
        }
        // Confirmation dialog for the bulk delete.
        {
            let pending = bulk_delete_confirm.read().clone();
            let pending_count = pending.as_ref().map(|v| v.len()).unwrap_or(0);
            // SPEC-13.9.1: states that credentials, configuration items and
            // relationships are also removed and that the action cannot be
            // undone.
            let dialog_message = format!(
                "Delete {pending_count} selected asset(s)? Credentials, configuration items, and relationships on these assets are also removed. This cannot be undone."
            );
            let confirm_text = format!("Delete {pending_count} asset(s)");
            rsx! {
                crate::components::ConfirmDialog {
                    open: pending.is_some(),
                    title: "Delete selected assets".to_string(),
                    message: dialog_message,
                    confirm_text,
                    cancel_text: "Cancel".to_string(),
                    destructive: true,
                    loading: bulk_delete_running(),
                    onconfirm: move |_| {
                        let Some(ids) = bulk_delete_confirm.read().clone() else { return };
                        if ids.is_empty() || bulk_delete_running() { return; }
                        bulk_delete_running.set(true);
                        spawn(async move {
                            #[cfg(feature = "app")]
                            {
                                use futures_util::future::join_all;
                                let futs = ids.iter().map(|id| {
                                    let path = format!("/assets/{id}");
                                    async move {
                                        crate::hooks::fetch::api::delete_authed(&path).await
                                    }
                                });
                                let results = join_all(futs).await;
                                let failures = results.iter().filter(|r| r.is_err()).count();
                                // SPEC-13.5.4: full-success count or
                                // partial-failure count, rather than failing
                                // the whole batch on one row's error.
                                if failures == 0 {
                                    crate::hooks::toast::push_toast(
                                        crate::components::AlertType::Success,
                                        format!("Deleted {} asset(s).", ids.len()),
                                    );
                                } else {
                                    crate::hooks::toast::push_toast(
                                        crate::components::AlertType::Error,
                                        format!("Deleted {} of {}; {} failed.", ids.len() - failures, ids.len(), failures),
                                    );
                                }
                            }
                            crate::components::clear_selection(&mut selection);
                            // SPEC-13.9.7: refetch the list after bulk delete.
                            assets_resource.restart();
                            bulk_delete_confirm.set(None);
                            bulk_delete_running.set(false);
                        });
                    },
                    oncancel: move |_| {
                        if !bulk_delete_running() {
                            bulk_delete_confirm.set(None);
                        }
                    },
                }
            }
        }

        // Phase 1 asset-search v2 MR2: facet counts rail + action row.
        // Rail shows the top-ten-per-facet count the server computed
        // under the currently applied filters. Clicking a chip adds
        // that pill. "Save as view" is wired disabled (phase 2
        // persistence), and the Columns popover persists the visible
        // set to `platform::prefs`.
        {
            let visible = visible_columns.read().clone();
            rsx! {
                div { class: "mb-3 flex flex-wrap items-start justify-between gap-3",
                    // Left: facet counts rail (chip row).
                    div { class: "flex flex-wrap items-center gap-2 min-h-[2rem]",
                        if let Some(f) = facets_snapshot.as_ref() {
                            FacetCountChipRow {
                                facets: f.clone(),
                                companies: companies.clone(),
                                types: types.clone(),
                                onadd: move |pill: FilterPill| {
                                    let mut next = pills.read().clone();
                                    next.retain(|p| p.field != pill.field);
                                    next.push(pill);
                                    pills.set(next);
                                    page.set(1);
                                },
                            }
                        }
                    }
                    // Right: Columns popover + "Save as view" (disabled).
                    div { class: "flex items-center gap-2",
                        ColumnVisibilityPopover {
                            visible,
                            onchange: move |next: std::collections::HashSet<AssetColumn>| {
                                save_column_visibility(&next);
                                visible_columns.set(next);
                            },
                        }
                        Button {
                            variant: ButtonVariant::Secondary,
                            disabled: true,
                            title: Some("Saved views are coming in the next release".to_string()),
                            "Save as view"
                        }
                    }
                }
            }
        }

        {
            let visible = visible_columns.read().clone();
            let col_count: usize = 1
                + 1 // Asset
                + AssetColumn::ALL.iter().filter(|c| visible.contains(c)).count();
            let visible_type = visible.contains(&AssetColumn::Type);
            let visible_company = visible.contains(&AssetColumn::Company);
            let visible_serial = visible.contains(&AssetColumn::SerialTag);
            let visible_status = visible.contains(&AssetColumn::Status);
            let any_filter_active =
                !search.read().trim().is_empty() || !pills.read().is_empty();
            rsx! {
                DataTable {
                    total_items: total,
                    current_page: (*page.read()).max(1),
                    per_page: PER_PAGE,
                    columns: col_count,
                    onpagechange: move |p| page.set(p),
                    Table {
                        TableHead {
                            TableRow {
                                // Select-all checkbox for the page.
                                crate::components::SelectAllHeader {
                                    selection,
                                    ids: filtered.iter().map(|a| a.id.to_string()).collect::<Vec<_>>(),
                                }
                                TableHeader { "Asset" }
                                if visible_type { TableHeader { "Type" } }
                                if visible_company { TableHeader { "Company" } }
                                if visible_serial { TableHeader { "Serial / Tag" } }
                                if visible_status { TableHeader { "Status" } }
                            }
                        }
                        TableBody {
                            if is_loading {
                                TableRow { TableCell { class: "text-subtle", "Loading…" } }
                            } else if filtered.is_empty() {
                                // `assets.is_empty()` and `filtered.is_empty()` are the same
                                // today (the server returns a filtered page, and the client
                                // keeps `filtered = assets.iter()`), so the "no match" branch
                                // never fired before this change. Branch on "is any filter
                                // active?" instead so the operator sees "No assets match the
                                // search" the moment a pill, a free-text search or a DSL
                                // token is in play.
                                TableEmptyRow { columns: col_count, class: "text-subtle italic",
                                    if any_filter_active {
                                        "No assets match the search."
                                    } else {
                                        "No assets yet. Create one to get started."
                                    }
                                }
                            } else {
                                for a in filtered.iter() {
                                    {
                                        let (variant, label) = asset_status_badge(&a.status);
                                        // Use the server-sent asset-type
                                        // name directly rather than joining the
                                        // response's `asset_type_id` against a
                                        // separately fetched `/asset-types` list.
                                        let tname = asset_type_label(
                                            "assets.list_type",
                                            a.asset_type_name.as_deref(),
                                            a.asset_type_id,
                                        );
                                        let company = asset_company("assets.list_company", a);
                                        let cname = company.text(NO_COMPANY).to_string();
                                        let cname_title = company.tooltip().map(str::to_string);
                                        let serial = a
                                            .serial_number
                                            .clone()
                                            .or_else(|| a.asset_tag.clone())
                                            .unwrap_or_else(|| "-".to_string());
                                        let aid = a.id.to_string();
                                        let row_id = aid.clone();
                                        rsx! {
                                            TableRow { key: "{aid}",
                                                clickable: true,
                                                // SPEC-13.1.3, SPEC-13.4.5: opens AssetDrawer when
                                                // `assets:inline_edit` is on, else navigates to
                                                // Route::AssetDetail.
                                                onclick: move |_| {
                                                    if inline_edit_enabled {
                                                        if let Ok(id) = row_id.parse::<uuid::Uuid>() {
                                                            open_drawer.set(Some(id));
                                                        }
                                                    } else {
                                                        navigator.push(Route::AssetDetail { id: row_id.clone() });
                                                    }
                                                },
                                                crate::components::SelectRowCell {
                                                    selection,
                                                    id: aid.clone(),
                                                }
                                                TableCell {
                                                    Link {
                                                        to: Route::AssetDetail { id: aid.clone() },
                                                        class: "font-medium text-accent hover:opacity-90",
                                                        "{a.name}"
                                                    }
                                                }
                                                if visible_type { TableCell { "{tname}" } }
                                                if visible_company {
                                                    TableCell {
                                                        span { title: cname_title.clone(), "{cname}" }
                                                    }
                                                }
                                                if visible_serial { TableCell { class: "font-mono text-sm", "{serial}" } }
                                                if visible_status { TableCell { Badge { variant, "{label}" } } }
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

        // Bulk-edit modal. Hidden until the BulkActionsBar
        // verb opens it. Each field is gated on its own "Change this
        // field" checkbox so the user can change a subset
        // (Location-only is the QA's office-move use case). Submit
        // builds a minimal partial body and fires N parallel PUTs.
        if bulk_modal_open() {
            {
                // SPEC-13.2.1: the five asset-status options, for bulk edit.
                let status_opts = vec![
                    SelectOption::new("active", "Active"),
                    SelectOption::new("in_stock", "In Stock"),
                    SelectOption::new("in_repair", "In Repair"),
                    SelectOption::new("retired", "Retired"),
                    SelectOption::new("inactive", "Inactive"),
                ];
                let count = selection.read().len();
                let count_label = if count == 1 {
                    "1 asset".to_string()
                } else {
                    format!("{} assets", count)
                };
                let company_picker_selected_id = if bulk_company_id.read().is_empty() {
                    None
                } else {
                    Some(bulk_company_id.read().clone())
                };
                rsx! {
                    Modal {
                        open: true,
                        title: format!("Bulk edit ({})", count_label),
                        onclose: move |_| {
                            if !bulk_submitting() {
                                bulk_modal_open.set(false);
                            }
                        },
                        footer: rsx! {
                            Button {
                                variant: ButtonVariant::Secondary,
                                onclick: move |_| {
                                    if !bulk_submitting() {
                                        bulk_modal_open.set(false);
                                    }
                                },
                                "Cancel"
                            }
                            Button {
                                variant: ButtonVariant::Primary,
                                // Block the bulk PUT while the server is down.
                                // SPEC-13.4.9: disable while `use_can_mutate()` reports the
                                // server unreachable.
                                disabled: bulk_submitting() || !can_mutate,
                                loading: bulk_submitting(),
                                title: (!can_mutate).then(|| "Can't apply changes while the server is unreachable".to_string()),
                                onclick: move |_| {
                                    // Validate that at least one field is being changed.
                                    if !bulk_change_status() && !bulk_change_company() {
                                        bulk_error.set("Pick at least one field to change.".to_string());
                                        return;
                                    }
                                    // Build the partial body.
                                    let mut body = serde_json::Map::new();
                                    if bulk_change_status() {
                                        body.insert("status".into(), serde_json::json!(bulk_status.read().as_str()));
                                    }
                                    if bulk_change_company() {
                                        match uuid::Uuid::parse_str(bulk_company_id.read().as_str()) {
                                            Ok(cid) => {
                                                body.insert("company_id".into(), serde_json::json!(cid));
                                            }
                                            Err(_) => {
                                                bulk_error.set("Pick a company first.".to_string());
                                                return;
                                            }
                                        }
                                    }
                                    let body = serde_json::Value::Object(body);
                                    let ids: Vec<String> = selection.read().iter().cloned().collect();
                                    bulk_submitting.set(true);
                                    bulk_error.set(String::new());
                                    spawn(async move {
                                        #[cfg(feature = "app")]
                                        {
                                            use futures_util::future::join_all;
                                            let futs = ids.iter().map(|id| {
                                                let path = format!("/assets/{id}");
                                                let body = body.clone();
                                                async move {
                                                    crate::hooks::fetch::api::put_authed::<serde_json::Value, _>(&path, &body).await
                                                }
                                            });
                                            let results = join_all(futs).await;
                                            let failures = results.iter().filter(|r| r.is_err()).count();
                                            // SPEC-13.5.4: full-success count or
                                            // partial-failure count, rather than failing
                                            // the whole batch on one row's error.
                                            if failures == 0 {
                                                crate::hooks::toast::push_toast(
                                                    crate::components::AlertType::Success,
                                                    format!("Updated {} asset(s).", ids.len()),
                                                );
                                            } else {
                                                crate::hooks::toast::push_toast(
                                                    crate::components::AlertType::Error,
                                                    format!("Updated {} of {}; {} failed.", ids.len() - failures, ids.len(), failures),
                                                );
                                            }
                                        }
                                        bulk_submitting.set(false);
                                        bulk_modal_open.set(false);
                                        crate::components::clear_selection(&mut selection);
                                        // SPEC-13.9.7: refetch the list after bulk edit.
                                        assets_resource.restart();
                                    });
                                },
                                "Apply to selected"
                            }
                        },
                        div { class: "space-y-4",
                            if !bulk_error.read().is_empty() {
                                p { class: "text-sm text-red-600 dark:text-red-400", "{bulk_error}" }
                            }
                            p { class: "text-sm text-muted",
                                "Each field below is changed only when its checkbox is on. Anything left unchecked stays as-is on every selected asset."
                            }
                            div { class: "space-y-3",
                                crate::components::Checkbox {
                                    name: "bulk_change_status",
                                    label: "Change Status",
                                    checked: bulk_change_status(),
                                    onchange: move |e: FormEvent| bulk_change_status.set(e.checked()),
                                }
                                if bulk_change_status() {
                                    Select {
                                        name: "bulk_status",
                                        label: "Status".to_string(),
                                        options: status_opts.clone(),
                                        value: bulk_status.read().clone(),
                                        onchange: move |e: FormEvent| bulk_status.set(e.value()),
                                    }
                                }
                            }
                            div { class: "space-y-3",
                                crate::components::Checkbox {
                                    name: "bulk_change_company",
                                    label: "Change Company",
                                    checked: bulk_change_company(),
                                    onchange: move |e: FormEvent| bulk_change_company.set(e.checked()),
                                }
                                if bulk_change_company() {
                                    crate::components::CompanyPicker {
                                        value: bulk_company_name.read().clone(),
                                        selected_id: company_picker_selected_id,
                                        onselect: move |(id, name): (String, String)| {
                                            bulk_company_id.set(id);
                                            bulk_company_name.set(name);
                                        },
                                        onclear: move |_| {
                                            bulk_company_id.set(String::new());
                                            bulk_company_name.set(String::new());
                                        },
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

// Field caps for the New Asset form's free-text inputs. These
// mirror the mokosh-server column limits so over-long input is rejected
// inline (and via `maxlength`) instead of failing later as an opaque 422.
// Assumed to match the server's asset columns (VARCHAR(255)); revise if they
// differ.
// SPEC-13.5.3: name, manufacturer, model and serial number are each capped
// at 255 characters.
const ASSET_NAME_MAX: usize = 255;
const ASSET_SERIAL_MAX: usize = 255;
const ASSET_MANUFACTURER_MAX: usize = 255;
const ASSET_MODEL_MAX: usize = 255;

// Cap the credential Name field to the server's vault limit
// (`CreateCredentialRequest.name` is `length(min = 1, max = 100)` in
// mokosh-server) so an over-long name is rejected inline instead of failing
// as a 422.
// SPEC-13.5.3: the credential name cap (100 characters).
const CRED_NAME_MAX: usize = 100;

/// Validate the credential Name field: present, trimmed, within
/// the server's 100-char cap. Returns the trimmed value or an inline message.
// SPEC-13.5.3: same over-length message pattern as the asset fields.
fn validate_cred_name(raw: &str) -> Result<String, String> {
    let t = raw.trim();
    if t.is_empty() {
        return Err("Please enter a name.".to_string());
    }
    if t.chars().count() > CRED_NAME_MAX {
        return Err(format!("Name must be {CRED_NAME_MAX} characters or fewer."));
    }
    Ok(t.to_string())
}

/// Validate the required Name field: present, trimmed, within the
/// length cap. Returns the trimmed value or an inline message for the field.
// SPEC-13.5.3: name required, capped at 255 characters.
fn validate_asset_name(raw: &str) -> Result<String, String> {
    let t = raw.trim();
    if t.is_empty() {
        return Err("Please enter an asset name.".to_string());
    }
    if t.chars().count() > ASSET_NAME_MAX {
        return Err(format!(
            "Name must be {ASSET_NAME_MAX} characters or fewer."
        ));
    }
    Ok(t.to_string())
}

/// Validate an optional, length-capped asset text field. Blank ->
/// `Ok(None)`; otherwise the trimmed value or an inline message for that field.
fn validate_asset_optional(raw: &str, label: &str, max: usize) -> Result<Option<String>, String> {
    let t = raw.trim();
    if t.is_empty() {
        return Ok(None);
    }
    if t.chars().count() > max {
        return Err(format!("{label} must be {max} characters or fewer."));
    }
    Ok(Some(t.to_string()))
}

/// Is the New Asset page's `company` field a user edit, relative to
/// the `company_id` seed the URL supplied at mount? A whitespace-only
/// typed value against an empty seed stays clean, matching the
/// trimmed-pair convention in `use_form_dirty_guard`.
fn asset_new_company_is_dirty(current: &str, initial_seed: &str) -> bool {
    current.trim() != initial_seed.trim()
}

/// New asset page
#[component]
pub fn AssetNewPage() -> Element {
    let mut name = use_signal(String::new);
    let mut asset_type = use_signal(String::new);
    // Pre-fill `company` from the URL so the Company detail
    // "New Asset" CTA lands on a form already scoped to that company.
    let initial_company_seed =
        crate::utils::url::current_query_param("company_id").unwrap_or_default();
    let mut company = use_signal(|| initial_company_seed.clone());
    // `company` holds the selected company UUID; CompanyPicker
    // reports the display name back here so the picker can render the chosen
    // company and a tenant with no companies can create one inline.
    let mut company_name = use_signal(String::new);
    let mut serial = use_signal(String::new);
    let mut manufacturer = use_signal(String::new);
    let mut model = use_signal(String::new);
    let mut warranty = use_signal(String::new);
    let mut is_submitting = use_signal(|| false);
    // Server/submit-time errors only (e.g. a failed POST). Required-field and
    // length validation no longer routes through this banner.
    let mut error = use_signal(String::new);
    // Per-field inline validation errors: each failure is shown
    // under its own field and highlights that field, rather than a single
    // generic top banner. `name_error` also carries a server-flagged Name
    // validation message.
    let mut name_error = use_signal(String::new);
    let mut type_err = use_signal(String::new);
    let mut company_err = use_signal(String::new);
    let mut serial_err = use_signal(String::new);
    let mut manufacturer_err = use_signal(String::new);
    let mut model_err = use_signal(String::new);

    // Shared asset-types cache, not a per-page fetch.
    let types_resource = crate::hooks::use_asset_types(true);
    // Company is now chosen via CompanyPicker (which fetches and
    // filters its own company list with an inline-create affordance), so the
    // page no longer builds a company Select option list.
    let types = types_resource.read_unchecked().clone().unwrap_or_default();

    let mut type_options = vec![SelectOption::new("", "Select a type")];
    type_options.extend(
        types
            .iter()
            .map(|t| SelectOption::new(t.id.to_string(), t.name.clone())),
    );

    // Feed CompanyPicker its "already selected" state: Some(id) when a company
    // is picked (renders the selected chip), None otherwise (search dropdown).
    let company_picker_selected_id: Option<String> =
        if uuid::Uuid::parse_str(company.read().as_str()).is_ok() {
            Some(company.read().clone())
        } else {
            None
        };

    let err = error.read().clone();

    // This is a create form, so it has no primary data resource to
    // gate a ContentUnavailable state on - `types_resource` is a secondary
    // dropdown lookup that degrades to its default (an empty type list) on
    // failure. During an outage the form still renders; only the Create submit
    // is blocked via `can_mutate` so a POST is not attempted against a server
    // that is known to be unreachable.
    let can_mutate = crate::hooks::use_can_mutate();
    let auth = crate::hooks::use_auth();
    let can_write = use_memo(move || auth.read().can_write());

    use_page_title("New Asset");

    // Any non-empty field on a create form is a user edit. The URL's
    // `company_id` seed is a seed, not an edit, so a page that only
    // reflects it back stays clean; a user-made pick that differs
    // from the seed (including picking a company on a page with no
    // seed) marks the form dirty, the same as any other field edit.
    // SPEC-4.46 OS-level unsaved-changes guard only; the in-app
    // router-transition arm is out of scope here (SPEC-4.46.7).
    let initial_company_seed_for_dirty = initial_company_seed.clone();
    let dirty = use_memo(move || {
        !name.read().is_empty()
            || !asset_type.read().is_empty()
            || !serial.read().is_empty()
            || !manufacturer.read().is_empty()
            || !model.read().is_empty()
            || !warranty.read().is_empty()
            || asset_new_company_is_dirty(&company.read(), &initial_company_seed_for_dirty)
    });
    crate::hooks::use_unsaved_guard(dirty.into());

    // Whole route is mutating-only; a ReadOnly viewer sees nothing.
    if !can_write() {
        return rsx! {};
    }

    rsx! {
        PageHeader {
            title: "New Asset",
            subtitle: "Add a new configuration item",
            // Breadcrumb back to the Assets list.
            breadcrumbs: rsx! {
                crate::components::Breadcrumbs {
                    items: vec![
                        crate::components::BreadcrumbItem {
                            label: "Assets".to_string(),
                            route: Some(Route::AssetList {}),
                        },
                        crate::components::BreadcrumbItem {
                            label: "New Asset".to_string(),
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
                    name_error.set(String::new());
                    type_err.set(String::new());
                    company_err.set(String::new());
                    serial_err.set(String::new());
                    manufacturer_err.set(String::new());
                    model_err.set(String::new());

                    // Validate every required field through the
                    // shared FormGuard so all failures surface at once (each
                    // in its own inline slot) and the first invalid field is
                    // focused. Keeps the bespoke validators that also return
                    // the trimmed/typed value used to build the body.
                    let mut guard = FormGuard::new();

                    let asset_name = match validate_asset_name(&name.read()) {
                        Ok(v) => v,
                        Err(msg) => {
                            name_error.set(msg);
                            guard.note_invalid(Some("name"));
                            String::new()
                        }
                    };
                    // SPEC-13.5.3: type and company are required on create.
                    let type_id = asset_type.read().clone();
                    if type_id.is_empty() {
                        type_err.set("Please pick an asset type.".to_string());
                        guard.note_invalid(Some("type"));
                    }
                    let company_id = company.read().clone();
                    if company_id.is_empty() {
                        company_err.set("Please pick a company.".to_string());
                        // CompanyPicker has no focusable field id, so block
                        // without a focus target.
                        guard.note_invalid(None);
                    }
                    let serial_v = match validate_asset_optional(
                        &serial.read(),
                        "Serial number",
                        ASSET_SERIAL_MAX,
                    ) {
                        Ok(v) => v,
                        Err(msg) => {
                            serial_err.set(msg);
                            guard.note_invalid(Some("serial"));
                            None
                        }
                    };
                    let manufacturer_v = match validate_asset_optional(
                        &manufacturer.read(),
                        "Manufacturer",
                        ASSET_MANUFACTURER_MAX,
                    ) {
                        Ok(v) => v,
                        Err(msg) => {
                            manufacturer_err.set(msg);
                            guard.note_invalid(Some("manufacturer"));
                            None
                        }
                    };
                    let model_v = match validate_asset_optional(
                        &model.read(),
                        "Model",
                        ASSET_MODEL_MAX,
                    ) {
                        Ok(v) => v,
                        Err(msg) => {
                            model_err.set(msg);
                            guard.note_invalid(Some("model"));
                            None
                        }
                    };
                    let warranty_v = warranty.read().clone();

                    if guard.blocked() {
                        return;
                    }

                    is_submitting.set(true);
                    spawn(async move {
                        // SPEC-13.3.6, SPEC-13.8.1, SPEC-13.8.2: the create
                        // mutation body is wrapped in `#[cfg(feature = "app")]`
                        // so it compiles to a no-op (not a compile error) on a
                        // build without that feature.
                        #[cfg(feature = "app")]
                        {
                            let mut body = serde_json::json!({
                                "name": asset_name,
                                "asset_type_id": type_id,
                                "company_id": company_id,
                            });
                            if let Some(s) = serial_v {
                                body["serial_number"] = serde_json::json!(s);
                            }
                            if let Some(m) = manufacturer_v {
                                body["manufacturer"] = serde_json::json!(m);
                            }
                            if let Some(m) = model_v {
                                body["model"] = serde_json::json!(m);
                            }
                            if !warranty_v.is_empty() {
                                body["warranty_expiry"] = serde_json::json!(warranty_v);
                            }
                            // SPEC-13.7.1: POST /assets.
                            match crate::hooks::fetch::api::post_authed_typed::<
                                    serde_json::Value,
                                    _,
                                >("/assets", &body)
                                .await
                            {
                                Ok(_) => {
                                    dioxus::prelude::navigator().push(Route::AssetList {});
                                }
                                Err(e) => {
                                    // Route a server-flagged Name validation
                                    // message next to that input; otherwise
                                    // show the general message.
                                    if let Some(msg) = e.field_message("name") {
                                        name_error.set(msg);
                                    } else {
                                        error
                                            .set(
                                                format!("Could not create asset: {}", e.user_message()),
                                            );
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

                div { class: "grid grid-cols-1 gap-6 sm:grid-cols-2",
                    Input {
                        name: "name",
                        label: "Name",
                        placeholder: "e.g. Exchange Server 01",
                        required: true,
                        maxlength: ASSET_NAME_MAX as i64,
                        error: name_error.read().clone(),
                        value: name.read().clone(),
                        oninput: move |e: FormEvent| {
                            name_error.set(String::new());
                            name.set(e.value());
                        },
                    }
                    Select {
                        name: "type",
                        label: "Type",
                        options: type_options,
                        value: asset_type.read().clone(),
                        placeholder: "Select a type",
                        required: true,
                        error: type_err(),
                        onchange: move |e: FormEvent| {
                            type_err.set(String::new());
                            asset_type.set(e.value());
                        },
                    }
                }

                div { class: "grid grid-cols-1 gap-6 sm:grid-cols-2",
                    // CompanyPicker (with inline create) so a
                    // tenant with no companies can create one without
                    // leaving the New Asset form. CompanyPicker has no
                    // error prop, so surface company_err just below it.
                    div { class: "space-y-1",
                        crate::components::CompanyPicker {
                            value: company_name.read().clone(),
                            selected_id: company_picker_selected_id,
                            required: true,
                            allow_inline_create: true,
                            onselect: move |(id, name): (String, String)| {
                                company.set(id);
                                company_name.set(name);
                                company_err.set(String::new());
                            },
                            onclear: move |_| {
                                company.set(String::new());
                                company_name.set(String::new());
                            },
                        }
                        if !company_err().is_empty() {
                            p { class: "text-sm text-red-600 dark:text-red-400", "{company_err}" }
                        }
                    }
                    Input {
                        name: "serial",
                        label: "Serial Number",
                        maxlength: ASSET_SERIAL_MAX as i64,
                        error: serial_err(),
                        value: serial.read().clone(),
                        oninput: move |e: FormEvent| {
                            serial_err.set(String::new());
                            serial.set(e.value());
                        },
                    }
                }

                div { class: "grid grid-cols-1 gap-6 sm:grid-cols-3",
                    Input {
                        name: "manufacturer",
                        label: "Manufacturer",
                        maxlength: ASSET_MANUFACTURER_MAX as i64,
                        error: manufacturer_err(),
                        value: manufacturer.read().clone(),
                        oninput: move |e: FormEvent| {
                            manufacturer_err.set(String::new());
                            manufacturer.set(e.value());
                        },
                    }
                    Input {
                        name: "model",
                        label: "Model",
                        maxlength: ASSET_MODEL_MAX as i64,
                        error: model_err(),
                        value: model.read().clone(),
                        oninput: move |e: FormEvent| {
                            model_err.set(String::new());
                            model.set(e.value());
                        },
                    }
                    crate::components::DateField {
                        name: "warranty",
                        label: "Warranty Expires",
                        value: warranty.read().clone(),
                        oninput: move |e: FormEvent| warranty.set(e.value()),
                    }
                }

                div { class: "flex justify-end space-x-3",
                    LinkButton {
                        to: Route::AssetList {}, variant: ButtonVariant::Secondary, "Cancel" }
                    Button {
                        r#type: "submit",
                        variant: ButtonVariant::Primary,
                        loading: *is_submitting.read(),
                        // Block create while the server is down.
                        disabled: !can_mutate,
                        title: (!can_mutate).then(|| "Can't create an asset while the server is unreachable".to_string()),
                        "Create Asset"
                    }
                }
            }
        }
    }
}

/// Asset detail page
#[derive(Props, Clone, PartialEq)]
pub struct AssetDetailPageProps {
    pub id: String,
}

#[component]
pub fn AssetDetailPage(props: AssetDetailPageProps) -> Element {
    // Resolve once for the whole render pass (the "Edited"
    // marker plus the audit panel below), not once per timestamp.
    let tz = crate::utils::datetime::user_timezone();
    let pref = crate::utils::datetime::user_format_pref();
    // The server exposes `POST /assets/{id}/report-issue` behind
    // the `assets:report_issue` cap; the endpoint creates a ticket
    // pre-linked to this asset and returns it in the response. Staff and
    // platform sessions bypass unconditionally via `use_capability`, so
    // the button renders for them without a role grant.
    // SPEC-13.1.4, SPEC-13.4.6: "Report an issue" is gated on
    // `assets:report_issue`, bypassed unconditionally for a staff or
    // platform session.
    let can_report_issue = crate::hooks::capabilities::use_capability("assets:report_issue");
    let mut show_report = use_signal(|| false);
    let mut report_summary = use_signal(String::new);
    let mut report_description = use_signal(String::new);
    let mut report_summary_error = use_signal(String::new);
    let mut report_description_error = use_signal(String::new);
    let report_submitting = use_signal(|| false);
    let mut report_error = use_signal(String::new);
    let id_for_report = props.id.clone();
    let report_nav = use_navigator();
    // Primary resource - the fetched asset entity. Kept as a
    // hand-rolled `use_resource` (not `use_remote_resource`) because the edit /
    // delete flows call `asset_resource.restart()`. The fetcher keeps `.ok()`
    // (NOT a default) so a failed load stays distinguishable from a real asset,
    // letting the outage render ContentUnavailable below, and it subscribes to
    // reachability so the entity auto-refetches on reconnect.
    // SPEC-13.1.4: `AssetDetailPage`'s primary resource; its panels
    // (Relationships, Credentials, Configuration Items, Change History,
    // Related Tickets, Report an issue) are composed below.
    let id_for_asset = props.id.clone();
    let asset_resource = use_resource(move || {
        let id = id_for_asset.clone();
        async move {
            // SPEC-13.6.3: read inside the async closure.
            let _gen = crate::hooks::fetch::active_tenant_generation();
            // SPEC-13.6.4: track reachability so the entity auto-refetches
            // on reconnect.
            let _reachable = crate::hooks::use_server_reachable();
            // SPEC-13.7.1: GET /assets/{id}.
            // SPEC-13.5.2: log the detail load's own failure.
            crate::hooks::fetch::api::get_authed::<RemoteAsset>(&format!("/assets/{id}"))
                .await
                .inspect_err(|e| tracing::error!("asset detail load failed for {id}: {e}"))
                .ok()
        }
    });
    // SPEC-13.7.1: GET /assets/{id}/relationships.
    let id_for_rel = props.id.clone();
    let rel_resource = use_resource(move || {
        let id = id_for_rel.clone();
        async move {
            // SPEC-13.6.3: read inside the async closure.
            let _gen = crate::hooks::fetch::active_tenant_generation();
            crate::hooks::fetch::list_or_empty(
                "asset relationship",
                crate::hooks::fetch::api::get_all_authed::<RemoteRelationship>(&format!(
                    "/assets/{id}/relationships"
                ))
                .await,
            )
        }
    });
    // SPEC-13.7.1, SPEC-13.4.7: GET /assets/{id}/configuration-items, the
    // secret-free summary list (distinct from the audited reveal below).
    let id_for_cfg = props.id.clone();
    let cfg_resource = use_resource(move || {
        let id = id_for_cfg.clone();
        async move {
            let _gen = crate::hooks::fetch::active_tenant_generation();
            crate::hooks::fetch::list_or_empty(
                "asset configuration item",
                crate::hooks::fetch::api::get_all_authed::<ConfigSummary>(&format!(
                    "/assets/{id}/configuration-items"
                ))
                .await,
            )
        }
    });
    // SPEC-13.7.1, SPEC-13.4.7: GET /assets/{id}/credentials, the
    // secret-free summary list (distinct from the audited reveal below).
    let id_for_cred = props.id.clone();
    let cred_resource = use_resource(move || {
        let id = id_for_cred.clone();
        async move {
            let _gen = crate::hooks::fetch::active_tenant_generation();
            crate::hooks::fetch::list_or_empty(
                "asset credential",
                crate::hooks::fetch::api::get_all_authed::<CredSummary>(&format!(
                    "/assets/{id}/credentials"
                ))
                .await,
            )
        }
    });
    let id_for_audit = props.id.clone();
    // Surface the audit-log fetch outcome as `Result` so the
    // panel can render "Loading…", a real entry list, an empty-list state,
    // and a permission / network failure distinctly. Before, every failure
    // (including the 403 `RequireAdmin` gate on `/assets/{id}/audit-log`
    // that a non-admin role hits) was silently collapsed into the
    // `unwrap_or_default()` empty branch, which rendered as "No history
    // yet" - the QA report's "Change history does not work at all". The
    // sibling single-tenancy admin floor stops most users from
    // hitting that gate, but this distinguishes the remaining failure
    // cases (network drop, future role downgrade) from a genuinely-empty
    // audit log.
    // SPEC-13.1.4, SPEC-13.7.1: GET /assets/{id}/audit-log.
    // SPEC-13.5.2: the audit panel independently tracks Loading, Ready and
    // Failed states rather than collapsing a failure into an empty history.
    let audit_resource: Resource<Result<Vec<AuditEntry>, String>> = use_resource(move || {
        let id = id_for_audit.clone();
        async move {
            let _gen = crate::hooks::fetch::active_tenant_generation();
            crate::hooks::fetch::api::get_all_authed::<AuditEntry>(&format!(
                "/assets/{id}/audit-log"
            ))
            .await
        }
    });
    // Tickets that reference this asset. Server-side filter on
    // `asset_id` was added in the same change; per_page=50 keeps the
    // payload one round trip without pagination UI since the typical
    // asset has only a handful of related tickets.
    // SPEC-13.1.4, SPEC-13.7.1: the Related Tickets panel's GET
    // /tickets?asset_id={id}.
    let id_for_tickets = props.id.clone();
    let tickets_resource = use_resource(move || {
        let id = id_for_tickets.clone();
        async move {
            let _gen = crate::hooks::fetch::active_tenant_generation();
            crate::hooks::fetch::list_or_empty(
                "asset related ticket",
                crate::hooks::fetch::api::get_authed::<Paginated<RelatedTicket>>(&format!(
                    "/tickets?asset_id={id}&per_page=50"
                ))
                .await
                .map(|p| p.data),
            )
        }
    });
    // Shared asset-types cache, not a per-page fetch.
    let types_resource = crate::hooks::use_asset_types(true);
    // Shared roster cache, not a per-page fetch.
    let users_resource = crate::hooks::use_user_roster(true);

    // The edit modal's "Issued to" picker needs a signal
    // for the asset's company (declared early so the contact resource
    // can key on it) and the resource itself. Both live outside the
    // modal body because the resource must survive across renders.
    let e_company_id = use_signal(String::new);
    let edit_contacts_resource = use_resource(move || {
        let company_id = e_company_id.read().clone();
        async move {
            if company_id.trim().is_empty() {
                return Vec::<ContactOpt>::new();
            }
            #[cfg(feature = "app")]
            {
                let _gen = crate::hooks::fetch::active_tenant_generation();
                // Use the paging helper that stops on a
                // short page; a bare `per_page=200` is at or above
                // the server's hard cap of 100, so a full first page
                // reads as "complete list" when it may be truncated.
                // `get_all_authed` reads every page and concatenates.
                crate::hooks::fetch::api::get_all_authed::<ContactOpt>(&format!(
                    "/contacts?company_id={company_id}"
                ))
                .await
                .inspect_err(|e| tracing::warn!("asset-edit contact list failed: {e}"))
                .unwrap_or_default()
            }
            #[cfg(not(feature = "app"))]
            {
                Vec::new()
            }
        }
    });

    // On-demand audited reveals, keyed by item id. A per-id error map
    // sits beside each store so a refused reveal (403 after an audit
    // deny, 404 on a deleted row, network drop) surfaces its reason
    // inline instead of being swallowed.
    // SPEC-13.4.7: reveal failures and Hide are surfaced in the card.
    let revealed_creds = use_signal(HashMap::<uuid::Uuid, RevealedCred>::new);
    let reveal_cred_errors = use_signal(HashMap::<uuid::Uuid, String>::new);
    let revealed_cfgs = use_signal(HashMap::<uuid::Uuid, String>::new);
    let reveal_cfg_errors = use_signal(HashMap::<uuid::Uuid, String>::new);

    // Edit state. `editing` drives the modal; the field signals are
    // populated from the loaded asset when the user opens it.
    let mut editing = use_signal(|| false);
    let mut e_name = use_signal(String::new);
    let mut e_type = use_signal(String::new);
    let mut e_status = use_signal(String::new);
    let mut e_manufacturer = use_signal(String::new);
    let mut e_model = use_signal(String::new);
    let mut e_serial = use_signal(String::new);
    let mut e_warranty = use_signal(String::new);
    let mut e_purchase = use_signal(String::new);
    // ITIL CI lifecycle stage. Free-text so a tenant can
    // coin a stage; placeholder + help text surface the standard set.
    let mut e_itil_stage = use_signal(String::new);
    // CMDB expansion fields. Every one is optional on the
    // wire so an empty signal means "do not change"; the body
    // serialiser converts the empty string to a JSON null which the
    // server `COALESCE`s on the UPDATE.
    let mut e_assigned_user = use_signal(String::new);
    // An asset is issued either to a staff user OR to a
    // contact of its company; the server (PR #1077) carries both
    // `assigned_user_id` and `contact_id`, mutually exclusive in
    // practice. `e_assigned_mode` is the radio-driven mode selector;
    // `e_contact` holds the chosen contact id when mode is "contact".
    // `e_company_id` carries the asset's company so the contact list is
    // scoped. Switching the mode clears the id for the other side so a
    // save sends exactly one of the two.
    let mut e_assigned_mode = use_signal(|| "staff".to_string());
    let mut e_contact = use_signal(String::new);
    // `e_company_id` is declared earlier in the function so the contacts
    // resource can key on it; re-bind it mutable here so `open_edit` can
    // seed it from the row's `company_id` when the modal opens.
    let mut e_company_id = e_company_id;
    let mut e_ip = use_signal(String::new);
    let mut e_hostname = use_signal(String::new);
    let mut e_mac = use_signal(String::new);
    let mut e_installed = use_signal(String::new);
    let mut e_department = use_signal(String::new);
    let mut e_in_transit = use_signal(String::new);
    let mut e_submitting = use_signal(|| false);
    let mut e_error = use_signal(String::new);
    // Per-field inline error slots so the edit modal reports every
    // validation failure at once (matching the New Asset form).
    let mut e_name_err = use_signal(String::new);
    let mut e_serial_err = use_signal(String::new);
    let mut e_manufacturer_err = use_signal(String::new);
    let mut e_model_err = use_signal(String::new);
    let id_for_save = props.id.clone();

    // Detail-page Delete, wired to the existing
    // `DELETE /assets/{id}` endpoint (parity with Company/Contract).
    let navigator = use_navigator();
    let mut deleting = use_signal(|| false);
    let id_for_delete = props.id.clone();

    // The Delete button opens the styled ConfirmDialog; the
    // actual DELETE fires from `on_confirm_delete` when confirmed.
    let mut confirming_delete = use_signal(|| false);
    // The server's reason for refusing this delete.
    let mut delete_error = use_signal(String::new);

    // add/remove asset credentials. The vault endpoints support
    // create (`POST /assets/{id}/credentials`) and delete
    // (`DELETE /credentials/{id}`); there is no update endpoint, so a
    // credential is add/remove only (to change one, remove it and add a new
    // one). `cred_adding` drives the add modal; `confirming_cred_delete` holds
    // the id of the credential pending a delete confirmation.
    let mut cred_adding = use_signal(|| false);
    let mut nc_name = use_signal(String::new);
    let mut nc_type = use_signal(String::new);
    let mut nc_username = use_signal(String::new);
    let mut nc_password = use_signal(String::new);
    let mut nc_url = use_signal(String::new);
    let mut nc_notes = use_signal(String::new);
    let mut nc_submitting = use_signal(|| false);
    let mut nc_name_err = use_signal(String::new);
    let mut nc_type_err = use_signal(String::new);
    let mut nc_username_err = use_signal(String::new);
    let mut nc_password_err = use_signal(String::new);
    let mut nc_error = use_signal(String::new);
    let id_for_cred_add = props.id.clone();

    let mut confirming_cred_delete = use_signal(|| Option::<uuid::Uuid>::None);
    let mut cred_deleting = use_signal(|| false);
    // The server's reason for refusing this removal.
    let mut cred_delete_error = use_signal(String::new);

    // add/remove asset relationships. The server exposes create
    // (`POST /assets/{id}/relationships`) and delete
    // (`DELETE /asset-relationships/{id}`); there is no update endpoint, so a
    // relationship is add/remove only (to change one, remove it and add a new
    // one), mirroring the credentials flow. `rel_adding` drives the
    // add modal; `confirming_rel_delete` holds the id of the relationship
    // pending a delete confirmation.
    let mut rel_adding = use_signal(|| false);
    let mut nr_child_id = use_signal(String::new);
    let mut nr_child_name = use_signal(String::new);
    let mut nr_type = use_signal(String::new);
    let mut nr_submitting = use_signal(|| false);
    let mut nr_child_err = use_signal(String::new);
    let mut nr_type_err = use_signal(String::new);
    let mut nr_error = use_signal(String::new);
    let id_for_rel_add = props.id.clone();

    let mut confirming_rel_delete = use_signal(|| Option::<uuid::Uuid>::None);
    let mut rel_deleting = use_signal(|| false);
    // The server's reason for refusing this removal.
    let mut rel_delete_error = use_signal(String::new);

    // SPEC-13.6.5: ignore a second submit while a prior delete is in flight.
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
                let path = format!("/assets/{id}");
                // Report the refusal instead of discarding it. The
                // old `.is_ok()` closed the dialog on failure and said nothing,
                // so a server that declined and a button that did nothing
                // looked identical.
                // SPEC-13.5.5, SPEC-13.7.1: DELETE /assets/{id}; surface the
                // server's refusal reason rather than closing silently.
                match crate::hooks::fetch::api::delete_authed(&path).await {
                    Ok(()) => {
                        crate::hooks::toast::push_toast(
                            crate::components::AlertType::Success,
                            "Asset deleted.",
                        );
                        confirming_delete.set(false);
                        navigator.push(Route::AssetList {});
                    }
                    Err(err) => delete_error.set(err),
                }
            }
            deleting.set(false);
        });
    };

    let snapshot = asset_resource.read_unchecked().clone();
    let is_loading = snapshot.is_none();
    // The primary asset fetch resolved but failed (Some(None)),
    // distinct from still-loading (None) and from a real asset (Some(Some)).
    let fetch_failed = matches!(&snapshot, Some(None));
    let asset = snapshot.flatten();
    let relationships = rel_resource.read_unchecked().clone().unwrap_or_default();
    let config_items = cfg_resource.read_unchecked().clone().unwrap_or_default();
    let credentials = cred_resource.read_unchecked().clone().unwrap_or_default();
    // Project the audit Resource into a three-way render state:
    // `Loading` (resource still in flight), `Ready(Vec)` (fetched - may be
    // empty), `Err(String)` (fetch failed - render a recoverable message,
    // not a misleading "No history yet").
    let audit_state: AuditPanelState = match audit_resource.read_unchecked().as_ref() {
        None => AuditPanelState::Loading,
        Some(Ok(items)) => AuditPanelState::Ready(items.clone()),
        Some(Err(e)) => AuditPanelState::Failed(e.clone()),
    };
    let related_tickets = tickets_resource
        .read_unchecked()
        .clone()
        .unwrap_or_default();
    let types = types_resource.read_unchecked().clone().unwrap_or_default();
    let users = users_resource.read_unchecked().clone().unwrap_or_default();

    // "Edited" marker: only when the asset has actually changed since
    // creation (updated_at strictly after created_at). The who/when comes
    // from the most recent audit entry, which `update_asset` writes.
    let was_edited = match (
        asset.as_ref().and_then(|a| a.created_at.as_ref()),
        asset.as_ref().and_then(|a| a.updated_at.as_ref()),
    ) {
        (Some(c), Some(u)) => u > c,
        _ => false,
    };
    let edited_label = if was_edited {
        // Read the most recent audit entry through the new
        // `AuditPanelState`. `Failed` and `Loading` fall through to
        // `None` so the "Edited by X" label is hidden rather than
        // wrong - the panel itself shows the real failure.
        let latest = match &audit_state {
            AuditPanelState::Ready(items) => items.first(),
            _ => None,
        };
        latest.map(|e| {
            let who = audit_actor(&users, e);
            let when = fmt_datetime(&e.performed_at, pref.as_deref(), tz);
            let when_iso = e.performed_at.clone().unwrap_or_default();
            let who_class = if who.is_system() {
                "text-subtle italic"
            } else {
                ""
            };
            let who_text = who.text().to_string();
            let who_tooltip = who.tooltip().unwrap_or_default().to_string();
            rsx! {
                "Edited "
                time { datetime: "{when_iso}", "{when}" }
                " by "
                span { class: "{who_class}", title: "{who_tooltip}", "{who_text}" }
            }
        })
    } else {
        None
    };

    let header_title = match asset.as_ref() {
        Some(a) if !a.name.trim().is_empty() => a.name.clone(),
        Some(_) => format!("Asset {}", props.id),
        None if is_loading => "Loading…".to_string(),
        None => "Asset".to_string(),
    };
    use_page_title(&header_title);

    // A failed primary load while the server is flagged down is an
    // outage, not a missing asset - render the honest unavailable state (which
    // keeps the nav + banner) instead of the "Could not load this asset"
    // notice. A fetch that fails while still reachable (a 404 / 4xx) keeps that
    // inline notice below. `can_mutate` disables the write controls while down.
    let reachable = crate::hooks::use_server_reachable();
    let can_mutate = crate::hooks::use_can_mutate();
    let auth = crate::hooks::use_auth();
    let can_write = use_memo(move || auth.read().can_write());
    if fetch_failed && !reachable {
        return rsx! {
            crate::components::ContentUnavailable { title: "Asset".to_string() }
        };
    }

    rsx! {
        if can_write() {
            crate::components::ConfirmDialog {
                open: confirming_delete(),
                title: "Delete asset".to_string(),
                message: "Delete this asset? This cannot be undone.".to_string(),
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
        }
        PageHeader {
            title: "{header_title}",
            subtitle: "Configuration item",
            // A route back to the list, matching ContractDetailPage.
            // AssetNewPage already carried one; the detail page was
            // missed in that pass.
            breadcrumbs: rsx! {
                crate::components::Breadcrumbs {
                    items: crate::components::detail_breadcrumbs("Assets", Route::AssetList {}, &header_title),
                }
            },
            actions: rsx! {
                if can_write() {
                    // SPEC-13.1.4: the "Report an issue" action, gated on
                    // `assets:report_issue` above.
                    if can_report_issue {
                        Button {
                            variant: ButtonVariant::Secondary,
                            // Block issue reporting while the server is down.
                            // SPEC-13.4.9: disable while the server is unreachable.
                            disabled: !can_mutate,
                            title: (!can_mutate).then(|| "Can't report an issue while the server is unreachable".to_string()),
                            onclick: move |_| {
                                report_summary.set(String::new());
                                report_description.set(String::new());
                                report_summary_error.set(String::new());
                                report_description_error.set(String::new());
                                report_error.set(String::new());
                                show_report.set(true);
                            },
                            "Report an issue"
                        }
                    }
                    Button {
                        variant: ButtonVariant::Danger,
                        loading: *deleting.read(),
                        // Block delete while the server is down.
                        // SPEC-13.4.9: disable while the server is unreachable.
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
            },
        }

        if is_loading {
            crate::components::DetailSkeleton {}
        } else if asset.is_none() {
            Card {
                ErrorBanner { "Could not load this asset." }
            }
        } else {
            {
                let a = asset.clone().unwrap();
                let (status_variant, status_label) = asset_status_badge(&a.status);
                let tname = a
                    .asset_type_id
                    .and_then(|tid| types.iter().find(|t| t.id == tid))
                    .map(|t| t.name.clone())
                    .unwrap_or_else(|| "-".to_string());
                let company = asset_company("assets.detail_company", &a);
                let cname = company.text(NO_COMPANY).to_string();
                let cname_title = company.tooltip().map(str::to_string);
                let dash = || "-".to_string();
                let manufacturer = a.manufacturer.clone().unwrap_or_else(dash);
                let model = a.model.clone().unwrap_or_else(dash);
                let serial = a.serial_number.clone().unwrap_or_else(dash);
                let tag = a.asset_tag.clone().unwrap_or_else(dash);
                let warranty = fmt_date(&a.warranty_expiry);
                let warranty_iso = a.warranty_expiry.clone().unwrap_or_default();
                // Derive a "Needs refresh" cue from the warranty
                // date. Expired (date < today) is "Expired"; within 30 days
                // is "Expires soon". Both signal a refresh / replacement
                // candidate without an admin having to spreadsheet-sweep
                // the asset list manually. Threshold is hardcoded at 30
                // days for now; future config-driven threshold is the
                // documented next step on the ticket.
                let warranty_status = warranty_refresh_status(&a.warranty_expiry);
                let purchased = fmt_date(&a.purchase_date);
                let purchased_iso = a.purchase_date.clone().unwrap_or_default();
                // Snapshot used to seed the edit form when opened.
                let a_edit = a.clone();
                let open_edit = move |_| {
                    e_name.set(a_edit.name.clone());
                    e_type
                        .set(a_edit.asset_type_id.map(|t| t.to_string()).unwrap_or_default());
                    e_status.set(a_edit.status.clone());
                    e_manufacturer.set(a_edit.manufacturer.clone().unwrap_or_default());
                    e_model.set(a_edit.model.clone().unwrap_or_default());
                    e_serial.set(a_edit.serial_number.clone().unwrap_or_default());
                    e_warranty.set(a_edit.warranty_expiry.clone().unwrap_or_default());
                    e_purchase.set(a_edit.purchase_date.clone().unwrap_or_default());
                    e_itil_stage.set(a_edit.itil_lifecycle_stage.clone().unwrap_or_default());
                    // Seed the CMDB expansion fields.
                    e_assigned_user.set(
                        a_edit
                            .assigned_user_id
                            .map(|u| u.to_string())
                            .unwrap_or_default(),
                    );
                    // Seed the "Issued to" mode from the row.
                    // A row with `contact_id` set opens on Contact; everything
                    // else opens on Staff (including a Staff row and an
                    // unassigned row, both edited through the staff picker).
                    e_contact.set(
                        a_edit
                            .contact_id
                            .map(|c| c.to_string())
                            .unwrap_or_default(),
                    );
                    e_assigned_mode.set(
                        if a_edit.contact_id.is_some() { "contact" } else { "staff" }.to_string(),
                    );
                    e_company_id.set(
                        a_edit
                            .company_id
                            .map(|c| c.to_string())
                            .unwrap_or_default(),
                    );
                    e_ip.set(a_edit.ip_address.clone().unwrap_or_default());
                    e_hostname.set(a_edit.hostname.clone().unwrap_or_default());
                    e_mac.set(a_edit.mac_address.clone().unwrap_or_default());
                    e_installed.set(a_edit.installed_date.clone().unwrap_or_default());
                    e_department.set(a_edit.department.clone().unwrap_or_default());
                    e_in_transit.set(
                        a_edit
                            .in_transit_ticket_id
                            .map(|t| t.to_string())
                            .unwrap_or_default(),
                    );
                    e_error.set(String::new());
                    editing.set(true);
                };
                let edited_marker = edited_label.clone();
                rsx! {
                    div { class: "grid grid-cols-1 @5xl:grid-cols-3 gap-6",
                        // Main content
                        div { class: "@5xl:col-span-2 space-y-6",
                            Card {
                                title: "Asset Information",
                                actions: rsx! {
                                    if can_write() {
                                        Button {
                                            variant: ButtonVariant::Secondary,
                                            // Block edit while the server is down.
                                            disabled: !can_mutate,
                                            title: (!can_mutate).then(|| "Can't edit while the server is unreachable".to_string()),
                                            onclick: open_edit,
                                            PencilIcon { size: IconSize::Small, class: "mr-1.5".to_string() }
                                            "Edit"
                                        }
                                    }
                                },
                                if let Some(marker) = edited_marker {
                                    p { class: "text-xs text-subtle italic mb-3", {marker} }
                                }
                                dl { class: "grid grid-cols-1 sm:grid-cols-2 gap-4",
                                    div {
                                        dt { class: "text-sm text-muted", "Type" }
                                        dd { class: "mt-1", "{tname}" }
                                    }
                                    div {
                                        dt { class: "text-sm text-muted", "Company" }
                                        dd { class: "mt-1", title: cname_title.clone(), "{cname}" }
                                    }
                                    div {
                                        dt { class: "text-sm text-muted", "Manufacturer" }
                                        dd { class: "mt-1", "{manufacturer}" }
                                    }
                                    div {
                                        dt { class: "text-sm text-muted", "Model" }
                                        dd { class: "mt-1", "{model}" }
                                    }
                                    div {
                                        dt { class: "text-sm text-muted", "Serial Number" }
                                        dd { class: "mt-1 font-mono text-sm", "{serial}" }
                                    }
                                    div {
                                        dt { class: "text-sm text-muted", "Asset Tag" }
                                        dd { class: "mt-1 font-mono text-sm", "{tag}" }
                                    }
                                    // CMDB expansion fields. Each
                                    // renders only when populated so an
                                    // older asset that pre-dates the
                                    // migration does not show a row of
                                    // empty "-" placeholders.
                                    // The row renders either the contact
                                    // name (an asset issued to a client contact) or
                                    // the staff name, whichever the server resolved.
                                    // Nothing when neither is set, matching the "no
                                    // empty placeholders" rule above.
                                    if let Some(name) = a
                                        .contact_name
                                        .clone()
                                        .or_else(|| a.assigned_user_name.clone())
                                        .filter(|s| !s.trim().is_empty())
                                    {
                                        div {
                                            dt { class: "text-sm text-muted", "Issued to" }
                                            dd { class: "mt-1", "{name}" }
                                        }
                                    }
                                    if let Some(host) = a.hostname.clone().filter(|s| !s.trim().is_empty()) {
                                        div {
                                            dt { class: "text-sm text-muted", "Hostname" }
                                            dd { class: "mt-1 font-mono text-sm", "{host}" }
                                        }
                                    }
                                    if let Some(ip) = a.ip_address.clone().filter(|s| !s.trim().is_empty()) {
                                        div {
                                            dt { class: "text-sm text-muted", "IP address" }
                                            dd { class: "mt-1 font-mono text-sm", "{ip}" }
                                        }
                                    }
                                    if let Some(mac) = a.mac_address.clone().filter(|s| !s.trim().is_empty()) {
                                        div {
                                            dt { class: "text-sm text-muted", "MAC address" }
                                            dd { class: "mt-1 font-mono text-sm", "{mac}" }
                                        }
                                    }
                                    if let Some(dept) = a.department.clone().filter(|s| !s.trim().is_empty()) {
                                        div {
                                            dt { class: "text-sm text-muted", "Department" }
                                            dd { class: "mt-1", "{dept}" }
                                        }
                                    }
                                    if let Some(installed) = a.installed_date.as_ref().filter(|s| !s.trim().is_empty()) {
                                        {
                                            let installed_label = fmt_date(&Some(installed.clone()));
                                            rsx! {
                                                div {
                                                    dt { class: "text-sm text-muted", "Installed" }
                                                    dd { class: "mt-1", time { datetime: "{installed}", "{installed_label}" } }
                                                }
                                            }
                                        }
                                    }
                                    if let Some(ticket_id) = a.in_transit_ticket_id {
                                        {
                                            let tid = ticket_id.to_string();
                                            rsx! {
                                                div {
                                                    dt { class: "text-sm text-muted", "In-transit ticket" }
                                                    dd { class: "mt-1",
                                                        Link {
                                                            to: Route::TicketDetail { id: tid.clone() },
                                                            class: "text-accent hover:opacity-90 font-mono text-sm",
                                                            "{tid}"
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }

                            // Relationships (add/remove UI,
                            // mirroring the Credentials card below).
                            Card {
                                title: "Relationships",
                                actions: rsx! {
                                    if can_write() {
                                        Button {
                                            variant: ButtonVariant::Secondary,
                                            // Block adding while the server is down.
                                            disabled: !can_mutate,
                                            title: (!can_mutate).then(|| "Can't add a relationship while the server is unreachable".to_string()),
                                            onclick: move |_| {
                                                nr_child_id.set(String::new());
                                                nr_child_name.set(String::new());
                                                nr_type.set(String::new());
                                                nr_child_err.set(String::new());
                                                nr_type_err.set(String::new());
                                                nr_error.set(String::new());
                                                rel_adding.set(true);
                                            },
                                            PlusIcon { size: IconSize::Small, class: "mr-1.5".to_string() }
                                            "Add"
                                        }
                                    }
                                },
                                if relationships.is_empty() {
                                    p { class: "text-sm text-subtle italic", "No relationships." }
                                } else {
                                    div { class: "space-y-2",
                                        for r in relationships.iter() {
                                            {
                                                let rid = r.id;
                                                let child = r
                                                    .child_asset_id
                                                    .map(|c| c.to_string())
                                                    .unwrap_or_default();
                                                rsx! {
                                                    div { class: "flex items-center justify-between p-2 bg-surface-2 rounded gap-3",
                                                        div { class: "flex items-center gap-2 min-w-0",
                                                            Badge { variant: BadgeVariant::Blue, "{r.relationship_type}" }
                                                            if !child.is_empty() {
                                                                Link {
                                                                    to: Route::AssetDetail { id: child.clone() },
                                                                    class: "text-sm text-accent hover:opacity-90 font-mono truncate",
                                                                    "{child}"
                                                                }
                                                            }
                                                        }
                                                        if let Some(rid) = rid {
                                                            if can_write() {
                                                                Button {
                                                                    variant: ButtonVariant::Danger,
                                                                    // Block removal while the server is down.
                                                                    // SPEC-13.4.9: disable while the server is unreachable.
                                                                    disabled: !can_mutate,
                                                                    title: (!can_mutate).then(|| "Can't remove a relationship while the server is unreachable".to_string()),
                                                                    onclick: move |_| confirming_rel_delete.set(Some(rid)),
                                                                    TrashIcon { size: IconSize::Small }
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

                            // Tickets that reference this
                            // asset. Click-through to the ticket
                            // detail page; the asset detail and the
                            // ticket detail both surface the link
                            // (bidirectional).
                            Card { title: "Related Tickets",
                                if related_tickets.is_empty() {
                                    p { class: "text-sm text-subtle italic", "No related tickets." }
                                } else {
                                    div { class: "space-y-2",
                                        for t in related_tickets.iter() {
                                            {
                                                let tid = t.id.to_string();
                                                let number = t.ticket_number.clone();
                                                let title = t.title.clone();
                                                let status_name = t.status.name.clone();
                                                let priority_name = t.priority.name.clone();
                                                rsx! {
                                                    div { class: "flex items-center justify-between p-2 bg-surface-2 rounded gap-3",
                                                        div { class: "min-w-0 flex-1",
                                                            Link {
                                                                to: Route::TicketDetail { id: tid.clone() },
                                                                class: "text-sm font-medium text-accent hover:opacity-90",
                                                                if !number.is_empty() {
                                                                    span { class: "font-mono mr-2", "{number}" }
                                                                }
                                                                span { "{title}" }
                                                            }
                                                        }
                                                        div { class: "flex items-center gap-2 shrink-0",
                                                            if !priority_name.is_empty() {
                                                                Badge { variant: BadgeVariant::Gray, "{priority_name}" }
                                                            }
                                                            if !status_name.is_empty() {
                                                                Badge { variant: BadgeVariant::Blue, "{status_name}" }
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }

                            // Configuration items are crypto-vault
                            // secrets surfaced on demand through the audited
                            // `GET /configuration-items/{id}` reveal, exactly
                            // like the Credentials card below. The server
                            // exposes no create / edit / delete route for them,
                            // so this card is intentionally reveal-only: no
                            // add/edit/delete affordance is offered here.
                            Card { title: "Configuration Items",
                                if config_items.is_empty() {
                                    p { class: "text-sm text-subtle italic", "No configuration items." }
                                } else {
                                    div { class: "space-y-2",
                                        for ci in config_items.iter() {
                                            {
                                                let cid = ci.id;
                                                let category = ci.category.clone().unwrap_or_default();
                                                let revealed = revealed_cfgs.read().get(&cid).cloned();
                                                let reveal_error = reveal_cfg_errors.read().get(&cid).cloned();
                                                // SPEC-13.4.7, SPEC-13.7.1: the audited
                                                // configuration-item reveal endpoint,
                                                // fetched only on explicit reveal click.
                                                let path = format!("/configuration-items/{cid}");
                                                let mut store = revealed_cfgs;
                                                let mut err_store = reveal_cfg_errors;
                                                let is_revealed = revealed.is_some();
                                                rsx! {
                                                    div { class: "flex items-center justify-between p-2 bg-surface-2 rounded gap-3",
                                                        div { class: "min-w-0",
                                                            p { class: "font-medium text-sm text-content", "{ci.name}" }
                                                            if !category.is_empty() {
                                                                p { class: "text-xs text-muted", "{category}" }
                                                            }
                                                            if let Some(val) = revealed {
                                                                p { class: "font-mono text-sm text-content break-all mt-1", "{val}" }
                                                            }
                                                            if let Some(err) = reveal_error {
                                                                p { class: "mt-1 text-xs text-red-600 dark:text-red-400", "Reveal failed: {err}" }
                                                            }
                                                        }
                                                        if is_revealed {
                                                            Button {
                                                                variant: ButtonVariant::Secondary,
                                                                // Clear the plaintext from memory
                                                                // so an open tab left on an idle
                                                                // workstation does not keep the
                                                                // secret in reach.
                                                                onclick: move |_| {
                                                                    store.write().remove(&cid);
                                                                    err_store.write().remove(&cid);
                                                                },
                                                                "Hide"
                                                            }
                                                        } else {
                                                            Button {
                                                                variant: ButtonVariant::Secondary,
                                                                onclick: move |_| {
                                                                    let path = path.clone();
                                                                    spawn(async move {
                                                                        #[cfg(feature = "app")]
                                                                        match crate::hooks::fetch::api::get_authed_any_typed::<RevealedConfig>(&path).await {
                                                                            Ok(c) => {
                                                                                store.write().insert(cid, c.value);
                                                                                err_store.write().remove(&cid);
                                                                            }
                                                                            Err(e) => {
                                                                                err_store.write().insert(cid, e.user_message());
                                                                            }
                                                                        }
                                                                    });
                                                                },
                                                                "Reveal"
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }

                            // Credentials (reveal on demand)
                            Card {
                                title: "Credentials",
                                actions: rsx! {
                                    if can_write() {
                                        Button {
                                            variant: ButtonVariant::Secondary,
                                            // Block adding a credential while the server is down.
                                            disabled: !can_mutate,
                                            title: (!can_mutate).then(|| "Can't add a credential while the server is unreachable".to_string()),
                                            onclick: move |_| {
                                                nc_name.set(String::new());
                                                nc_type.set(String::new());
                                                nc_username.set(String::new());
                                                nc_password.set(String::new());
                                                nc_url.set(String::new());
                                                nc_notes.set(String::new());
                                                nc_name_err.set(String::new());
                                                nc_error.set(String::new());
                                                cred_adding.set(true);
                                            },
                                            PlusIcon { size: IconSize::Small, class: "mr-1.5".to_string() }
                                            "Add"
                                        }
                                    }
                                },
                                if credentials.is_empty() {
                                    p { class: "text-sm text-subtle italic", "No credentials." }
                                } else {
                                    div { class: "space-y-2",
                                        for cr in credentials.iter() {
                                            {
                                                let crid = cr.id;
                                                let url = cr.url.clone().unwrap_or_default();
                                                let revealed = revealed_creds.read().get(&crid).cloned();
                                                let reveal_error = reveal_cred_errors.read().get(&crid).cloned();
                                                // SPEC-13.4.7, SPEC-13.7.1: the audited
                                                // credential reveal endpoint, fetched
                                                // only on explicit reveal click.
                                                let path = format!("/credentials/{crid}");
                                                let mut store = revealed_creds;
                                                let mut err_store = reveal_cred_errors;
                                                let is_revealed = revealed.is_some();
                                                rsx! {
                                                    div { class: "p-2 bg-surface-2 rounded",
                                                        div { class: "flex items-center justify-between gap-3",
                                                            div { class: "min-w-0",
                                                                p { class: "font-medium text-sm text-content", "{cr.name}" }
                                                                p { class: "text-xs text-muted", "{cr.credential_type}" }
                                                                if !url.is_empty() {
                                                                    p { class: "text-xs text-muted break-all", "{url}" }
                                                                }
                                                            }
                                                            div { class: "flex items-center gap-2 shrink-0",
                                                                if is_revealed {
                                                                    Button {
                                                                        variant: ButtonVariant::Secondary,
                                                                        // Clear the plaintext from
                                                                        // memory so an idle tab
                                                                        // does not keep the secret
                                                                        // in reach.
                                                                        onclick: move |_| {
                                                                            store.write().remove(&crid);
                                                                            err_store.write().remove(&crid);
                                                                        },
                                                                        "Hide"
                                                                    }
                                                                } else {
                                                                    Button {
                                                                        variant: ButtonVariant::Secondary,
                                                                        onclick: move |_| {
                                                                            let path = path.clone();
                                                                            spawn(async move {
                                                                                #[cfg(feature = "app")]
                                                                                match crate::hooks::fetch::api::get_authed_any_typed::<RevealedCred>(&path).await {
                                                                                    Ok(c) => {
                                                                                        store.write().insert(crid, c);
                                                                                        err_store.write().remove(&crid);
                                                                                    }
                                                                                    Err(e) => {
                                                                                        err_store.write().insert(crid, e.user_message());
                                                                                    }
                                                                                }
                                                                            });
                                                                        },
                                                                        "Reveal"
                                                                    }
                                                                }
                                                                if can_write() {
                                                                    Button {
                                                                        variant: ButtonVariant::Danger,
                                                                        // Block credential removal while the server is down.
                                                                        disabled: !can_mutate,
                                                                        title: (!can_mutate).then(|| "Can't remove a credential while the server is unreachable".to_string()),
                                                                        onclick: move |_| confirming_cred_delete.set(Some(crid)),
                                                                        TrashIcon { size: IconSize::Small }
                                                                    }
                                                                }
                                                            }
                                                        }
                                                        if let Some(c) = revealed {
                                                            div { class: "mt-2 space-y-1 font-mono text-sm text-content break-all",
                                                                p { "user: {c.username}" }
                                                                p { "pass: {c.password}" }
                                                                if let Some(n) = c.notes.as_ref().filter(|s| !s.is_empty()) {
                                                                    p { class: "text-muted", "notes: {n}" }
                                                                }
                                                            }
                                                        }
                                                        if let Some(err) = reveal_error {
                                                            p { class: "mt-1 text-xs text-red-600 dark:text-red-400", "Reveal failed: {err}" }
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }

                        // Sidebar
                        div { class: "space-y-6",
                            Card { title: "Status",
                                div { class: "space-y-4",
                                    div { class: "flex justify-between items-center",
                                        span { class: "text-muted", "Status" }
                                        Badge { variant: status_variant, "{status_label}" }
                                    }
                                    // ITIL CI lifecycle
                                    // stage. Shown only when
                                    // populated so an asset that
                                    // pre-dates the column stays
                                    // visually clean.
                                    if let Some(stage) = a.itil_lifecycle_stage.clone().filter(|s| !s.trim().is_empty()) {
                                        div { class: "flex justify-between items-center",
                                            span { class: "text-muted", "Lifecycle" }
                                            Badge { variant: BadgeVariant::Gray, "{stage}" }
                                        }
                                    }
                                    div { class: "flex justify-between items-center",
                                        span { class: "text-muted", "Warranty" }
                                        div { class: "flex items-center gap-2",
                                            span { class: "font-medium",
                                                if warranty_iso.is_empty() {
                                                    "{warranty}"
                                                } else {
                                                    time { datetime: "{warranty_iso}", "{warranty}" }
                                                }
                                            }
                                            // Surface the refresh cue.
                                            match warranty_status {
                                                WarrantyRefreshStatus::Expired => rsx! {
                                                    Badge {
                                                        variant: BadgeVariant::Red,
                                                        "Needs refresh"
                                                    }
                                                },
                                                WarrantyRefreshStatus::ExpiringSoon => rsx! {
                                                    Badge {
                                                        variant: BadgeVariant::Yellow,
                                                        "Expires soon"
                                                    }
                                                },
                                                WarrantyRefreshStatus::Healthy
                                                | WarrantyRefreshStatus::Unknown => rsx! {},
                                            }
                                        }
                                    }
                                    div { class: "flex justify-between",
                                        span { class: "text-muted", "Purchased" }
                                        span { class: "font-medium",
                                            if purchased_iso.is_empty() {
                                                "{purchased}"
                                            } else {
                                                time { datetime: "{purchased_iso}", "{purchased}" }
                                            }
                                        }
                                    }
                                }
                            }

                            Card { title: "Change History",
                                match audit_state {
                                    AuditPanelState::Loading => rsx! {
                                        p { class: "text-sm text-subtle italic", "Loading…" }
                                    },
                                    AuditPanelState::Failed(ref e) => rsx! {
                                        // A real failure (403, network, etc.)
                                        // no longer rendered as "No history yet". The
                                        // user knows to retry; admins know the gate
                                        // applies.
                                        ErrorBanner { "Could not load change history." }
                                        p {
                                            class: "text-xs text-subtle mt-1",
                                            "{e}"
                                        }
                                    },
                                    AuditPanelState::Ready(ref audit) if audit.is_empty() => rsx! {
                                        p { class: "text-sm text-subtle italic", "No history yet." }
                                    },
                                    AuditPanelState::Ready(ref audit) => rsx! {
                                    div { class: "space-y-3 text-sm",
                                        for e in audit.iter().take(15) {
                                            {
                                                let who = audit_actor(&users, e);
                                                // The audit row carries no id of its own, so the
                                                // key is the timestamp it was written at.
                                                let key = e.performed_at.clone().unwrap_or_default();
                                                rsx! {
                                                    ChangeHistoryEntry {
                                                        key: "{key}",
                                                        headline: audit_headline(e),
                                                        who: who.text().to_string(),
                                                        who_tooltip: who.tooltip().unwrap_or_default().to_string(),
                                                        who_muted: who.is_system(),
                                                        when: fmt_datetime(&e.performed_at, pref.as_deref(), tz),
                                                        when_iso: e.performed_at.clone().unwrap_or_default(),
                                                        changes: change_lines(e),
                                                    }
                                                }
                                            }
                                        }
                                    }
                                    },
                                }
                            }
                        }
                    }
                }
            }
        }

        // Edit modal.
        {
            let mut asset_res = asset_resource;
            let mut audit_res = audit_resource;
            // SPEC-13.2.1: the five asset-status options, for the edit form.
            let status_opts = vec![
                SelectOption::new("active", "Active"),
                SelectOption::new("in_stock", "In Stock"),
                SelectOption::new("in_repair", "In Repair"),
                SelectOption::new("retired", "Retired"),
                SelectOption::new("inactive", "Inactive"),
            ];
            let type_opts: Vec<SelectOption> = types
                .iter()
                .map(|t| SelectOption::new(t.id.to_string(), t.name.clone()))
                .collect();
            let save_id = id_for_save.clone();
            // SPEC-13.6.5: ignore a second submit while a prior save is in flight.
            let on_save = move |_| {
                if e_submitting() {
                    return;
                }
                let save_id = save_id.clone();
                spawn(async move {
                    // Mirror the create-form validation:
                    // reject a blank or over-long name and over-long optional
                    // fields before the PUT. Validate all of them and
                    // report every failure at once in its own inline slot, then
                    // focus the first invalid field.
                    // SPEC-13.5.3: name required+255 cap; manufacturer, model
                    // and serial number each capped at 255.
                    e_name_err.set(String::new());
                    e_serial_err.set(String::new());
                    e_manufacturer_err.set(String::new());
                    e_model_err.set(String::new());
                    let mut guard = FormGuard::new();
                    let name_res = validate_asset_name(&e_name());
                    if let Err(msg) = &name_res {
                        e_name_err.set(msg.clone());
                        guard.note_invalid(Some("edit-name"));
                    }
                    if let Err(msg) =
                        validate_asset_optional(&e_serial(), "Serial number", ASSET_SERIAL_MAX)
                    {
                        e_serial_err.set(msg);
                        guard.note_invalid(Some("edit-serial"));
                    }
                    if let Err(msg) = validate_asset_optional(
                        &e_manufacturer(),
                        "Manufacturer",
                        ASSET_MANUFACTURER_MAX,
                    ) {
                        e_manufacturer_err.set(msg);
                        guard.note_invalid(Some("edit-manufacturer"));
                    }
                    if let Err(msg) =
                        validate_asset_optional(&e_model(), "Model", ASSET_MODEL_MAX)
                    {
                        e_model_err.set(msg);
                        guard.note_invalid(Some("edit-model"));
                    }
                    if guard.blocked() {
                        return;
                    }
                    let asset_name = name_res.expect("name validated above");
                    e_submitting.set(true);
                    e_error.set(String::new());
                    let mut body = serde_json::Map::new();
                    body.insert("name".into(), serde_json::json!(asset_name));
                    body.insert("asset_type_id".into(), serde_json::json!(opt_str(&e_type())));
                    body.insert("status".into(), serde_json::json!(e_status()));
                    body.insert(
                        "manufacturer".into(),
                        serde_json::json!(opt_str(&e_manufacturer())),
                    );
                    body.insert("model".into(), serde_json::json!(opt_str(&e_model())));
                    body.insert("serial_number".into(), serde_json::json!(opt_str(&e_serial())));
                    body.insert(
                        "warranty_expiry".into(),
                        serde_json::json!(opt_str(&e_warranty())),
                    );
                    body.insert(
                        "purchase_date".into(),
                        serde_json::json!(opt_str(&e_purchase())),
                    );
                    // ITIL CI lifecycle stage. Free-text
                    // so a tenant can coin a stage; the server
                    // takes it verbatim and renders it on the
                    // detail page beside Status.
                    body.insert(
                        "itil_lifecycle_stage".into(),
                        serde_json::json!(opt_str(&e_itil_stage())),
                    );
                    // CMDB expansion fields. UUID-shaped
                    // fields parse to JSON null when the signal
                    // is empty so the server clears the column;
                    // a malformed UUID is sent verbatim so the
                    // server validator surfaces the 422 instead
                    // of the client silently swallowing it.
                    // Send both ids, mutually exclusive by mode.
                    // Staff mode sends `assigned_user_id` and clears
                    // `contact_id`; Contact mode is the inverse. An
                    // unassigned asset is Staff mode with an empty id, which
                    // sends `null` for both.
                    let is_contact_mode = e_assigned_mode.read().as_str() == "contact";
                    if is_contact_mode {
                        body.insert("contact_id".into(), serde_json::json!(opt_str(&e_contact())));
                        body.insert("assigned_user_id".into(), serde_json::Value::Null);
                    } else {
                        body.insert(
                            "assigned_user_id".into(),
                            serde_json::json!(opt_str(&e_assigned_user())),
                        );
                        body.insert("contact_id".into(), serde_json::Value::Null);
                    }
                    body.insert("ip_address".into(), serde_json::json!(opt_str(&e_ip())));
                    body.insert("hostname".into(), serde_json::json!(opt_str(&e_hostname())));
                    body.insert("mac_address".into(), serde_json::json!(opt_str(&e_mac())));
                    body.insert(
                        "installed_date".into(),
                        serde_json::json!(opt_str(&e_installed())),
                    );
                    body.insert(
                        "department".into(),
                        serde_json::json!(opt_str(&e_department())),
                    );
                    body.insert(
                        "in_transit_ticket_id".into(),
                        serde_json::json!(opt_str(&e_in_transit())),
                    );
                    let body = serde_json::Value::Object(body);
                    // The modal previously used the
                    // string-returning `put_authed` which collapses
                    // "request succeeded but the response body
                    // could not be decoded" into the same `Err`
                    // branch as a real Status / Network failure.
                    // QA reported the symptom as "every save shows
                    // an error toast even though the value
                    // persists" - the mutation lands but a
                    // post-mutation decode quirk drops us into the
                    // error path. Switch to the typed variant and
                    // treat `ApiError::Decode` as success (the
                    // mutation succeeded; we re-fetch the row, so
                    // the decoded body is unused anyway). Status /
                    // Network errors still surface inline so a
                    // genuine 4xx/5xx remains visible.
                    // SPEC-13.7.1: PUT /assets/{id}.
                    let result = crate::hooks::fetch::api::put_authed_typed::<
                        serde_json::Value,
                        _,
                    >(&format!("/assets/{save_id}"), &body)
                    .await;
                    e_submitting.set(false);
                    match result {
                        Ok(_) | Err(crate::hooks::fetch::api::ApiError::Decode(_)) => {
                            editing.set(false);
                            e_error.set(String::new());
                            // SPEC-13.9.7: refetch after a successful edit.
                            asset_res.restart();
                            audit_res.restart();
                            crate::hooks::toast::push_toast(
                                crate::components::AlertType::Success,
                                "Asset updated.",
                            );
                        }
                        Err(crate::hooks::fetch::api::ApiError::Status {
                            message, ..
                        }) => {
                            e_error.set(if message.is_empty() {
                                "Could not update the asset.".into()
                            } else {
                                message
                            });
                        }
                        Err(crate::hooks::fetch::api::ApiError::Network(msg)) => {
                            e_error.set(format!("Network error: {msg}"));
                        }
                    }
                });
            };
            rsx! {
                if can_write() {
                Modal {
                    open: editing(),
                    title: "Edit Asset",
                    onclose: move |_| editing.set(false),
                    footer: rsx! {
                        Button {
                            variant: ButtonVariant::Secondary,
                            onclick: move |_| editing.set(false),
                            "Cancel"
                        }
                        Button {
                            variant: ButtonVariant::Primary,
                            // Block the save PUT while the server is down.
                            disabled: e_submitting() || !can_mutate,
                            loading: e_submitting(),
                            title: (!can_mutate).then(|| "Can't save while the server is unreachable".to_string()),
                            onclick: on_save,
                            "Save Changes"
                        }
                    },
                    div { class: "space-y-4",
                        if !e_error().is_empty() {
                            p { class: "text-sm text-red-600 dark:text-red-400", "{e_error}" }
                        }
                        Input {
                            name: "edit-name",
                            label: "Name",
                            required: true,
                            maxlength: ASSET_NAME_MAX as i64,
                            rules: vec![Rule::Required],
                            error: e_name_err(),
                            value: "{e_name}",
                            oninput: move |e: FormEvent| {
                                e_name_err.set(String::new());
                                e_name.set(e.value());
                            },
                        }
                        div { class: "grid grid-cols-1 sm:grid-cols-2 gap-4",
                            Select {
                                name: "edit-type",
                                label: "Type",
                                options: type_opts.clone(),
                                value: "{e_type}",
                                placeholder: "Select type",
                                onchange: move |e: FormEvent| e_type.set(e.value()),
                            }
                            Select {
                                name: "edit-status",
                                label: "Status",
                                options: status_opts.clone(),
                                value: "{e_status}",
                                onchange: move |e: FormEvent| e_status.set(e.value()),
                            }
                        }
                        div { class: "grid grid-cols-1 sm:grid-cols-2 gap-4",
                            Input {
                                name: "edit-manufacturer",
                                label: "Manufacturer",
                                maxlength: ASSET_MANUFACTURER_MAX as i64,
                                error: e_manufacturer_err(),
                                value: "{e_manufacturer}",
                                oninput: move |e: FormEvent| {
                                    e_manufacturer_err.set(String::new());
                                    e_manufacturer.set(e.value());
                                },
                            }
                            Input {
                                name: "edit-model",
                                label: "Model",
                                maxlength: ASSET_MODEL_MAX as i64,
                                error: e_model_err(),
                                value: "{e_model}",
                                oninput: move |e: FormEvent| {
                                    e_model_err.set(String::new());
                                    e_model.set(e.value());
                                },
                            }
                        }
                        Input {
                            name: "edit-serial",
                            label: "Serial Number",
                            maxlength: ASSET_SERIAL_MAX as i64,
                            error: e_serial_err(),
                            value: "{e_serial}",
                            oninput: move |e: FormEvent| {
                                e_serial_err.set(String::new());
                                e_serial.set(e.value());
                            },
                        }
                        div { class: "grid grid-cols-1 sm:grid-cols-2 gap-4",
                            crate::components::DateField {
                                name: "edit-purchase",
                                label: "Purchase Date",
                                value: "{e_purchase}",
                                oninput: move |e: FormEvent| e_purchase.set(e.value()),
                            }
                            crate::components::DateField {
                                name: "edit-warranty",
                                label: "Warranty Expiry",
                                value: "{e_warranty}",
                                oninput: move |e: FormEvent| e_warranty.set(e.value()),
                            }
                        }
                        // ITIL CI lifecycle stage. Free
                        // text so a tenant can coin a stage; the
                        // help line suggests the standard set.
                        Input {
                            name: "edit-itil-stage",
                            label: "ITIL lifecycle stage",
                            placeholder: "e.g. in_service",
                            help: "Standard: planned, in_service, retired. Leave blank for unknown.".to_string(),
                            value: "{e_itil_stage}",
                            oninput: move |e: FormEvent| e_itil_stage.set(e.value()),
                        }
                        // CMDB expansion fields. The
                        // assigned-user picker is a Select built
                        // from the already-cached `users_resource`
                        // so an inline edit doesn't fire a fresh
                        // /auth/users fetch. Other fields are
                        // text / date inputs because the values
                        // are free-form network identifiers.
                        // "Issued to" is a two-mode picker.
                        // The radio chooses Staff or Contact; the Select
                        // beneath lists the chosen plane. Switching the
                        // mode clears the id for the other side so the
                        // save body sends exactly one of them.
                        {
                            let mut user_opts = vec![SelectOption::new("", "(unassigned)")];
                            for u in users.iter() {
                                let label = if u.full_name.trim().is_empty() {
                                    u.id.to_string()
                                } else {
                                    u.full_name.clone()
                                };
                                user_opts.push(SelectOption::new(u.id.to_string(), label));
                            }
                            let contacts = edit_contacts_resource
                                .read_unchecked()
                                .clone()
                                .unwrap_or_default();
                            let mut contact_opts = vec![SelectOption::new("", "(unassigned)")];
                            for c in contacts.iter() {
                                contact_opts.push(SelectOption::new(c.id.to_string(), c.display()));
                            }
                            let mode = e_assigned_mode.read().clone();
                            let on_staff = move |_| {
                                e_assigned_mode.set("staff".to_string());
                                e_contact.set(String::new());
                            };
                            let on_contact = move |_| {
                                e_assigned_mode.set("contact".to_string());
                                e_assigned_user.set(String::new());
                            };
                            rsx! {
                                fieldset { class: "space-y-2",
                                    legend { class: "text-sm font-medium text-content", "Issued to" }
                                    div { class: "flex items-center gap-4 text-sm",
                                        label { class: "inline-flex items-center gap-1",
                                            input {
                                                r#type: "radio",
                                                name: "edit-assigned-mode",
                                                value: "staff",
                                                checked: mode == "staff",
                                                onchange: on_staff,
                                            }
                                            "Staff"
                                        }
                                        label { class: "inline-flex items-center gap-1",
                                            input {
                                                r#type: "radio",
                                                name: "edit-assigned-mode",
                                                value: "contact",
                                                checked: mode == "contact",
                                                onchange: on_contact,
                                            }
                                            "Contact"
                                        }
                                    }
                                    if mode == "contact" {
                                        Select {
                                            name: "edit-contact",
                                            label: "Contact".to_string(),
                                            options: contact_opts,
                                            value: "{e_contact}",
                                            onchange: move |e: FormEvent| e_contact.set(e.value()),
                                        }
                                    } else {
                                        Select {
                                            name: "edit-assigned-user",
                                            label: "Staff user".to_string(),
                                            options: user_opts,
                                            value: "{e_assigned_user}",
                                            onchange: move |e: FormEvent| e_assigned_user.set(e.value()),
                                        }
                                    }
                                }
                            }
                        }
                        div { class: "grid grid-cols-1 sm:grid-cols-2 gap-4",
                            Input {
                                name: "edit-hostname",
                                label: "Hostname",
                                placeholder: "host.example.com",
                                value: "{e_hostname}",
                                oninput: move |e: FormEvent| e_hostname.set(e.value()),
                            }
                            Input {
                                name: "edit-ip",
                                label: "IP address",
                                placeholder: "10.0.0.1 or fe80::1",
                                help: "IPv4 or IPv6. Server validates the format.".to_string(),
                                value: "{e_ip}",
                                oninput: move |e: FormEvent| e_ip.set(e.value()),
                            }
                        }
                        div { class: "grid grid-cols-1 sm:grid-cols-2 gap-4",
                            Input {
                                name: "edit-mac",
                                label: "MAC address",
                                placeholder: "aa:bb:cc:dd:ee:ff",
                                value: "{e_mac}",
                                oninput: move |e: FormEvent| e_mac.set(e.value()),
                            }
                            crate::components::DateField {
                                name: "edit-installed",
                                label: "Installed date",
                                value: "{e_installed}",
                                oninput: move |e: FormEvent| e_installed.set(e.value()),
                            }
                        }
                        Input {
                            name: "edit-department",
                            label: "Department",
                            placeholder: "e.g. Sales",
                            value: "{e_department}",
                            oninput: move |e: FormEvent| e_department.set(e.value()),
                        }
                        // In-transit ticket reference: free-text
                        // UUID input. A picker over /tickets is
                        // the natural follow-up but the dispatcher
                        // already has the ticket id when they set
                        // status=in_transit, so a paste works in
                        // v1. The server validates the FK.
                        Input {
                            name: "edit-in-transit-ticket",
                            label: "In-transit ticket id",
                            placeholder: "UUID of the dispatch ticket",
                            help: "Optional. Sets the ticket the asset is currently being moved against.".to_string(),
                            value: "{e_in_transit}",
                            oninput: move |e: FormEvent| e_in_transit.set(e.value()),
                        }
                    }
                }
                }
            }
        }

        // Confirm before removing a credential, mirroring the
        // asset Delete confirmation. The DELETE fires from `on_confirm`.
        {
            let mut cred_res = cred_resource;
            let mut audit_res = audit_resource;
            rsx! {
                if can_write() {
                // SPEC-13.9.1: carries the same "cannot be undone" wording.
                crate::components::ConfirmDialog {
                    open: confirming_cred_delete().is_some(),
                    title: "Remove credential".to_string(),
                    message: "Remove this credential? This cannot be undone."
                        .to_string(),
                    confirm_text: "Remove".to_string(),
                    cancel_text: "Cancel".to_string(),
                    destructive: true,
                    error: cred_delete_error.read().clone(),
                    loading: *cred_deleting.read(),
                    onconfirm: move |_| {
                        if *cred_deleting.read() {
                            return;
                        }
                        let Some(crid) = confirming_cred_delete() else {
                            return;
                        };
                        cred_deleting.set(true);
                        cred_delete_error.set(String::new());
                        spawn(async move {
                            #[cfg(feature = "app")]
                            {
                                let path = format!("/credentials/{crid}");
                                // Report the refusal rather than
                                // closing on it. The old `.is_ok()` left the
                                // dialog gone and the row still there.
                                // SPEC-13.5.5, SPEC-13.7.1: DELETE /credentials/{id};
                                // surface the server's refusal reason.
                                match crate::hooks::fetch::api::delete_authed(&path).await {
                                    Ok(()) => {
                                        // SPEC-13.9.7: refetch after a successful remove.
                                        cred_res.restart();
                                        audit_res.restart();
                                        confirming_cred_delete.set(None);
                                    }
                                    Err(err) => cred_delete_error.set(err),
                                }
                            }
                            cred_deleting.set(false);
                        });
                    },
                    oncancel: move |_| {
                        if !*cred_deleting.read() {
                            confirming_cred_delete.set(None);
                            cred_delete_error.set(String::new());
                        }
                    },
                }
                }
            }
        }

        // Add-credential modal. POSTs to the vault create
        // endpoint, then refreshes the credentials list and audit log.
        {
            let mut cred_res = cred_resource;
            let mut audit_res = audit_resource;
            let add_id = id_for_cred_add.clone();
            // SPEC-13.6.5: ignore a second submit while a prior add is in flight.
            let on_add_cred = move |_| {
                if nc_submitting() {
                    return;
                }
                nc_name_err.set(String::new());
                nc_type_err.set(String::new());
                nc_username_err.set(String::new());
                nc_password_err.set(String::new());
                nc_error.set(String::new());
                // Validate every required field through the shared
                // FormGuard so all failures surface at once (each in its own
                // inline slot) and the first invalid field is focused. Name
                // keeps its bespoke validator (length cap + the trimmed value
                // used in the body); the guard adds its first-invalid focus.
                let mut guard = FormGuard::new();
                let name = match validate_cred_name(&nc_name()) {
                    Ok(v) => v,
                    Err(msg) => {
                        nc_name_err.set(msg);
                        guard.note_invalid(Some("cred-name"));
                        String::new()
                    }
                };
                let credential_type = nc_type().trim().to_string();
                nc_type_err.set(guard.field(
                    "cred-type",
                    &credential_type,
                    "Type",
                    &[Rule::Required],
                ));
                let username = nc_username();
                nc_username_err.set(guard.field(
                    "cred-username",
                    &username,
                    "Username",
                    &[Rule::Required],
                ));
                let password = nc_password();
                nc_password_err.set(guard.field(
                    "cred-password",
                    &password,
                    "Password",
                    &[Rule::Required],
                ));
                if guard.blocked() {
                    return;
                }
                let url = opt_str(&nc_url());
                let notes = opt_str(&nc_notes());
                let add_id = add_id.clone();
                nc_submitting.set(true);
                spawn(async move {
                    #[cfg(feature = "app")]
                    {
                        let mut body = serde_json::json!({
                            "name": name,
                            "credential_type": credential_type,
                            "username": username,
                            "password": password,
                        });
                        if let Some(u) = url {
                            body["url"] = serde_json::json!(u);
                        }
                        if let Some(n) = notes {
                            body["notes"] = serde_json::json!(n);
                        }
                        // SPEC-13.7.1: POST /assets/{id}/credentials.
                        match crate::hooks::fetch::api::post_authed_typed::<
                                serde_json::Value,
                                _,
                            >(&format!("/assets/{add_id}/credentials"), &body)
                            .await
                        {
                            Ok(_) => {
                                cred_adding.set(false);
                                // SPEC-13.9.7: refetch after a successful add.
                                cred_res.restart();
                                audit_res.restart();
                            }
                            Err(e) => {
                                // Route a server-flagged Name/URL validation
                                // message next to the right field; otherwise
                                // show the general banner.
                                if let Some(msg) = e.field_message("name") {
                                    nc_name_err.set(msg);
                                } else if let Some(msg) = e.field_message("url") {
                                    nc_error.set(msg);
                                } else {
                                    nc_error
                                        .set(
                                            format!("Could not add credential: {}", e.user_message()),
                                        );
                                }
                            }
                        }
                    }
                    nc_submitting.set(false);
                });
            };
            rsx! {
                if can_write() {
                Modal {
                    open: cred_adding(),
                    title: "Add Credential",
                    onclose: move |_| cred_adding.set(false),
                    footer: rsx! {
                        Button {
                            variant: ButtonVariant::Secondary,
                            onclick: move |_| cred_adding.set(false),
                            "Cancel"
                        }
                        Button {
                            variant: ButtonVariant::Primary,
                            // Block the credential POST while the server is down.
                            disabled: nc_submitting() || !can_mutate,
                            loading: nc_submitting(),
                            title: (!can_mutate).then(|| "Can't add a credential while the server is unreachable".to_string()),
                            onclick: on_add_cred,
                            "Add Credential"
                        }
                    },
                    div { class: "space-y-4",
                        if !nc_error().is_empty() {
                            p { class: "text-sm text-red-600 dark:text-red-400", "{nc_error}" }
                        }
                        Input {
                            name: "cred-name",
                            label: "Name",
                            required: true,
                            maxlength: CRED_NAME_MAX as i64,
                            error: nc_name_err(),
                            value: "{nc_name}",
                            oninput: move |e: FormEvent| {
                                nc_name_err.set(String::new());
                                nc_name.set(e.value());
                            },
                        }
                        Input {
                            name: "cred-type",
                            label: "Type",
                            required: true,
                            placeholder: "e.g. domain, ssh, rdp",
                            rules: vec![Rule::Required],
                            error: nc_type_err(),
                            value: "{nc_type}",
                            oninput: move |e: FormEvent| {
                                nc_type_err.set(String::new());
                                nc_type.set(e.value());
                            },
                        }
                        div { class: "grid grid-cols-1 sm:grid-cols-2 gap-4",
                            Input {
                                name: "cred-username",
                                label: "Username",
                                required: true,
                                rules: vec![Rule::Required],
                                error: nc_username_err(),
                                value: "{nc_username}",
                                oninput: move |e: FormEvent| {
                                    nc_username_err.set(String::new());
                                    nc_username.set(e.value());
                                },
                            }
                            Input {
                                name: "cred-password",
                                label: "Password",
                                r#type: "password",
                                required: true,
                                rules: vec![Rule::Required],
                                error: nc_password_err(),
                                value: "{nc_password}",
                                oninput: move |e: FormEvent| {
                                    nc_password_err.set(String::new());
                                    nc_password.set(e.value());
                                },
                            }
                        }
                        Input {
                            name: "cred-url",
                            label: "URL",
                            placeholder: "https://… (optional)",
                            value: "{nc_url}",
                            oninput: move |e: FormEvent| nc_url.set(e.value()),
                        }
                        Textarea {
                            name: "cred-notes",
                            label: "Notes",
                            value: "{nc_notes}",
                            oninput: move |e: FormEvent| nc_notes.set(e.value()),
                        }
                    }
                }
                }
            }
        }

        // Confirm before removing a relationship, mirroring the
        // credential Remove confirmation. The DELETE fires from `onconfirm`.
        {
            let mut rel_res = rel_resource;
            let mut audit_res = audit_resource;
            rsx! {
                if can_write() {
                // SPEC-13.9.1: carries the same "cannot be undone" wording.
                crate::components::ConfirmDialog {
                    open: confirming_rel_delete().is_some(),
                    title: "Remove relationship".to_string(),
                    message: "Remove this relationship? This cannot be undone."
                        .to_string(),
                    confirm_text: "Remove".to_string(),
                    cancel_text: "Cancel".to_string(),
                    destructive: true,
                    error: rel_delete_error.read().clone(),
                    loading: *rel_deleting.read(),
                    onconfirm: move |_| {
                        if *rel_deleting.read() {
                            return;
                        }
                        let Some(rid) = confirming_rel_delete() else {
                            return;
                        };
                        rel_deleting.set(true);
                        rel_delete_error.set(String::new());
                        spawn(async move {
                            #[cfg(feature = "app")]
                            {
                                let path = format!("/asset-relationships/{rid}");
                                // Report the refusal rather than
                                // closing on it. The old `.is_ok()` left the
                                // dialog gone and the row still there.
                                // SPEC-13.5.5, SPEC-13.7.1: DELETE /asset-relationships/{id};
                                // surface the server's refusal reason.
                                match crate::hooks::fetch::api::delete_authed(&path).await {
                                    Ok(()) => {
                                        // SPEC-13.9.7: refetch after a successful remove.
                                        rel_res.restart();
                                        audit_res.restart();
                                        confirming_rel_delete.set(None);
                                    }
                                    Err(err) => rel_delete_error.set(err),
                                }
                            }
                            rel_deleting.set(false);
                        });
                    },
                    oncancel: move |_| {
                        if !*rel_deleting.read() {
                            confirming_rel_delete.set(None);
                            rel_delete_error.set(String::new());
                        }
                    },
                }
                }
            }
        }

        // Add-relationship modal. POSTs to the relationships
        // create endpoint, then refreshes the relationships list and audit
        // log. The related (child) asset is picked via the shared
        // AssetPicker; relationship_type is one of the server's known kinds
        // ("contains" | "connected_to" | "depends_on" | "hosts").
        {
            let mut rel_res = rel_resource;
            let mut audit_res = audit_resource;
            let add_id = id_for_rel_add.clone();
            let rel_type_opts = vec![
                SelectOption::new("", "Select a type"),
                SelectOption::new("depends_on", "Depends On"),
                SelectOption::new("hosts", "Hosts"),
                SelectOption::new("connected_to", "Connected To"),
                SelectOption::new("contains", "Contains"),
            ];
            // SPEC-13.6.5: ignore a second submit while a prior add is in flight.
            let on_add_rel = move |_| {
                if nr_submitting() {
                    return;
                }
                nr_child_err.set(String::new());
                nr_type_err.set(String::new());
                nr_error.set(String::new());
                let child = nr_child_id().trim().to_string();
                let rel_type = nr_type().trim().to_string();
                let mut blocked = false;
                if child.is_empty() {
                    nr_child_err.set("Select an asset.".to_string());
                    blocked = true;
                }
                if rel_type.is_empty() {
                    nr_type_err.set("Select a type.".to_string());
                    blocked = true;
                }
                if blocked {
                    return;
                }
                let add_id = add_id.clone();
                nr_submitting.set(true);
                spawn(async move {
                    #[cfg(feature = "app")]
                    {
                        let body = serde_json::json!({
                            "child_asset_id": child,
                            "relationship_type": rel_type,
                        });
                        // SPEC-13.7.1: POST /assets/{id}/relationships.
                        match crate::hooks::fetch::api::post_authed_typed::<
                                serde_json::Value,
                                _,
                            >(&format!("/assets/{add_id}/relationships"), &body)
                            .await
                        {
                            Ok(_) => {
                                rel_adding.set(false);
                                // SPEC-13.9.7: refetch after a successful add.
                                rel_res.restart();
                                audit_res.restart();
                            }
                            Err(e) => {
                                // Route a server-flagged field validation
                                // message to its input; otherwise the banner.
                                if let Some(msg) = e.field_message("child_asset_id") {
                                    nr_child_err.set(msg);
                                } else if let Some(msg) = e.field_message("relationship_type") {
                                    nr_type_err.set(msg);
                                } else {
                                    nr_error
                                        .set(
                                            format!("Could not add relationship: {}", e.user_message()),
                                        );
                                }
                            }
                        }
                    }
                    nr_submitting.set(false);
                });
            };
            let child_selected = nr_child_id();
            rsx! {
                if can_write() {
                Modal {
                    open: rel_adding(),
                    title: "Add Relationship",
                    onclose: move |_| rel_adding.set(false),
                    footer: rsx! {
                        Button {
                            variant: ButtonVariant::Secondary,
                            onclick: move |_| rel_adding.set(false),
                            "Cancel"
                        }
                        Button {
                            variant: ButtonVariant::Primary,
                            // Block the POST while the server is down.
                            disabled: nr_submitting() || !can_mutate,
                            loading: nr_submitting(),
                            title: (!can_mutate).then(|| "Can't add a relationship while the server is unreachable".to_string()),
                            onclick: on_add_rel,
                            "Add Relationship"
                        }
                    },
                    div { class: "space-y-4",
                        if !nr_error().is_empty() {
                            p { class: "text-sm text-red-600 dark:text-red-400", "{nr_error}" }
                        }
                        // AssetPicker has no error prop, so surface the
                        // child-asset error just below it (same convention as
                        // the New Asset form's CompanyPicker).
                        div { class: "space-y-1",
                            crate::components::AssetPicker {
                                value: nr_child_name(),
                                selected_id: (!child_selected.is_empty()).then(|| child_selected.clone()),
                                label: "Related asset".to_string(),
                                required: true,
                                onselect: move |(id, name): (String, String)| {
                                    nr_child_id.set(id);
                                    nr_child_name.set(name);
                                    nr_child_err.set(String::new());
                                },
                                onclear: move |_| {
                                    nr_child_id.set(String::new());
                                    nr_child_name.set(String::new());
                                },
                            }
                            if !nr_child_err().is_empty() {
                                p { class: "text-sm text-red-600 dark:text-red-400", "{nr_child_err}" }
                            }
                        }
                        Select {
                            name: "rel-type",
                            label: "Relationship type".to_string(),
                            options: rel_type_opts,
                            required: true,
                            error: nr_type_err(),
                            value: nr_type(),
                            onchange: move |e: FormEvent| {
                                nr_type_err.set(String::new());
                                nr_type.set(e.value());
                            },
                        }
                    }
                }
                }
            }
        }

        // Report an issue modal. Posts
        // `POST /assets/{id}/report-issue` with the entered summary +
        // description; the server creates a ticket pre-linked to this
        // asset and returns it. On success we navigate to that ticket's
        // detail so the caller can immediately keep working with the
        // linked ticket.
        {
            let mut submitting = report_submitting;
            let mut open = show_report;
            let mut err = report_error;
            let mut sum_err = report_summary_error;
            let mut desc_err = report_description_error;
            let report_id = id_for_report.clone();
            // SPEC-13.6.5: ignore a second submit while the prior one is
            // still in flight.
            let on_submit = move |_| {
                if submitting() {
                    return;
                }
                err.set(String::new());
                let mut guard = FormGuard::new();
                let summary_v = report_summary.read().trim().to_string();
                sum_err.set(guard.field(
                    "report-summary",
                    &summary_v,
                    "Summary",
                    &[Rule::Required],
                ));
                let description_v = report_description.read().trim().to_string();
                desc_err.set(guard.field(
                    "report-description",
                    &description_v,
                    "Description",
                    &[Rule::Required],
                ));
                if guard.blocked() {
                    return;
                }
                submitting.set(true);
                // SPEC-13.1.4, SPEC-13.7.1: POST /assets/{id}/report-issue,
                // creating a linked ticket and navigating to it.
                let path = format!("/assets/{report_id}/report-issue");
                spawn(async move {
                    #[cfg(feature = "web")]
                    {
                        #[derive(serde::Deserialize)]
                        struct ReportIssueResponse {
                            #[serde(default)]
                            id: Option<uuid::Uuid>,
                        }
                        let body = serde_json::json!({
                            "summary": summary_v,
                            "description": description_v,
                        });
                        match crate::hooks::fetch::api::post_authed_any_typed::<
                            ReportIssueResponse,
                            _,
                        >(&path, &body)
                        .await
                        {
                            Ok(resp) => {
                                open.set(false);
                                crate::hooks::toast::push_toast(
                                    crate::components::AlertType::Success,
                                    "Ticket created for this asset.",
                                );
                                if let Some(new_id) = resp.id {
                                    report_nav.push(Route::TicketDetail {
                                        id: new_id.to_string(),
                                    });
                                }
                            }
                            Err(e) => {
                                err.set(format!(
                                    "Could not report the issue: {}",
                                    e.user_message()
                                ));
                            }
                        }
                    }
                    submitting.set(false);
                });
            };
            rsx! {
                if can_write() {
                Modal {
                    open: show_report(),
                    title: "Report an issue",
                    onclose: move |_| show_report.set(false),
                    footer: rsx! {
                        Button {
                            variant: ButtonVariant::Secondary,
                            onclick: move |_| show_report.set(false),
                            "Cancel"
                        }
                        Button {
                            variant: ButtonVariant::Primary,
                            loading: report_submitting(),
                            disabled: report_submitting() || !can_mutate,
                            title: (!can_mutate).then(|| "Can't report while the server is unreachable".to_string()),
                            onclick: on_submit,
                            "Create ticket"
                        }
                    },
                    div { class: "space-y-3",
                        if !report_error.read().is_empty() {
                            ErrorBanner { "{report_error}" }
                        }
                        Input {
                            name: "report-summary",
                            label: "Summary",
                            required: true,
                            rules: vec![Rule::Required],
                            error: report_summary_error.read().clone(),
                            value: report_summary.read().clone(),
                            oninput: move |e: FormEvent| {
                                report_summary_error.set(String::new());
                                report_summary.set(e.value());
                            },
                        }
                        Textarea {
                            name: "report-description",
                            label: "Description",
                            rows: 6,
                            required: true,
                            rules: vec![Rule::Required],
                            error: report_description_error.read().clone(),
                            value: report_description.read().clone(),
                            oninput: move |e: FormEvent| {
                                report_description_error.set(String::new());
                                report_description.set(e.value());
                            },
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
        validate_asset_name, validate_asset_optional, validate_cred_name, ASSET_NAME_MAX,
        ASSET_SERIAL_MAX, CRED_NAME_MAX,
    };

    #[test]
    fn name_required_and_trimmed() {
        assert!(validate_asset_name("   ").is_err());
        assert_eq!(validate_asset_name("  Server 01  ").unwrap(), "Server 01");
    }

    #[test]
    fn name_capped() {
        assert!(validate_asset_name(&"x".repeat(ASSET_NAME_MAX)).is_ok());
        assert!(validate_asset_name(&"x".repeat(ASSET_NAME_MAX + 1)).is_err());
    }

    #[test]
    fn cred_name_required_trimmed_and_capped() {
        assert!(validate_cred_name("   ").is_err());
        assert_eq!(
            validate_cred_name("  vault-admin  ").unwrap(),
            "vault-admin"
        );
        assert!(validate_cred_name(&"x".repeat(CRED_NAME_MAX)).is_ok());
        assert!(validate_cred_name(&"x".repeat(CRED_NAME_MAX + 1)).is_err());
    }

    #[test]
    fn optional_blank_is_none() {
        assert_eq!(
            validate_asset_optional("   ", "Serial number", ASSET_SERIAL_MAX).unwrap(),
            None
        );
    }

    #[test]
    fn optional_trimmed_and_capped() {
        assert_eq!(
            validate_asset_optional("  SN-1  ", "Serial number", ASSET_SERIAL_MAX).unwrap(),
            Some("SN-1".to_string())
        );
        assert!(validate_asset_optional(
            &"x".repeat(ASSET_SERIAL_MAX + 1),
            "Serial number",
            ASSET_SERIAL_MAX
        )
        .is_err());
    }
}

#[cfg(test)]
mod asset_new_dirty_tests {
    use super::asset_new_company_is_dirty;

    #[test]
    fn user_picks_company_with_no_seed_is_dirty() {
        let picked = "4f8c3f7a-1234-5678-9abc-0123456789ab";
        assert!(asset_new_company_is_dirty(picked, ""));
    }

    #[test]
    fn url_seed_untouched_stays_clean() {
        let seed = "4f8c3f7a-1234-5678-9abc-0123456789ab";
        assert!(!asset_new_company_is_dirty(seed, seed));
    }

    #[test]
    fn user_picks_a_different_company_than_the_seed_is_dirty() {
        let seed = "4f8c3f7a-1234-5678-9abc-0123456789ab";
        let picked = "99999999-1234-5678-9abc-0123456789ab";
        assert!(asset_new_company_is_dirty(picked, seed));
    }

    #[test]
    fn whitespace_only_against_empty_seed_stays_clean() {
        assert!(!asset_new_company_is_dirty("   ", ""));
    }
}

#[cfg(test)]
mod dsl_tests {
    use super::{parse_asset_dsl_with_companies, FilterPill};

    fn parse_asset_dsl(input: &str) -> (String, Vec<FilterPill>) {
        let (q, pills, unresolved) = parse_asset_dsl_with_companies(input, &[]);
        assert!(
            unresolved.is_empty(),
            "no `company:` tokens in this input, so nothing should be unresolved: {unresolved:?}"
        );
        (q, pills)
    }

    #[test]
    fn plain_text_stays_as_free_text() {
        let (q, pills) = parse_asset_dsl("lenovo thinkpad");
        assert_eq!(q, "lenovo thinkpad");
        assert!(pills.is_empty());
    }

    #[test]
    fn status_token_lowers_to_eq_pill_and_leaves_rest_as_free_text() {
        let (q, pills) = parse_asset_dsl("foo status:active bar");
        assert_eq!(q, "foo bar");
        assert_eq!(pills.len(), 1);
        assert_eq!(pills[0].field, "status");
        assert_eq!(pills[0].op, "eq");
        assert_eq!(
            pills[0].values[0],
            serde_json::Value::String("active".into())
        );
    }

    #[test]
    fn warranty_number_lowers_to_within_days() {
        let (q, pills) = parse_asset_dsl("warranty:30");
        assert_eq!(q, "");
        assert_eq!(pills.len(), 1);
        assert_eq!(pills[0].field, "warranty_expiry");
        assert_eq!(pills[0].op, "within");
        assert_eq!(pills[0].values[0], serde_json::json!({"days": 30}));
    }

    #[test]
    fn tag_token_lowers_to_contains_tag() {
        let (_q, pills) = parse_asset_dsl("tag:kiosk");
        assert_eq!(pills[0].field, "tags");
        assert_eq!(pills[0].op, "contains_tag");
    }

    #[test]
    fn eol_expired_lowers_to_before_now() {
        let (_q, pills) = parse_asset_dsl("eol:expired");
        assert_eq!(pills[0].field, "end_of_life");
        assert_eq!(pills[0].op, "before");
    }

    #[test]
    fn unrecognised_prefix_stays_as_free_text() {
        let (q, pills) = parse_asset_dsl("foo:bar baz");
        assert_eq!(q, "foo:bar baz");
        assert!(pills.is_empty());
    }

    #[test]
    fn warranty_non_number_stays_as_free_text() {
        let (q, pills) = parse_asset_dsl("warranty:soon");
        assert_eq!(q, "warranty:soon");
        assert!(pills.is_empty());
    }

    #[test]
    fn dept_and_department_both_resolve() {
        let (_, a) = parse_asset_dsl("dept:Sales");
        let (_, b) = parse_asset_dsl("department:Sales");
        assert_eq!(a[0].field, "department");
        assert_eq!(b[0].field, "department");
    }

    #[test]
    fn make_manuf_and_manufacturer_all_resolve_to_the_same_field() {
        for token in ["make:dell", "manuf:dell", "manufacturer:dell"] {
            let (_, pills) = parse_asset_dsl(token);
            assert_eq!(pills.len(), 1, "{token}");
            assert_eq!(pills[0].field, "manufacturer", "{token}");
        }
    }

    #[test]
    fn company_quoted_name_resolves_to_eq_uuid() {
        let id = uuid::Uuid::new_v4();
        let (q, pills, unresolved) = parse_asset_dsl_with_companies(
            "foo company:\"Main Street Dental\" bar",
            &[("Main Street Dental".to_string(), id)],
        );
        assert_eq!(q, "foo bar");
        assert_eq!(pills.len(), 1);
        assert_eq!(pills[0].field, "company");
        assert_eq!(pills[0].op, "eq");
        assert_eq!(
            pills[0].values[0],
            serde_json::Value::String(id.to_string())
        );
        assert!(unresolved.is_empty());
    }

    #[test]
    fn company_unquoted_name_also_resolves_case_insensitively() {
        let id = uuid::Uuid::new_v4();
        let (_, pills, unresolved) =
            parse_asset_dsl_with_companies("company:acmecorp", &[("AcmeCorp".to_string(), id)]);
        assert_eq!(pills.len(), 1);
        assert_eq!(
            pills[0].values[0],
            serde_json::Value::String(id.to_string())
        );
        assert!(unresolved.is_empty());
    }

    #[test]
    fn company_unknown_name_falls_back_to_free_text_and_surfaces_the_typed_name() {
        let (q, pills, unresolved) = parse_asset_dsl_with_companies(
            "company:\"Nowhere Inc\"",
            &[("AcmeCorp".to_string(), uuid::Uuid::new_v4())],
        );
        // The token still lands in `q` so the fetch stays
        // non-empty, AND the typed name comes back in `unresolved` so
        // the page can surface a quiet hint.
        assert_eq!(q, "company:\"Nowhere Inc\"");
        assert!(pills.is_empty());
        assert_eq!(unresolved, vec!["Nowhere Inc".to_string()]);
    }

    /// A resolved token and an unresolved one in the same
    /// input split cleanly - one pill, one unresolved entry, and the
    /// free text leaves the unresolved token in `q` so the fetch is
    /// not empty.
    #[test]
    fn mixed_resolved_and_unresolved_companies_split_cleanly() {
        let id = uuid::Uuid::new_v4();
        let (q, pills, unresolved) = parse_asset_dsl_with_companies(
            "company:AcmeCorp company:\"Nowhere Inc\" company:\"Also Missing\"",
            &[("AcmeCorp".to_string(), id)],
        );
        assert_eq!(pills.len(), 1);
        assert_eq!(
            pills[0].values[0],
            serde_json::Value::String(id.to_string())
        );
        assert_eq!(
            unresolved,
            vec!["Nowhere Inc".to_string(), "Also Missing".to_string()]
        );
        assert_eq!(q, "company:\"Nowhere Inc\" company:\"Also Missing\"");
    }
}

#[cfg(test)]
mod legacy_company_id_tests {
    use super::{build_legacy_assets_path, FilterPill};

    fn company_id_params(path: &str) -> Vec<&str> {
        path.split('&')
            .filter_map(|kv| kv.strip_prefix("company_id="))
            .collect()
    }

    #[test]
    fn explicit_company_pill_overrides_the_url_derived_company_id() {
        let filters = vec![FilterPill::eq(
            "company",
            "Company B",
            serde_json::Value::String("COMPANY_B".into()),
        )];
        let path = build_legacy_assets_path(1, Some("COMPANY_A".to_string()), &filters, "");
        assert_eq!(company_id_params(&path), vec!["COMPANY_B"]);
    }

    #[test]
    fn url_derived_company_id_is_kept_when_no_company_pill_is_present() {
        let path = build_legacy_assets_path(1, Some("COMPANY_A".to_string()), &[], "");
        assert_eq!(company_id_params(&path), vec!["COMPANY_A"]);
    }

    #[test]
    fn no_company_id_param_when_neither_source_has_one() {
        let path = build_legacy_assets_path(1, None, &[], "");
        assert!(company_id_params(&path).is_empty());
    }
}

#[cfg(test)]
mod audit_actor_tests {
    use super::{audit_actor, AuditEntry, UserOpt};

    fn entry(json: &str) -> AuditEntry {
        serde_json::from_str(json).expect("deserialise audit entry")
    }

    fn roster() -> Vec<UserOpt> {
        vec![serde_json::from_str(
            r#"{"id":"11111111-1111-4111-8111-111111111111","full_name":"Dana Reeve"}"#,
        )
        .expect("deserialise user")]
    }

    #[test]
    fn server_sent_name_renders_with_an_empty_roster() {
        let e = entry(
            r#"{"action":"update","performed_by_id":"11111111-1111-4111-8111-111111111111","performed_by_name":"Server Name"}"#,
        );
        let who = audit_actor(&[], &e);
        assert_eq!(who.text(), "Server Name");
    }

    #[test]
    fn no_server_name_falls_back_to_the_roster() {
        let e = entry(
            r#"{"action":"update","performed_by_id":"11111111-1111-4111-8111-111111111111"}"#,
        );
        let who = audit_actor(&roster(), &e);
        assert_eq!(who.text(), "Dana Reeve");
    }

    #[test]
    fn nothing_resolves_it_is_someone_with_a_tooltip() {
        let e = entry(
            r#"{"action":"update","performed_by_id":"22222222-2222-4222-8222-222222222222"}"#,
        );
        let who = audit_actor(&[], &e);
        assert_eq!(who.text(), "Someone");
        assert_eq!(
            who.tooltip(),
            Some("Unresolved user 22222222-2222-4222-8222-222222222222")
        );
    }

    #[test]
    fn a_none_actor_id_is_system() {
        let e = entry(r#"{"action":"update"}"#);
        let who = audit_actor(&[], &e);
        assert!(who.is_system());
        assert_eq!(who.text(), "System");
        assert!(who.tooltip().is_none());
    }
}

/// The Company column and the detail panel read the name the
/// response carried, not a join against a separately fetched company list.
#[cfg(test)]
mod company_tests {
    use super::{asset_company, RemoteAsset, NO_COMPANY};

    fn asset(json: &str) -> RemoteAsset {
        serde_json::from_str(json).expect("deserialise asset")
    }

    #[test]
    fn the_response_name_is_rendered_with_no_company_list_in_sight() {
        let a = asset(
            r#"{"id":"11111111-1111-4111-8111-111111111111","company_id":"22222222-2222-4222-8222-222222222222","company_name":"Main Street Dental"}"#,
        );
        let company = asset_company("assets.list_company", &a);
        assert_eq!(company.text(NO_COMPANY), "Main Street Dental");
        assert!(company.tooltip().is_none());
    }

    /// The state the old join could not report: the row has a company, and
    /// nothing named it. It printed a bare "-", identical to an asset with no
    /// company at all, and identical to the list simply not having arrived.
    #[test]
    fn an_unnamed_company_id_is_unknown_company_with_the_id_in_the_tooltip() {
        let a = asset(
            r#"{"id":"11111111-1111-4111-8111-111111111111","company_id":"22222222-2222-4222-8222-222222222222"}"#,
        );
        let company = asset_company("assets.detail_company", &a);
        assert_eq!(company.text(NO_COMPANY), "Unknown company");
        assert_eq!(
            company.tooltip(),
            Some("Unresolved company 22222222-2222-4222-8222-222222222222")
        );
    }

    /// No id: the screen's existing "-" , and nothing logged, because nothing
    /// failed to resolve.
    #[test]
    fn no_company_id_keeps_the_screens_existing_dash() {
        let a = asset(r#"{"id":"11111111-1111-4111-8111-111111111111"}"#);
        let company = asset_company("assets.list_company", &a);
        assert_eq!(company.text(NO_COMPANY), "-");
        assert!(company.tooltip().is_none());
    }
}
