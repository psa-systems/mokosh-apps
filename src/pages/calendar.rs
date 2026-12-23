//! Calendar and dispatch pages.
//!
//! Both pages are wired to the real mokosh-server calendar API:
//!
//!   * The calendar fetches appointments for the visible range from
//!     `GET /api/v1/calendar/appointments?from=<rfc3339>&to=<rfc3339>`.
//!     The server expands recurring series (RRULE) into concrete
//!     occurrence instances in-memory, so the grid just renders whatever
//!     comes back; no client-side recurrence math is needed. Month,
//!     Week, and Day views all share that one resource and only differ
//!     in how they lay the returned appointments out.
//!   * "New Appointment" / "Schedule Appointment" POST to
//!     `/api/v1/calendar/appointments`; editing an existing one-off PUTs
//!     to `/{id}` and deleting DELETEs it. Expanded recurring instances
//!     are read-only (their id is the master's) so edit/delete is
//!     disabled on them.
//!   * The dispatch board fetches the aggregated
//!     `GET /api/v1/dispatch?from&to` payload (appointments + weekly
//!     availability + approved time off + current on-call) and groups
//!     appointments per technician.
//!
//! The previous demo-data fallback and the wrong `/calendar/events`
//! path are gone: an empty or failed fetch now renders an empty grid
//! plus an inline error, never seeded fixtures.

use chrono::{
    DateTime, Datelike, Duration, NaiveDate, NaiveDateTime, SecondsFormat, TimeZone, Timelike, Utc,
    Weekday,
};
use dioxus::prelude::*;

use crate::utils::datetime::{user_timezone, user_today};

use crate::components::{
    clear_on_edit, use_page_title, BannerTone, Button, ButtonSize, ButtonVariant, Card,
    ChevronLeftIcon, ChevronRightIcon, EmptyState, ErrorBanner, IconButton, IconSize, Input, Modal,
    ModalSize, PageHeader, PencilIcon, PlusIcon, Select, SelectOption, StatusBanner, SwatchIcon,
    Textarea,
};
use crate::modules::calendar::{
    AppointmentResponse, CreateAppointmentRequest, CreateSchedulingTemplateRequest,
    DispatchResponse, OnCallNowResponse, SchedulingTemplateResponse, UpdateAppointmentRequest,
    UpdateSchedulingTemplateRequest, UserAvailabilityResponse,
};
use crate::Route;

// ============================================================================
// Shared helpers
// ============================================================================

/// The day/week time grid and the dispatch day view span a full 24-hour
/// day, midnight to midnight. Every hour is schedulable: an
/// appointment at any time renders at its true offset rather than being
/// clamped into a fixed daytime window, and the grid scrolls inside its
/// own box (opening on the working-hours window below) instead of the
/// page scrolling. Axis labels stay 12-hour AM/PM via `hour_label`.
// SPEC-14.2.13: the grid spans the full 24-hour day; it is never clamped
// to the working-hours window below.
const GRID_START_HOUR: u32 = 0;
const GRID_END_HOUR: u32 = 24;
const GRID_TOTAL_HOURS: f64 = (GRID_END_HOUR - GRID_START_HOUR) as f64;

/// Typical working-hours window. Drives the grid's initial
/// scroll position and the in-hours emphasis; hours outside it stay fully
/// selectable, just visually de-emphasized (never struck through). This is
/// the default until working hours become a per-user / per-workspace
/// setting (filed separately); it is a display hint only, not a bound on
/// what can be scheduled. 7 AM to 7 PM.
const WORK_START_HOUR: u32 = 7;
const WORK_END_HOUR: u32 = 19;

// SPEC-14.2.13: the working-hours window is a display hint only (initial
// scroll position and out-of-hours shading), never a scheduling bound.
/// True for an hour inside the working-hours window.
fn is_work_hour(hour: u32) -> bool {
    (WORK_START_HOUR..WORK_END_HOUR).contains(&hour)
}

/// Background class for one hour row/column: plain inside working hours,
/// muted (`bg-surface-2`) outside so out-of-hours slots recede without a
/// strike-through, while staying selectable.
fn hour_shade_class(hour: u32) -> &'static str {
    if is_work_hour(hour) {
        ""
    } else {
        "bg-surface-2"
    }
}

/// On first mount, scroll a vertical grid container so the
/// working-hours window is in view rather than midnight. Lands half an hour
/// early so a sticky header cannot cover the first working hour.
/// No-op when the element is not (yet) in the DOM.
#[cfg(feature = "app")]
fn scroll_grid_to_work_hours(id: &str) {
    let frac = (f64::from(WORK_START_HOUR) - 0.5) / GRID_TOTAL_HOURS;
    crate::platform::dom::scroll_to_fraction(id, true, frac);
}

// SPEC-14.2.3: the calendar offers Month, Week and Day views, defaulting
// to Month.
/// Which calendar layout is active. Month is the default; Week and Day
/// are now real views (previously disabled "coming soon" stubs).
#[derive(Clone, Copy, Debug, PartialEq)]
enum CalendarView {
    Month,
    Week,
    Day,
}

/// Subset of the server's `PaginatedResponse<AppointmentResponse>`
/// envelope. The appointment range endpoint wraps its rows in
/// `{ data, meta }` exactly like the contacts list endpoints, so we
/// decode the same shape and only read `data` (the range is bounded by
/// `from`/`to`, so a single page covers it for the views we render).
#[derive(Clone, Debug, PartialEq, serde::Deserialize)]
struct PaginatedAppointments {
    #[serde(default)]
    data: Vec<AppointmentResponse>,
}

/// One user as returned by `GET /api/v1/users` (subset). Used to label
/// appointments by technician and to populate the assignee dropdown.
/// The shared roster row, not a page-local fetch shape.
type RemoteUser = crate::hooks::UserRow;

/// Add `delta` months to `date`, anchored on day 1 of the result (the
/// grid is regenerated from the month, so the day-of-month is moot).
fn shift_months(date: NaiveDate, delta: i32) -> NaiveDate {
    let total = date.year() * 12 + (date.month() as i32 - 1) + delta;
    let year = total.div_euclid(12);
    let month0 = total.rem_euclid(12);
    NaiveDate::from_ymd_opt(year, (month0 + 1) as u32, 1).unwrap_or(date)
}

/// Number of leading days before `first_of_month` so the grid starts on
/// a Sunday (Sun=0 .. Sat=6).
fn sunday_lead(weekday: Weekday) -> i64 {
    match weekday {
        Weekday::Sun => 0,
        Weekday::Mon => 1,
        Weekday::Tue => 2,
        Weekday::Wed => 3,
        Weekday::Thu => 4,
        Weekday::Fri => 5,
        Weekday::Sat => 6,
    }
}

/// 42 cells (6 rows x 7 cols) covering the month grid, starting on the
/// Sunday on/before the 1st. Each cell is `(date, is_in_active_month)`.
fn calendar_cells(active: NaiveDate) -> Vec<(NaiveDate, bool)> {
    let first_of_month =
        NaiveDate::from_ymd_opt(active.year(), active.month(), 1).unwrap_or(active);
    let grid_start = first_of_month - Duration::days(sunday_lead(first_of_month.weekday()));
    (0..42)
        .map(|i| {
            let d = grid_start + Duration::days(i);
            (d, d.month() == active.month())
        })
        .collect()
}

/// The seven dates of the week containing `date`, Sunday first.
fn week_dates(date: NaiveDate) -> Vec<NaiveDate> {
    let start = date - Duration::days(sunday_lead(date.weekday()));
    (0..7).map(|i| start + Duration::days(i)).collect()
}

/// Inclusive-exclusive local-date span the given view covers, used to
/// build the `from`/`to` query the server expands recurrence over. We
/// pad the month view to whole grid weeks so appointments on
/// leading/trailing days from adjacent months still show.
// SPEC-14.2.3: month view pads to whole grid weeks (Sunday first), week
// view is the 7 days starting Sunday, day view is the single active day.
fn visible_range(active: NaiveDate, view: CalendarView) -> (NaiveDate, NaiveDate) {
    match view {
        CalendarView::Month => {
            let cells = calendar_cells(active);
            let first = cells.first().map(|c| c.0).unwrap_or(active);
            let last = cells.last().map(|c| c.0).unwrap_or(active);
            (first, last + Duration::days(1))
        }
        CalendarView::Week => {
            let dates = week_dates(active);
            let first = dates.first().copied().unwrap_or(active);
            (first, first + Duration::days(7))
        }
        CalendarView::Day => (active, active + Duration::days(1)),
    }
}

/// Convert a local date to the UTC instant at its 00:00 local boundary.
/// `from`/`to` go to the server as RFC 3339 UTC; building them from the
/// local midnight keeps the visible local range aligned with what the
/// user sees regardless of the browser's offset.
// SPEC-14.2.9: every date/time shown or queried is interpreted in the
// user's profile timezone and converted to UTC at the local midnight
// boundary, so the visible range matches what the user sees.
fn local_date_start_utc(d: NaiveDate) -> DateTime<Utc> {
    let naive = d.and_hms_opt(0, 0, 0).unwrap_or_else(|| {
        // 00:00 is always valid; this branch is unreachable in practice.
        d.and_time(chrono::NaiveTime::MIN)
    });
    match user_timezone().from_local_datetime(&naive) {
        chrono::LocalResult::Single(dt) => dt.with_timezone(&Utc),
        chrono::LocalResult::Ambiguous(dt, _) => dt.with_timezone(&Utc),
        // DST gap: fall back to treating the naive value as UTC.
        chrono::LocalResult::None => Utc.from_utc_datetime(&naive),
    }
}

/// Parse a `<input type="datetime-local">` value (`YYYY-MM-DDTHH:MM`,
/// optionally with seconds) as a local wall-clock time and convert to
/// UTC for the API. Returns `None` on a malformed / empty value so the
/// form can surface a validation error instead of sending garbage.
fn parse_local_datetime_to_utc(s: &str) -> Option<DateTime<Utc>> {
    let s = s.trim();
    if s.is_empty() {
        return None;
    }
    let naive = NaiveDateTime::parse_from_str(s, "%Y-%m-%dT%H:%M:%S")
        .or_else(|_| NaiveDateTime::parse_from_str(s, "%Y-%m-%dT%H:%M"))
        .ok()?;
    match user_timezone().from_local_datetime(&naive) {
        chrono::LocalResult::Single(dt) => Some(dt.with_timezone(&Utc)),
        chrono::LocalResult::Ambiguous(dt, _) => Some(dt.with_timezone(&Utc)),
        chrono::LocalResult::None => Some(Utc.from_utc_datetime(&naive)),
    }
}

/// Format a UTC instant as the `YYYY-MM-DDTHH:MM` string a
/// `datetime-local` input expects, in the browser's local zone.
fn utc_to_datetime_local_value(dt: DateTime<Utc>) -> String {
    dt.with_timezone(&user_timezone())
        .format("%Y-%m-%dT%H:%M")
        .to_string()
}

/// Format a UTC instant as the `YYYY-MM-DD` string a `date` input expects,
/// in the browser's local zone. Used by the all-day / multi-day editor.
fn utc_to_date_value(dt: DateTime<Utc>) -> String {
    dt.with_timezone(&user_timezone())
        .format("%Y-%m-%d")
        .to_string()
}

/// Parse a `<input type="date">` value (`YYYY-MM-DD`) into a `NaiveDate`.
/// Returns `None` on a malformed / empty value so the form can surface a
/// validation error.
fn parse_date_value(s: &str) -> Option<NaiveDate> {
    let s = s.trim();
    if s.is_empty() {
        return None;
    }
    NaiveDate::parse_from_str(s, "%Y-%m-%d").ok()
}

/// Sentinel value the duration `Select` uses for the "Custom" path, where
/// the user picks an explicit End instead of a preset increment.
const DURATION_CUSTOM: &str = "custom";

/// Preset duration increments offered by the appointment form, plus a
/// "Custom" entry that switches to an explicit End-time picker. The integer
/// values are minutes; `DURATION_CUSTOM` is the sentinel for the custom
/// path.
fn duration_options() -> Vec<SelectOption> {
    vec![
        SelectOption::new("15", "15 min"),
        SelectOption::new("30", "30 min"),
        SelectOption::new("45", "45 min"),
        SelectOption::new("60", "1 hour"),
        SelectOption::new("90", "1 hour 30 min"),
        SelectOption::new("120", "2 hours"),
        SelectOption::new(DURATION_CUSTOM, "Custom"),
    ]
}

/// Add `minutes` to a `datetime-local` Start string and re-render the result
/// as a `datetime-local` value in the browser's local zone. Parses via the
/// same local path as Start, so the derived End display stays consistent with
/// what the user typed. Returns `None` when Start is malformed/empty.
fn add_minutes_to_local(start_value: &str, minutes: i64) -> Option<String> {
    let start = parse_local_datetime_to_utc(start_value)?;
    Some(utc_to_datetime_local_value(
        start + Duration::minutes(minutes),
    ))
}

/// Client `maxlength` caps for the appointment text fields. The
/// server stays the source of truth; these are UX nicety bounds that stop a
/// field from growing without limit before submit.
const APPT_TITLE_MAX: i64 = 255;
const APPT_LOCATION_MAX: i64 = 255;
const APPT_DESCRIPTION_MAX: i64 = 2000;

/// Validate a recurrence value as an RFC 5545 RRULE. The server
/// expands the series from this rule, so a malformed rule would be persisted
/// and then fail (or silently misbehave) during expansion with no feedback to
/// the user. We parse it client-side and reject before submit; the server
/// stays the source of truth.
///
/// This validates structure (a `;`-separated list of `KEY=VALUE` parts), that
/// a valid `FREQ` is present, that every key is a known RRULE part, that
/// `COUNT` and `UNTIL` are not both set, and that the common numeric / keyword
/// values are well-formed. It does not evaluate the rule semantically.
// SPEC-14.2.22: a recurrence value is rejected before submit unless it is
// a well-formed RFC 5545 RRULE: a known FREQ is present, every part is a
// recognised RRULE key, COUNT and UNTIL are not both set, and numeric /
// BYDAY / UNTIL / WKST values are well-formed; each failure returns a
// specific inline message.
fn validate_rrule(rule: &str) -> Result<(), String> {
    // An RRULE is a fixed ASCII grammar, and a pasted rule is
    // exactly the kind of value that carries an invisible character.
    let rule = crate::utils::text::clean_strict(rule);
    let rule = rule.as_str();
    // Tolerate an optional `RRULE:` prefix (some pastes include it).
    let body = rule
        .trim()
        .strip_prefix("RRULE:")
        .or_else(|| rule.trim().strip_prefix("rrule:"))
        .unwrap_or(rule.trim())
        .trim();
    if body.is_empty() {
        return Err("Enter an RFC 5545 recurrence rule, e.g. FREQ=WEEKLY;BYDAY=MO.".to_string());
    }

    const FREQ_VALUES: [&str; 7] = [
        "SECONDLY", "MINUTELY", "HOURLY", "DAILY", "WEEKLY", "MONTHLY", "YEARLY",
    ];
    const KNOWN_PARTS: [&str; 14] = [
        "FREQ",
        "UNTIL",
        "COUNT",
        "INTERVAL",
        "BYSECOND",
        "BYMINUTE",
        "BYHOUR",
        "BYDAY",
        "BYMONTHDAY",
        "BYYEARDAY",
        "BYWEEKNO",
        "BYMONTH",
        "BYSETPOS",
        "WKST",
    ];
    const WEEKDAYS: [&str; 7] = ["MO", "TU", "WE", "TH", "FR", "SA", "SU"];

    let mut has_freq = false;
    let mut has_count = false;
    let mut has_until = false;

    for part in body.split(';') {
        if part.is_empty() {
            return Err("Recurrence rule has an empty part; remove the stray ';'.".to_string());
        }
        let Some((key_raw, value)) = part.split_once('=') else {
            return Err(format!(
                "Recurrence part '{part}' is not in KEY=VALUE form."
            ));
        };
        let key = key_raw.to_ascii_uppercase();
        if !KNOWN_PARTS.contains(&key.as_str()) {
            return Err(format!("'{key_raw}' is not a valid RRULE part."));
        }
        if value.is_empty() {
            return Err(format!("Recurrence part '{key}' has no value."));
        }
        let upper = value.to_ascii_uppercase();
        match key.as_str() {
            "FREQ" => {
                if !FREQ_VALUES.contains(&upper.as_str()) {
                    return Err(format!("FREQ '{value}' is not a valid frequency."));
                }
                has_freq = true;
            }
            "COUNT" => {
                has_count = true;
                if !matches!(value.parse::<u32>(), Ok(n) if n >= 1) {
                    return Err("COUNT must be a positive whole number.".to_string());
                }
            }
            "INTERVAL" => {
                if !matches!(value.parse::<u32>(), Ok(n) if n >= 1) {
                    return Err("INTERVAL must be a positive whole number.".to_string());
                }
            }
            "UNTIL" => {
                has_until = true;
                if !is_valid_until(&upper) {
                    return Err(
                        "UNTIL must be an RFC 5545 date or date-time, e.g. 20261231T235959Z."
                            .to_string(),
                    );
                }
            }
            "BYDAY" => {
                for token in value.split(',') {
                    if !is_valid_byday(token, &WEEKDAYS) {
                        return Err(format!("BYDAY value '{token}' is invalid."));
                    }
                }
            }
            "WKST" => {
                if !WEEKDAYS.contains(&upper.as_str()) {
                    return Err(format!("WKST '{value}' must be a weekday like MO."));
                }
            }
            // Remaining BY* parts are comma-separated, optionally signed integers.
            _ => {
                for token in value.split(',') {
                    let digits = token.strip_prefix(['+', '-']).unwrap_or(token);
                    if digits.is_empty() || digits.parse::<u32>().is_err() {
                        return Err(format!("{key} value '{token}' must be a whole number."));
                    }
                }
            }
        }
    }

    if !has_freq {
        return Err("Recurrence rule must include a FREQ, e.g. FREQ=WEEKLY.".to_string());
    }
    if has_count && has_until {
        return Err("Recurrence rule cannot set both COUNT and UNTIL.".to_string());
    }
    Ok(())
}

/// A `BYDAY` token: an optional signed ordinal followed by a two-letter
/// weekday code (e.g. `MO`, `2MO`, `-1SU`).
fn is_valid_byday(token: &str, weekdays: &[&str; 7]) -> bool {
    let t = token.to_ascii_uppercase();
    if !t.is_ascii() || t.len() < 2 {
        return false;
    }
    let (ord, day) = t.split_at(t.len() - 2);
    if !weekdays.contains(&day) {
        return false;
    }
    if ord.is_empty() {
        return true;
    }
    let digits = ord.strip_prefix(['+', '-']).unwrap_or(ord);
    !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit())
}

/// An `UNTIL` value: an RFC 5545 DATE (`YYYYMMDD`) or DATE-TIME
/// (`YYYYMMDDTHHMMSS`, optionally suffixed `Z` for UTC).
fn is_valid_until(value: &str) -> bool {
    let (date, time) = match value.split_once('T') {
        Some((d, t)) => (d, Some(t)),
        None => (value, None),
    };
    if date.len() != 8 || !date.chars().all(|c| c.is_ascii_digit()) {
        return false;
    }
    match time {
        None => true,
        Some(t) => {
            let t = t.strip_suffix('Z').unwrap_or(t);
            t.len() == 6 && t.chars().all(|c| c.is_ascii_digit())
        }
    }
}

/// Profile-tz clock label like `9:00 AM` for an appointment start/end.
fn time_label(dt: DateTime<Utc>) -> String {
    dt.with_timezone(&user_timezone())
        .format("%-I:%M %p")
        .to_string()
}

/// Profile-tz date an appointment falls on (used to bucket into day cells).
fn local_date(dt: DateTime<Utc>) -> NaiveDate {
    dt.with_timezone(&user_timezone()).date_naive()
}

/// Profile-tz hour-of-day as a float (e.g. 14.5 for 2:30 PM) for positioning
/// blocks in the week/day time grids.
fn local_hour_f(dt: DateTime<Utc>) -> f64 {
    let local = dt.with_timezone(&user_timezone());
    local.hour() as f64 + local.minute() as f64 / 60.0
}

/// Tailwind block color keyed on appointment type. Falls back to slate
/// for unknown types so a future server-side type still renders.
fn type_color(appointment_type: &str) -> &'static str {
    match appointment_type {
        "ticket" => "bg-blue-600",
        "project" => "bg-green-700", // green-600 is 3.22:1 on white text (AA fail); -700 = 4.95:1
        "meeting" => "bg-purple-600",
        "other" => "bg-gray-600", // theme-guard-allow: event-type data-viz dot palette
        _ => "bg-slate-600",
    }
}

/// Lighter type color for the month-grid chips (which sit on a white
/// cell and need a tinted, not solid, background).
fn type_chip_class(appointment_type: &str) -> &'static str {
    match appointment_type {
        "ticket" => "bg-blue-100 dark:bg-blue-900 text-blue-700 dark:text-blue-300",
        "project" => "bg-green-100 dark:bg-green-900 text-green-700 dark:text-green-300",
        "meeting" => "bg-purple-100 dark:bg-purple-900 text-purple-700 dark:text-purple-300",
        _ => "bg-gray-100 dark:bg-gray-700 text-gray-700 dark:text-gray-300", // theme-guard-allow: event-type data-viz chip palette (unknown fallback, sibling of blue/green/purple)
    }
}

/// Human label for an appointment type, surfaced in each event
/// block's `title` so the type is conveyed non-visually (fill color alone
/// is not an accessible cue). Labels mirror `appointment_type_options`.
fn appointment_type_label(appointment_type: &str) -> &'static str {
    match appointment_type {
        "ticket" => "Ticket",
        "project" => "Project",
        "meeting" => "Meeting",
        "other" => "Other",
        _ => "Appointment",
    }
}

/// A Tailwind opacity fragment for appointments whose end time has
/// already passed, so elapsed events read as muted across every view. Empty for
/// current/future appointments. Paired with the blocks' existing `hover:opacity-*`
/// so hovering a past event un-mutes it. Back-dating is intentional (tracking),
/// so past appointments are shown, just dimmed.
// SPEC-14.2.12: an appointment whose end time has passed renders muted
// (not hidden) across every view; back-dating is intentional for tracking.
fn past_class(appt: &AppointmentResponse) -> &'static str {
    if appt.end_time < Utc::now() {
        "opacity-50"
    } else {
        ""
    }
}

/// Appointment type options shared by the create/edit form and any
/// type-driven UI. Values match the server's CHECK constraint
/// (`ticket`, `project`, `meeting`, `other`).
// SPEC-14.2.14: appointment_type is one of ticket, project, meeting,
// other, matching the server's CHECK constraint.
fn appointment_type_options() -> Vec<SelectOption> {
    vec![
        SelectOption::new("meeting", "Meeting"),
        SelectOption::new("ticket", "Ticket"),
        SelectOption::new("project", "Project"),
        SelectOption::new("other", "Other"),
    ]
}

/// Appointment status options (server CHECK: scheduled / in_progress /
/// completed / cancelled). Only surfaced in the edit form.
// SPEC-14.2.14: status is one of scheduled, in_progress, completed,
// cancelled, matching the server's CHECK constraint.
fn appointment_status_options() -> Vec<SelectOption> {
    vec![
        SelectOption::new("scheduled", "Scheduled"),
        SelectOption::new("in_progress", "In Progress"),
        SelectOption::new("completed", "Completed"),
        SelectOption::new("cancelled", "Cancelled"),
    ]
}

/// Scheduling-template `kind` options for the management form.
/// Values match the server CHECK (`dispatch` / `calendar`).
// SPEC-14.2.15: template kind is one of dispatch, calendar, matching the
// server's CHECK constraint.
fn template_kind_options() -> Vec<SelectOption> {
    vec![
        SelectOption::new("dispatch", "Dispatch (on-site work)"),
        SelectOption::new("calendar", "Calendar (client calls / status updates)"),
    ]
}

/// Human label for a template `kind` value, used in picker option labels and
/// the management list. Falls back to the raw value for an unknown kind.
fn template_kind_label(kind: &str) -> &'static str {
    match kind {
        "dispatch" => "Dispatch",
        "calendar" => "Calendar",
        _ => "Template",
    }
}

/// Render a duration in minutes as a compact `2h`, `1h 30m`, or `45m` label
/// for template picker options.
fn humanize_minutes(minutes: i32) -> String {
    let minutes = minutes.max(0);
    let h = minutes / 60;
    let m = minutes % 60;
    match (h, m) {
        (0, m) => format!("{m}m"),
        (h, 0) => format!("{h}h"),
        (h, m) => format!("{h}h {m}m"),
    }
}

/// Picker option label for a template, e.g.
/// `Dispatch: On-site visit (2h)`. Lets the dispatcher tell the
/// kind and length apart at a glance.
fn template_option_label(t: &SchedulingTemplateResponse) -> String {
    format!(
        "{}: {} ({})",
        template_kind_label(&t.kind),
        t.name,
        humanize_minutes(t.duration_minutes)
    )
}

/// Advisory helper text describing a dispatch template's travel buffers, or
/// `None` when both are zero / the template is a calendar template.
/// The buffers are display-only for this issue: the saved
/// appointment spans only the on-site duration.
// SPEC-14.2.15: travel buffers are meaningful only for a dispatch
// template; a calendar template's buffers are always zero and never
// surfaced.
fn travel_buffer_help(t: &SchedulingTemplateResponse) -> Option<String> {
    if t.kind != "dispatch" {
        return None;
    }
    let before = t.travel_before_minutes.max(0);
    let after = t.travel_after_minutes.max(0);
    match (before, after) {
        (0, 0) => None,
        (b, 0) => Some(format!("Includes {} travel before.", humanize_minutes(b))),
        (0, a) => Some(format!("Includes {} travel after.", humanize_minutes(a))),
        (b, a) => Some(format!(
            "Includes {} travel before and {} after.",
            humanize_minutes(b),
            humanize_minutes(a)
        )),
    }
}

/// Fetch the tenant's scheduling templates for the picker / management page.
/// `kind` filters server-side to one kind (`dispatch` /
/// `calendar`); `None` fetches both. Returns an empty vec on failure so the
/// picker just shows the blank-appointment default. Reads the tenant
/// generation so it re-runs on an org switch, mirroring
/// [`use_users_resource`].
fn use_templates_resource(kind: Option<&'static str>) -> Resource<Vec<SchedulingTemplateResponse>> {
    use_resource(move || async move {
        let _gen = crate::hooks::fetch::active_tenant_generation();
        #[cfg(feature = "app")]
        {
            let path = match kind {
                Some(k) => format!("/scheduling-templates?kind={k}"),
                None => "/scheduling-templates".to_string(),
            };
            crate::hooks::fetch::api::get_all_authed::<SchedulingTemplateResponse>(&path)
                .await
                .unwrap_or_else(|e| {
                    // Best-effort: the picker falls back to the blank default.
                    tracing::warn!("scheduling-template load failed: {e}");
                    Vec::new()
                })
        }
        #[cfg(not(feature = "app"))]
        {
            let _ = kind;
            Vec::<SchedulingTemplateResponse>::new()
        }
    })
}

/// Fetch the tenant's users once for assignee dropdowns / technician
/// labels. Returns an empty vec on failure (the form falls back to
/// "Me"). Reads the tenant generation so it re-runs on an org switch.
///
/// `GET /api/v1/auth/users` is server-gated to Admin / Manager (see
/// `src/modules/auth/routes.rs::list_users`), so signed-in users with
/// lower roles would get a 403. Skip the fetch for them: the dropdown
/// just shows the "Select technician…" placeholder and the user can
/// only self-assign anyway. Saves a noisy console error per page load.
// SPEC-14.2.17: the user roster fetch is skipped for a signed-in user
// without manage-users permission, since the server-side endpoint is
// gated to Admin/Manager and would otherwise 403.
fn use_users_resource() -> Resource<Vec<RemoteUser>> {
    let auth = crate::hooks::use_auth();
    let can_manage = auth
        .read()
        .user
        .as_ref()
        .is_some_and(|u| u.role.can_manage_users());
    // Shared roster cache, not a per-page fetch.
    crate::hooks::use_user_roster(can_manage)
}

// ============================================================================
// Calendar page
// ============================================================================

/// Calendar page: month / week / day views over real appointments.
#[component]
pub fn CalendarPage() -> Element {
    use_page_title("Calendar");
    let today_real = user_today();
    let mut active_date = use_signal(|| today_real);
    let mut view = use_signal(|| CalendarView::Month);

    // Modal state: None = closed, Some(None) = creating, Some(Some(appt))
    // = editing that appointment.
    let mut form_state = use_signal(|| None::<Option<AppointmentResponse>>);

    let users_resource = use_users_resource();
    let users = users_resource.read_unchecked().clone().unwrap_or_default();

    // Range the active view covers, used both to build the query and to
    // re-fetch when the user navigates or switches view.
    let (range_from_date, range_to_date) = visible_range(active_date(), view());
    let from_utc = local_date_start_utc(range_from_date);
    let to_utc = local_date_start_utc(range_to_date);

    let mut appts_resource = use_resource(move || async move {
        let _gen = crate::hooks::fetch::active_tenant_generation();
        // Subscribe to reachability so the calendar auto-refetches
        // the instant the server comes back (paired with the recovery poll).
        let _reachable = crate::hooks::use_server_reachable();
        #[cfg(feature = "app")]
        {
            // Emit the UTC offset as `Z`, not `+00:00`. A literal `+`
            // in a query string URL-decodes to a space on the server
            // side, so `to_rfc3339()` produces a string that fails
            // chrono's `DateTime<Utc>` parser after decoding and the
            // request 400s. `SecondsFormat::Secs, use_z=true` yields
            // `2026-05-31T04:00:00Z` which round-trips cleanly.
            // SPEC-14.2.1: appointments for the visible range are fetched from
            // GET /calendar/appointments?from=<rfc3339>&to=<rfc3339>, with the
            // UTC offset emitted as a literal Z so the query string survives
            // URL decoding.
            let path = format!(
                "/calendar/appointments?from={}&to={}",
                from_utc.to_rfc3339_opts(SecondsFormat::Secs, true),
                to_utc.to_rfc3339_opts(SecondsFormat::Secs, true)
            );
            crate::hooks::fetch::api::get_authed::<PaginatedAppointments>(&path)
                .await
                .map(|p| p.data)
        }
        #[cfg(not(feature = "app"))]
        {
            let _ = (from_utc, to_utc);
            Ok::<Vec<AppointmentResponse>, String>(Vec::new())
        }
    });

    let appts_snapshot = appts_resource.read_unchecked();
    let is_loading = appts_snapshot.is_none();
    let fetch_failed = matches!(*appts_snapshot, Some(Err(_)));
    let appointments: Vec<AppointmentResponse> = match &*appts_snapshot {
        Some(Ok(list)) => list.clone(),
        _ => Vec::new(),
    };

    // A failed load while the server is flagged down is an outage,
    // not an empty calendar - render the honest unavailable state (which keeps
    // the nav + banner) instead of an empty grid. A fetch that fails while the
    // server is still reachable (a 4xx) keeps the inline banner below. Writes
    // are blocked while down; `can_mutate` disables the New Appointment button
    // and the create/edit modal's Save + Delete.
    // SPEC-14.2.25: a failed fetch while the server is flagged unreachable
    // renders ContentUnavailable instead of an empty grid; a failed fetch
    // while still reachable keeps the inline error banner below and treats
    // the result as an empty list. SPEC-14.2.16: write actions are disabled
    // while the server is unreachable.
    let reachable = crate::hooks::use_server_reachable();
    let can_mutate = crate::hooks::use_can_mutate();
    let can_write = crate::hooks::use_auth().read().can_write();
    if fetch_failed && !reachable {
        return rsx! {
            crate::components::ContentUnavailable { title: "Calendar".to_string() }
        };
    }

    let header_label = {
        let d = active_date();
        match view() {
            CalendarView::Month => format!(
                "{} {}",
                crate::utils::datetime::month_name(d.month()),
                d.year()
            ),
            CalendarView::Week => {
                let dates = week_dates(d);
                let (first, last) = (
                    dates.first().copied().unwrap_or(d),
                    dates.last().copied().unwrap_or(d),
                );
                format!(
                    "{} {} - {} {}, {}",
                    crate::utils::datetime::month_name(first.month()),
                    first.day(),
                    crate::utils::datetime::month_name(last.month()),
                    last.day(),
                    last.year()
                )
            }
            CalendarView::Day => d.format("%A, %B %-d, %Y").to_string(),
        }
    };

    // Prev/next step depends on the active view.
    let go_prev = move |_| {
        let d = active_date();
        let next = match view() {
            CalendarView::Month => shift_months(d, -1),
            CalendarView::Week => d - Duration::days(7),
            CalendarView::Day => d - Duration::days(1),
        };
        active_date.set(next);
    };
    let go_next = move |_| {
        let d = active_date();
        let next = match view() {
            CalendarView::Month => shift_months(d, 1),
            CalendarView::Week => d + Duration::days(7),
            CalendarView::Day => d + Duration::days(1),
        };
        active_date.set(next);
    };

    rsx! {
        PageHeader {
            title: "Calendar",
            actions: rsx! {
                Button {
                    variant: ButtonVariant::Primary,
                    // Block creating an appointment while the server is down.
                    disabled: !can_mutate || !can_write,
                    title: (!can_mutate).then(|| "Can't create an appointment while the server is unreachable".to_string()),
                    onclick: move |_| form_state.set(Some(None)),
                    PlusIcon { size: IconSize::Small, class: "mr-2".to_string() }
                    "New Appointment"
                }
            },
        }

        div { class: "grid grid-cols-1 lg:grid-cols-4 gap-6",
            div { class: "lg:col-span-3",
                Card { padding: false,
                    // Toolbar
                    div { class: "flex items-center justify-between p-4 border-b border-line",
                        div { class: "flex items-center space-x-4",
                            IconButton {
                                label: "Previous",
                                class: "p-2 hover:bg-surface-2 rounded",
                                onclick: go_prev,
                                ChevronLeftIcon { class: "h-5 w-5".to_string() }
                            }
                            h2 { class: "text-lg font-semibold text-content",
                                "{header_label}"
                            }
                            IconButton {
                                label: "Next",
                                class: "p-2 hover:bg-surface-2 rounded",
                                onclick: go_next,
                                ChevronRightIcon { class: "h-5 w-5".to_string() }
                            }
                        }
                        div { class: "flex space-x-2",
                            Button {
                                variant: ButtonVariant::Secondary,
                                onclick: move |_| active_date.set(today_real),
                                "Today"
                            }
                            div { class: "flex border border-line rounded-md overflow-hidden",
                                ViewToggleButton {
                                    label: "Month",
                                    active: view() == CalendarView::Month,
                                    onclick: move |_| view.set(CalendarView::Month),
                                }
                                ViewToggleButton {
                                    label: "Week",
                                    active: view() == CalendarView::Week,
                                    onclick: move |_| view.set(CalendarView::Week),
                                }
                                ViewToggleButton {
                                    label: "Day",
                                    active: view() == CalendarView::Day,
                                    onclick: move |_| view.set(CalendarView::Day),
                                }
                            }
                        }
                    }

                    div { class: "p-4",
                        if fetch_failed {
                            ErrorBanner { class: "mb-3",
                                "Could not load appointments. Refresh the page to retry."
                            }
                        }
                        if is_loading {
                            div { class: "py-12 text-center text-sm text-muted", "Loading appointments…" }
                        } else {
                            match view() {
                                CalendarView::Month => rsx! {
                                    MonthGrid {
                                        active_date: active_date(),
                                        today: today_real,
                                        appointments: appointments.clone(),
                                        onpick: move |a| form_state.set(Some(Some(a))),
                                        oncreate: move |d: NaiveDate| {
                                            active_date.set(d);
                                            form_state.set(Some(None));
                                        },
                                    }
                                },
                                CalendarView::Week => rsx! {
                                    WeekGrid {
                                        active_date: active_date(),
                                        today: today_real,
                                        appointments: appointments.clone(),
                                        onpick: move |a| form_state.set(Some(Some(a))),
                                        oncreate: move |d: NaiveDate| {
                                            active_date.set(d);
                                            form_state.set(Some(None));
                                        },
                                    }
                                },
                                CalendarView::Day => rsx! {
                                    DayGrid {
                                        active_date: active_date(),
                                        appointments: appointments.clone(),
                                        onpick: move |a| form_state.set(Some(Some(a))),
                                        oncreate: move |d: NaiveDate| {
                                            active_date.set(d);
                                            form_state.set(Some(None));
                                        },
                                    }
                                },
                            }
                        }
                    }
                }
            }

            // Sidebar: agenda for the focused day (the active date).
            div { class: "space-y-6",
                AgendaCard {
                    date: active_date(),
                    appointments: appointments.clone(),
                    users: users.clone(),
                }
            }
        }

        // Create / edit appointment modal.
        if let Some(editing) = form_state.read().clone() {
            AppointmentFormModal {
                existing: editing,
                users: users.clone(),
                default_date: active_date(),
                onclose: move |_| form_state.set(None),
                // SPEC-14.2.28: a successful save or delete refetches the
                // active resource so the view reflects server state.
                onsaved: move |_| {
                    form_state.set(None);
                    appts_resource.restart();
                },
            }
        }
    }
}

/// Does this key event mean "activate", for an element that
/// announces itself as a button?
///
/// A real `button` gets Enter and Space for free. These three calendar
/// create-targets cannot be `button`s - each one contains the appointment chips,
/// which are themselves `button`s, and a button inside a button is invalid HTML
/// that the browser silently reparents - so the behaviour is supplied by hand.
/// Both keys, because a screen reader has already announced the element as a
/// button and Space is what a button user presses.
// SPEC-14.2.8: every element that announces itself as a button
// (`role="button"`) must be activatable by Enter or Space.
fn is_activation_key(e: &KeyboardEvent) -> bool {
    e.key() == Key::Named(NamedKey::Enter) || e.key() == Key::Character(" ".to_string())
}

#[derive(Props, Clone, PartialEq)]
struct ViewToggleButtonProps {
    label: &'static str,
    active: bool,
    onclick: EventHandler<MouseEvent>,
}

#[component]
fn ViewToggleButton(props: ViewToggleButtonProps) -> Element {
    // route the active state through Button variant Primary
    // so the accent recipe is not hand-rolled here. The inactive branch
    // keeps its Ghost-flavoured hover shape (bare text with a surface-2
    // hover), which Button's Ghost variant matches. `rounded-none` on
    // both extra classes so the segmented row keeps the shared corners
    // it had before, and `aria_pressed` mirrors this control's state
    // (button-with-toggle semantics, not the tab semantics Button
    // otherwise implies).
    if props.active {
        rsx! {
            Button {
                variant: ButtonVariant::Primary,
                size: ButtonSize::Small,
                class: "rounded-none".to_string(),
                onclick: move |e| props.onclick.call(e),
                "{props.label}"
            }
        }
    } else {
        rsx! {
            Button {
                variant: ButtonVariant::Ghost,
                size: ButtonSize::Small,
                class: "rounded-none text-content".to_string(),
                onclick: move |e| props.onclick.call(e),
                "{props.label}"
            }
        }
    }
}

// ============================================================================
// Month view
// ============================================================================

#[derive(Props, Clone, PartialEq)]
struct MonthGridProps {
    active_date: NaiveDate,
    today: NaiveDate,
    appointments: Vec<AppointmentResponse>,
    onpick: EventHandler<AppointmentResponse>,
    /// Open the New Appointment modal pre-filled with the
    /// clicked day. Fired from `MonthDayCell` on empty-area click;
    /// appointment chips inside the cell stop propagation so their own
    /// onpick handler runs instead.
    oncreate: EventHandler<NaiveDate>,
}

#[component]
fn MonthGrid(props: MonthGridProps) -> Element {
    rsx! {
        div { class: "grid grid-cols-7 gap-px mb-2",
            for day in ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"] {
                div { class: "text-center text-sm font-medium text-muted py-2",
                    "{day}"
                }
            }
        }
        div { class: "grid grid-cols-7 gap-px bg-surface-2 border border-line rounded-lg overflow-hidden",
            for (date, in_active) in calendar_cells(props.active_date) {
                {
                    let day_appts: Vec<AppointmentResponse> = props
                        .appointments
                        .iter()
                        .filter(|a| local_date(a.start_time) == date)
                        .cloned()
                        .collect();
                    rsx! {
                        MonthDayCell {
                            key: "{date}",
                            date,
                            day: date.day(),
                            is_other_month: !in_active,
                            is_today: date == props.today,
                            appointments: day_appts,
                            onpick: move |a| props.onpick.call(a),
                            oncreate: move |d| props.oncreate.call(d),
                        }
                    }
                }
            }
        }
    }
}

#[derive(Props, Clone, PartialEq)]
struct MonthDayCellProps {
    date: NaiveDate,
    day: u32,
    is_other_month: bool,
    is_today: bool,
    appointments: Vec<AppointmentResponse>,
    onpick: EventHandler<AppointmentResponse>,
    oncreate: EventHandler<NaiveDate>,
}

#[component]
fn MonthDayCell(props: MonthDayCellProps) -> Element {
    // The today highlight was a flat `bg-accent-50`, which is
    // near-white in Light mode (so today blends into the surrounding
    // `bg-surface` cells - the QA "very white" report) and jarringly
    // bright in Dark mode (no dark variant). Use the project's standard
    // accent-50-light + accent-900/30-dark pair (already used by
    // `layout.rs::active_nav_class` and the inline-create dropdown rows
    // in the pickers) plus an inset accent ring so today is unambiguous
    // at WCAG AA contrast against the neutral cells in both themes.
    let bg_class = if props.is_today {
        "bg-accent-50 dark:bg-accent-900/30 ring-1 ring-inset ring-accent"
    } else {
        "bg-surface"
    };
    let text_class = if props.is_other_month {
        "text-subtle"
    } else if props.is_today {
        "text-accent font-bold"
    } else {
        "text-content"
    };
    let total = props.appointments.len();
    let cell_date = props.date;

    rsx! {
            // The whole cell is clickable; the click opens the
            // New Appointment modal pre-filled with this day. Appointment
            // chips below stop propagation so their own onpick fires instead.
            // SPEC-14.2.7: an empty-area click on a month cell opens the
            // create-appointment modal pre-filled with this day; an
            // appointment chip's own click (below) opens it for edit
            // instead and stops propagation.
            div {
                class: "min-h-24 p-2 cursor-pointer {bg_class}",
                role: "button",
                tabindex: "0",
                aria_label: "Create appointment on this day",
                onclick: move |_| props.oncreate.call(cell_date),
                // Enter and Space, because `role="button"` +
                // `tabindex="0"` already tell a screen reader this is a button.
                // `prevent_default` stops Space scrolling the page past the cell
                // the user just activated.
                onkeydown: move |e: KeyboardEvent| {
                    if is_activation_key(&e) {
                        e.prevent_default();
                        props.oncreate.call(cell_date);
                    }
                },
                span { class: "text-sm {text_class}", "{props.day}" }
                div { class: "mt-1 space-y-1",
                    for (i, appt) in props.appointments.iter().enumerate() {
                        if i < 3 {
                            {
                                let chip = type_chip_class(&appt.appointment_type);
                                let past = past_class(appt);
                                let appt_clone = appt.clone();
                                let type_label = appointment_type_label(&appt.appointment_type);
                                let chip_time = time_label(appt.start_time);
                                let chip_time_iso = appt.start_time.to_rfc3339();
                                let label = format!("{} {}", chip_time, appt.title);
                                rsx! {
                                    button {
                                        key: "{appt.id}",
                                        r#type: "button",
                                        class: "w-full text-left text-xs truncate px-1 py-0.5 rounded {chip} {past} hover:opacity-80",
                                        title: "{type_label} - {label}",
                                                                            // Keydown bubbles, and the cell around this chip now
                                        // activates on Enter/Space. Without this, Enter on a chip would
                                        // open the appointment AND the New Appointment modal behind it.
                                        // Propagation only; the browser still synthesises this button's
                                        // own click, so the chip keeps working.
                                        onkeydown: move |e: KeyboardEvent| {
                                            if is_activation_key(&e) {
                                                e.stop_propagation();
                                            }
                                        },
    onclick: move |e: MouseEvent| {
                                            e.stop_propagation();
                                            props.onpick.call(appt_clone.clone());
                                        },
                                        time { datetime: "{chip_time_iso}", "{chip_time}" }
                                        " {appt.title}"
                                    }
                                }
                            }
                        }
                    }
                    if total > 3 {
                        {
                            let remaining = total - 3;
                            rsx! { span { class: "text-xs text-muted", "+{remaining} more" } }
                        }
                    }
                }
            }
        }
}

// ============================================================================
// Week view
// ============================================================================

#[derive(Props, Clone, PartialEq)]
struct WeekGridProps {
    active_date: NaiveDate,
    today: NaiveDate,
    appointments: Vec<AppointmentResponse>,
    onpick: EventHandler<AppointmentResponse>,
    /// Open the New Appointment modal pre-filled with the
    /// clicked column's date. Fired from `DayColumn` on empty-area
    /// click; appointment blocks stop propagation.
    oncreate: EventHandler<NaiveDate>,
}

#[component]
fn WeekGrid(props: WeekGridProps) -> Element {
    let dates = week_dates(props.active_date);
    // Default the scroll to the working-hours window on mount.
    #[cfg(feature = "app")]
    use_effect(|| scroll_grid_to_work_hours("calendar-grid-scroll-week"));
    rsx! {
        div { class: "overflow-x-auto",
            div { class: "min-w-[700px]",
                // The 24-hour grid scrolls inside this box rather
                // than the page; the day-of-week header sticks to the top.
                div {
                    id: "calendar-grid-scroll-week",
                    class: "overflow-y-auto max-h-[70vh]",
                    // Day-of-week header row (time gutter + 7 day columns).
                    div { class: "grid grid-cols-[60px_repeat(7,1fr)] border-b border-line sticky top-0 z-10 bg-surface",
                        div { class: "p-2" }
                    for d in dates.iter() {
                        {
                            let is_today = *d == props.today;
                            let head_class = if is_today {
                                "p-2 text-center text-sm font-semibold text-accent border-l border-line"
                            } else {
                                "p-2 text-center text-sm font-medium text-muted border-l border-line"
                            };
                            let weekday = d.format("%a").to_string();
                            let daynum = d.day();
                            rsx! {
                                div { class: "{head_class}",
                                    div { "{weekday}" }
                                    div { class: "text-lg", "{daynum}" }
                                }
                            }
                        }
                    }
                }
                // Body: hour-labeled gutter + 7 positioned day columns.
                // `pt-2` leaves room for the 12 AM label, which sits
                // half above its line, so the sticky header does not cover it.
                div { class: "grid grid-cols-[60px_repeat(7,1fr)] pt-2",
                    // Hour gutter.
                    div { class: "relative",
                        for hour in GRID_START_HOUR..GRID_END_HOUR {
                            {
                                let label = hour_label(hour);
                                rsx! {
                                    // Each label is pinned to its own hour line;
                                    // a stacked `-mt-2` drifted 0.5rem further every hour.
                                    div { class: "relative h-12",
                                        span { class: "absolute -top-2 right-2 text-xs leading-4 text-subtle whitespace-nowrap",
                                            "{label}"
                                        }
                                    }
                                }
                            }
                        }
                    }
                    for d in dates.iter() {
                        {
                            let day = *d;
                            let day_appts: Vec<AppointmentResponse> = props
                                .appointments
                                .iter()
                                .filter(|a| local_date(a.start_time) == day)
                                .cloned()
                                .collect();
                            rsx! {
                                DayColumn {
                                    key: "{day}",
                                    day,
                                    appointments: day_appts,
                                    onpick: move |a| props.onpick.call(a),
                                    oncreate: move |d| props.oncreate.call(d),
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

/// Hour label like `7 AM` / `12 PM` for the time gutter.
fn hour_label(hour: u32) -> String {
    let suffix = if hour < 12 { "AM" } else { "PM" };
    let h12 = match hour % 12 {
        0 => 12,
        h => h,
    };
    format!("{h12} {suffix}")
}

#[derive(Props, Clone, PartialEq)]
struct DayColumnProps {
    day: NaiveDate,
    appointments: Vec<AppointmentResponse>,
    onpick: EventHandler<AppointmentResponse>,
    oncreate: EventHandler<NaiveDate>,
}

/// One day's column in the week view: an absolutely-positioned stack of
/// appointment blocks over hour divider lines.
#[component]
fn DayColumn(props: DayColumnProps) -> Element {
    let rows = (GRID_END_HOUR - GRID_START_HOUR) as usize;
    let day = props.day;
    rsx! {
            // Column-level onclick opens New Appointment pre-
            // filled with this day. Appointment blocks below stop
            // propagation so their own onpick (edit) fires instead.
            div {
                class: "relative border-l border-line cursor-pointer",
                style: "height: {rows as f64 * 3.0}rem;",
                role: "button",
                tabindex: "0",
                aria_label: "Create appointment on this day",
                onclick: move |_| props.oncreate.call(day),
                // Enter and Space, because `role="button"` +
                // `tabindex="0"` already tell a screen reader this is a button.
                // `prevent_default` stops Space scrolling the page past the cell
                // the user just activated.
                onkeydown: move |e: KeyboardEvent| {
                    if is_activation_key(&e) {
                        e.prevent_default();
                        props.oncreate.call(day);
                    }
                },
                // Hour grid lines; out-of-hours rows are muted, not struck
                // through, and remain selectable.
                for hour in GRID_START_HOUR..GRID_END_HOUR {
                    div { class: "h-12 border-b border-line {hour_shade_class(hour)}" }
                }
                // Appointment blocks. Lane layout so concurrent events sit
                // side by side instead of stacking; `key` keeps Dioxus from collapsing
                // sibling blocks.
                {
                    let lanes = overlap_lanes(&props.appointments);
                    rsx! {
                        for (i, appt) in props.appointments.iter().enumerate() {
                            {
                                let (top_pct, height_pct) = block_geometry(appt);
                                let (left_pct, width_pct) = lane_h_geometry(lanes[i]);
                                let color = type_color(&appt.appointment_type);
                                let past = past_class(appt);
                                let appt_clone = appt.clone();
                                let type_label = appointment_type_label(&appt.appointment_type);
                                let label = appt.title.clone();
                                let start_time = time_label(appt.start_time);
                                let start_time_iso = appt.start_time.to_rfc3339();
                                let end_time = time_label(appt.end_time);
                                let end_time_iso = appt.end_time.to_rfc3339();
                                let time = format!("{start_time} - {end_time}");
                                rsx! {
                                    button {
                                        key: "{appt.id}",
                                        r#type: "button",
                                        class: "absolute rounded px-1 py-0.5 text-[10px] leading-tight text-white text-left overflow-hidden shadow-sm hover:opacity-90 {color} {past}",
                                        style: "top: {top_pct:.4}%; height: {height_pct:.4}%; left: {left_pct:.4}%; width: {width_pct:.4}%;",
                                        title: "{type_label} - {time}: {label}",
                                                                            // Keydown bubbles, and the cell around this chip now
                                        // activates on Enter/Space. Without this, Enter on a chip would
                                        // open the appointment AND the New Appointment modal behind it.
                                        // Propagation only; the browser still synthesises this button's
                                        // own click, so the chip keeps working.
                                        onkeydown: move |e: KeyboardEvent| {
                                            if is_activation_key(&e) {
                                                e.stop_propagation();
                                            }
                                        },
    onclick: move |e: MouseEvent| {
                                            e.stop_propagation();
                                            props.onpick.call(appt_clone.clone());
                                        },
                                        div { class: "font-medium truncate", "{label}" }
                                        div { class: "truncate opacity-90",
                                            time { datetime: "{start_time_iso}", "{start_time}" }
                                            " - "
                                            time { datetime: "{end_time_iso}", "{end_time}" }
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

/// Offset% + size% of a `[start_h, end_h)` hour span within the
/// full midnight-to-midnight grid. Shared by the day/week and dispatch
/// blocks and the dispatch availability bands: all map hour-of-day linearly onto
/// 0..100% with NO clamp into a working-hours sub-window, so a 2 AM or
/// 11 PM slot lands at its true position instead of being pinned to the
/// old 7 AM / 7 PM edges. Values are clamped only to the grid itself
/// (`0..24`). `min_size` floors the visible extent so a short or
/// zero-length item stays tappable.
fn span_geometry(start_h: f64, end_h: f64, min_size: f64) -> (f64, f64) {
    let start = start_h.clamp(0.0, GRID_TOTAL_HOURS);
    let end = end_h.clamp(start, GRID_TOTAL_HOURS);
    let offset = start / GRID_TOTAL_HOURS * 100.0;
    let size = ((end - start) / GRID_TOTAL_HOURS * 100.0).max(min_size);
    (offset, size)
}

/// Start/end hour-of-day (profile tz) for an appointment on its start date.
/// An event whose end falls on a later local date (crosses midnight) is
/// extended to end-of-grid so it fills to the bottom of the day rather than
/// inverting once its end hour wraps below the start.
fn local_hour_span(appt: &AppointmentResponse) -> (f64, f64) {
    let start = local_hour_f(appt.start_time);
    let end = if local_date(appt.end_time) > local_date(appt.start_time) {
        GRID_TOTAL_HOURS
    } else {
        local_hour_f(appt.end_time)
    };
    (start, end)
}

/// Top offset + height as percentages of the full-day grid for a week/day
/// appointment block.
fn block_geometry(appt: &AppointmentResponse) -> (f64, f64) {
    let (start, end) = local_hour_span(appt);
    span_geometry(start, end, 3.0)
}

/// Split overlapping appointments into side-by-side lanes so concurrent
/// events are all visible instead of stacking on one slot. Pure over the time
/// intervals; [`overlap_lanes`] adapts `AppointmentResponse`s to it.
///
/// Returns, per input index, `(lane, lane_count)`: `lane` is the 0-based column
/// and `lane_count` the number of columns the slot is split into for that
/// appointment's overlap cluster, so `width = 1/lane_count` and
/// `left = lane/lane_count`. Every event in a connected overlap cluster shares
/// the cluster's column count (the conventional calendar layout), guaranteeing
/// no two blocks visually overlap.
// SPEC-14.2.27: overlapping appointments are split into side-by-side
// lanes so no two overlapping blocks visually collide; every event in a
// connected overlap cluster shares that cluster's column count.
fn lanes_from_intervals(intervals: &[(DateTime<Utc>, DateTime<Utc>)]) -> Vec<(usize, usize)> {
    let n = intervals.len();
    let mut result = vec![(0usize, 1usize); n];
    if n == 0 {
        return result;
    }
    // Process in start order (ties broken by end) so greedy lane reuse is correct.
    let mut order: Vec<usize> = (0..n).collect();
    order.sort_by(|&a, &b| {
        intervals[a]
            .0
            .cmp(&intervals[b].0)
            .then(intervals[a].1.cmp(&intervals[b].1))
    });

    let mut cluster: Vec<usize> = Vec::new(); // original indices in the open cluster
    let mut lane_end: Vec<DateTime<Utc>> = Vec::new(); // current end time per lane
    let mut cluster_end: Option<DateTime<Utc>> = None; // max end across the cluster

    for &i in &order {
        let (s, e) = intervals[i];
        // A start at/after the whole cluster's end closes the cluster: stamp the
        // column count on its members and reset for the next disjoint group.
        if cluster_end.is_some_and(|c| s >= c) {
            let cols = lane_end.len().max(1);
            for &j in &cluster {
                result[j].1 = cols;
            }
            cluster.clear();
            lane_end.clear();
            cluster_end = None;
        }
        // First lane whose last event has ended by `s`; else open a new lane.
        let lane = match lane_end.iter().position(|le| *le <= s) {
            Some(li) => {
                lane_end[li] = e;
                li
            }
            None => {
                lane_end.push(e);
                lane_end.len() - 1
            }
        };
        result[i].0 = lane;
        cluster.push(i);
        cluster_end = Some(cluster_end.map_or(e, |c| c.max(e)));
    }
    // Close the final cluster.
    let cols = lane_end.len().max(1);
    for &j in &cluster {
        result[j].1 = cols;
    }
    result
}

/// Lane layout for a day's appointments (see [`lanes_from_intervals`]).
fn overlap_lanes(appts: &[AppointmentResponse]) -> Vec<(usize, usize)> {
    let intervals: Vec<(DateTime<Utc>, DateTime<Utc>)> =
        appts.iter().map(|a| (a.start_time, a.end_time)).collect();
    lanes_from_intervals(&intervals)
}

/// Turn a `(lane, lane_count)` assignment into `(left%, width%)` across
/// the column, leaving a small seam between split blocks (and a hair of right
/// margin when an event is alone, matching the previous inset look).
fn lane_h_geometry((lane, cols): (usize, usize)) -> (f64, f64) {
    let cols = cols.max(1);
    let col_w = 100.0 / cols as f64;
    let left = lane as f64 * col_w;
    let gap = if cols > 1 { 1.5 } else { 1.0 };
    let width = (col_w - gap).max(1.0);
    (left, width)
}

// ============================================================================
// Day view
// ============================================================================

#[derive(Props, Clone, PartialEq)]
struct DayGridProps {
    active_date: NaiveDate,
    appointments: Vec<AppointmentResponse>,
    onpick: EventHandler<AppointmentResponse>,
    /// Open the New Appointment modal pre-filled with
    /// `active_date` on empty-area click. Appointment blocks stop
    /// propagation so the edit path fires for them instead.
    oncreate: EventHandler<NaiveDate>,
}

#[component]
fn DayGrid(props: DayGridProps) -> Element {
    let day = props.active_date;
    let day_appts: Vec<AppointmentResponse> = props
        .appointments
        .iter()
        .filter(|a| local_date(a.start_time) == day)
        .cloned()
        .collect();
    let rows = (GRID_END_HOUR - GRID_START_HOUR) as usize;
    // Default the scroll to the working-hours window on mount.
    #[cfg(feature = "app")]
    use_effect(|| scroll_grid_to_work_hours("calendar-grid-scroll-day"));

    rsx! {
            if day_appts.is_empty() {
                div { class: "mb-3 text-sm text-muted", "No appointments scheduled for this day." }
            }
            // The 24-hour grid scrolls inside its own box, opening on
            // the working-hours window, rather than the whole page scrolling.
            div {
                id: "calendar-grid-scroll-day",
                class: "overflow-y-auto max-h-[70vh]",
                // `pt-2` leaves room for the 12 AM label, which sits half
                // above its line, so it is not clipped at the scroll-box top edge.
                div { class: "grid grid-cols-[80px_1fr] pt-2",
                // Hour gutter.
                div {
                    for hour in GRID_START_HOUR..GRID_END_HOUR {
                        {
                            let label = hour_label(hour);
                            rsx! {
                                // Pinned to its hour line, not stacked with `-mt-2`.
                                div { class: "relative h-16",
                                    span { class: "absolute -top-2 right-3 text-xs leading-4 text-subtle whitespace-nowrap",
                                        "{label}"
                                    }
                                }
                            }
                        }
                    }
                }
                // Single positioned column (taller rows than the week view).
                // Column-level onclick opens New Appointment.
                div {
                    class: "relative border-l border-line cursor-pointer",
                    style: "height: {rows as f64 * 4.0}rem;",
                    role: "button",
                    tabindex: "0",
                    aria_label: "Create appointment on this day",
                    onclick: move |_| props.oncreate.call(day),
                    // Enter and Space, because `role="button"` +
                    // `tabindex="0"` already tell a screen reader this is a button.
                    // `prevent_default` stops Space scrolling the page past the cell
                    // the user just activated.
                    onkeydown: move |e: KeyboardEvent| {
                        if is_activation_key(&e) {
                            e.prevent_default();
                            props.oncreate.call(day);
                        }
                    },
                    for hour in GRID_START_HOUR..GRID_END_HOUR {
                        div { class: "h-16 border-b border-line {hour_shade_class(hour)}" }
                    }
                    // Lane layout so concurrent events sit side by side;
                    // `key` keeps Dioxus from collapsing sibling blocks.
                    {
                        let lanes = overlap_lanes(&day_appts);
                        rsx! {
                            for (i, appt) in day_appts.iter().enumerate() {
                                {
                                    let (top_pct, height_pct) = block_geometry(appt);
                                    let (left_pct, width_pct) = lane_h_geometry(lanes[i]);
                                    let color = type_color(&appt.appointment_type);
                                    let past = past_class(appt);
                                    let appt_clone = appt.clone();
                                    let type_label = appointment_type_label(&appt.appointment_type);
                                    let label = appt.title.clone();
                                    let start_time = time_label(appt.start_time);
                                    let start_time_iso = appt.start_time.to_rfc3339();
                                    let end_time = time_label(appt.end_time);
                                    let end_time_iso = appt.end_time.to_rfc3339();
                                    let time = format!("{start_time} - {end_time}");
                                    let location = appt.location.clone().unwrap_or_default();
                                    rsx! {
                                        button {
                                            key: "{appt.id}",
                                            r#type: "button",
                                            class: "absolute rounded-md px-2 py-1 text-xs text-white text-left overflow-hidden shadow-sm hover:opacity-90 {color} {past}",
                                            style: "top: {top_pct:.4}%; height: {height_pct:.4}%; left: {left_pct:.4}%; width: {width_pct:.4}%;",
                                            title: "{type_label} - {time}: {label}",
                                                                                    // Keydown bubbles, and the cell around this chip now
                                            // activates on Enter/Space. Without this, Enter on a chip would
                                            // open the appointment AND the New Appointment modal behind it.
                                            // Propagation only; the browser still synthesises this button's
                                            // own click, so the chip keeps working.
                                            onkeydown: move |e: KeyboardEvent| {
                                                if is_activation_key(&e) {
                                                    e.stop_propagation();
                                                }
                                            },
    onclick: move |e: MouseEvent| {
                                                e.stop_propagation();
                                                props.onpick.call(appt_clone.clone());
                                            },
                                            div { class: "font-medium truncate", "{label}" }
                                            div { class: "opacity-90",
                                                time { datetime: "{start_time_iso}", "{start_time}" }
                                                " - "
                                                time { datetime: "{end_time_iso}", "{end_time}" }
                                            }
                                            if !location.is_empty() {
                                                div { class: "truncate opacity-90", "{location}" }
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

// ============================================================================
// Sidebar agenda
// ============================================================================

#[derive(Props, Clone, PartialEq)]
struct AgendaCardProps {
    date: NaiveDate,
    appointments: Vec<AppointmentResponse>,
    users: Vec<RemoteUser>,
}

#[component]
fn AgendaCard(props: AgendaCardProps) -> Element {
    let mut day_appts: Vec<AppointmentResponse> = props
        .appointments
        .iter()
        .filter(|a| local_date(a.start_time) == props.date)
        .cloned()
        .collect();
    day_appts.sort_by_key(|a| a.start_time);
    let heading = props.date.format("%A, %b %-d").to_string();

    rsx! {
        Card { title: "{heading}",
            if day_appts.is_empty() {
                p { class: "text-sm text-muted", "Nothing scheduled." }
            } else {
                div { class: "space-y-3",
                    for appt in day_appts.iter() {
                        {
                            let border = match appt.appointment_type.as_str() {
                                "ticket" => "border-l-blue-500",
                                "project" => "border-l-green-500",
                                "meeting" => "border-l-purple-500",
                                _ => "border-l-gray-500",
                            };
                            let past = past_class(appt);
                            let time = time_label(appt.start_time);
                            let time_iso = appt.start_time.to_rfc3339();
                            let title = appt.title.clone();
                            // Prefer the server-sent
                            // `assigned_to_name`; fall back to the
                            // roster for an older server or a row
                            // whose LEFT JOIN missed.
                            let who = appt
                                .assigned_to_name
                                .clone()
                                .filter(|s| !s.is_empty())
                                .or_else(|| {
                                    props
                                        .users
                                        .iter()
                                        .find(|u| u.id == appt.assigned_to_id)
                                        .and_then(|u| u.display_name())
                                })
                                .unwrap_or_default();
                            rsx! {
                                div { class: "border-l-4 {border} bg-surface-2 p-3 rounded-r {past}",
                                    p { class: "text-xs text-muted", time { datetime: "{time_iso}", "{time}" } }
                                    p { class: "font-medium text-content", "{title}" }
                                    if !who.is_empty() {
                                        p { class: "text-xs text-muted", "{who}" }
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
// Create / edit appointment modal
// ============================================================================

#[derive(Props, Clone, PartialEq)]
struct AppointmentFormModalProps {
    /// `None` => create a new appointment; `Some(appt)` => edit it.
    existing: Option<AppointmentResponse>,
    users: Vec<RemoteUser>,
    /// Date to seed a brand-new appointment with (the active calendar day).
    default_date: NaiveDate,
    onclose: EventHandler<()>,
    onsaved: EventHandler<()>,
}

#[component]
fn AppointmentFormModal(props: AppointmentFormModalProps) -> Element {
    // Read the signed-in user's id unconditionally (rules of hooks) to
    // default the assignee on a new appointment.
    let auth = crate::hooks::use_auth();
    let signed_in_user_id = auth.read().user.as_ref().map(|u| u.id);
    // Gate the write actions (Save / Delete) on server reachability.
    // The modal is reachable from an appointment click even during an outage,
    // so the actual mutating buttons carry the guard, mirroring approvals.rs.
    let can_mutate = crate::hooks::use_can_mutate();
    let can_write = crate::hooks::use_auth().read().can_write();

    let existing = props.existing.clone();
    let is_edit = existing.is_some();
    // SPEC-14.2.2: an expanded recurring instance cannot be edited or
    // deleted individually, since its id is the series master's.
    // Expanded recurring instances cannot be edited individually: their
    // id is the series master's, so a PUT/DELETE would hit the master.
    let is_recurring_instance = existing
        .as_ref()
        .map(|a| a.is_recurring_instance())
        .unwrap_or(false);
    let modal_title = if is_edit {
        "Edit Appointment"
    } else {
        "New Appointment"
    };

    // Seed defaults: editing pulls from the appointment; creating uses a
    // 9-10am block on the active day.
    let default_start = props
        .default_date
        .and_hms_opt(9, 0, 0)
        .map(|n| match user_timezone().from_local_datetime(&n) {
            chrono::LocalResult::Single(dt) => dt.with_timezone(&Utc),
            chrono::LocalResult::Ambiguous(dt, _) => dt.with_timezone(&Utc),
            chrono::LocalResult::None => Utc.from_utc_datetime(&n),
        })
        .unwrap_or_else(Utc::now);
    let default_end = default_start + Duration::hours(1);

    let init_title = existing
        .as_ref()
        .map(|a| a.title.clone())
        .unwrap_or_default();
    let init_desc = existing
        .as_ref()
        .and_then(|a| a.description.clone())
        .unwrap_or_default();
    let init_type = existing
        .as_ref()
        .map(|a| a.appointment_type.clone())
        .filter(|t| !t.is_empty())
        .unwrap_or_else(|| "meeting".to_string());
    let init_status = existing
        .as_ref()
        .map(|a| a.status.clone())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "scheduled".to_string());
    let init_location = existing
        .as_ref()
        .and_then(|a| a.location.clone())
        .unwrap_or_default();
    let init_start = existing
        .as_ref()
        .map(|a| a.start_time)
        .unwrap_or(default_start);
    let init_end = existing.as_ref().map(|a| a.end_time).unwrap_or(default_end);
    let init_assignee = existing
        .as_ref()
        .map(|a| a.assigned_to_id)
        .or(signed_in_user_id)
        .map(|id| id.to_string())
        .unwrap_or_default();
    // The RRULE lives only on the series master; expanded occurrences carry
    // `None`, so editing one shows an empty field.
    let init_recurrence = existing
        .as_ref()
        .and_then(|a| a.recurrence_rule.clone())
        .unwrap_or_default();

    let mut title = use_signal(|| init_title);
    let mut description = use_signal(|| init_desc);
    let mut appointment_type = use_signal(|| init_type);
    let mut status = use_signal(|| init_status);
    let mut location = use_signal(|| init_location);
    // Start + duration editing model. End is derived from
    // Start + `duration_minutes`, never stored independently, so editing
    // Start shifts End by the same delta with the duration intact. The
    // "Custom" path falls back to an explicit End signal and back-computes
    // the duration on save.
    let init_all_day = existing.as_ref().map(|a| a.all_day).unwrap_or(false);
    let init_duration_minutes = (init_end - init_start).num_minutes().max(0);
    // A new appointment defaults to the 9-10am block => 60 minutes; an
    // existing one seeds from its persisted span.
    let seed_duration = if is_edit { init_duration_minutes } else { 60 };
    // Pick the matching preset when the seed duration is one of the offered
    // increments, otherwise drop into the Custom path with an explicit End.
    const PRESETS: [i64; 6] = [15, 30, 45, 60, 90, 120];
    let seed_is_preset = PRESETS.contains(&seed_duration);
    // Compute the timezone-dependent seed strings BEFORE the
    // `use_signal` calls. The conversion routines reach into
    // `user_timezone()` which calls `try_use_context::<Signal<AuthContext>>()`
    // - itself a hook. Running them inside a `use_signal` initialiser
    // therefore violates the rules of hooks ("hook list already
    // borrowed; using a hook inside a hook") and panics on first
    // mount in the Calendar parent (Dispatch happens to dodge the
    // same crash because its mount path runs the modal's hook setup
    // when the auth context is in a different borrow state). Hoisting
    // the timezone reads above the `use_signal` calls keeps every
    // initialiser pure.
    let init_start_local = utc_to_datetime_local_value(init_start);
    let init_end_local = utc_to_datetime_local_value(init_end);
    let init_start_date = utc_to_date_value(init_start);
    let init_end_date = {
        let inclusive_end = (init_end - Duration::days(1)).max(init_start);
        utc_to_date_value(inclusive_end)
    };
    let mut start_value = use_signal(|| init_start_local.clone());
    let mut end_value = use_signal(|| init_end_local.clone());
    let mut duration_minutes = use_signal(|| seed_duration);
    // Which entry the duration `Select` shows: a preset string or the
    // `DURATION_CUSTOM` sentinel.
    let mut duration_choice = use_signal(|| {
        if seed_is_preset {
            seed_duration.to_string()
        } else {
            DURATION_CUSTOM.to_string()
        }
    });
    let mut all_day = use_signal(|| init_all_day);
    let start_date_value = use_signal(|| init_start_date.clone());
    // All-day End date is inclusive in the UI: the persisted End is local
    // 00:00 of the day AFTER this date, so a single-day span reads as one day.
    let end_date_value = use_signal(|| init_end_date.clone());
    let assignee = use_signal(|| init_assignee);
    let mut recurrence = use_signal(|| init_recurrence);
    let mut recurrence_error = use_signal(String::new);
    // Per-field inline errors (the standard pattern). `error` is now
    // reserved for non-field failures (e.g. the save request failing).
    let mut title_err = use_signal(String::new);
    let mut assignee_err = use_signal(String::new);
    let mut start_err = use_signal(String::new);
    let mut end_err = use_signal(String::new);
    let mut saving = use_signal(|| false);
    let mut deleting = use_signal(|| false);
    let mut error = use_signal(String::new);

    // Template picker (create mode only). Fetched unconditionally
    // to satisfy the rules of hooks, but only rendered when creating. The
    // selected template's id drives the picker `Select` value; applying it
    // pre-fills the existing field signals and stashes the template's linked
    // ticket so the create body can carry it. Buffers are surfaced as
    // advisory helper text only.
    let templates_resource = use_templates_resource(None);
    let templates = templates_resource
        .read_unchecked()
        .clone()
        .unwrap_or_default();
    let mut selected_template = use_signal(String::new);
    let mut template_ticket_id = use_signal(|| None::<uuid::Uuid>);
    // Travel-buffer advisory text for the currently selected dispatch
    // template, recomputed from the picker selection.
    let selected_buffer_help: Option<String> = {
        let sel = selected_template.read().clone();
        templates
            .iter()
            .find(|t| t.id.to_string() == sel)
            .and_then(travel_buffer_help)
    };

    let assignee_options: Vec<SelectOption> = {
        let mut opts = vec![SelectOption::new("", "Select technician…")];
        for u in props.users.iter() {
            // A roster user whose server-side name is blank
            // still gets a listable row, but log the substitution through
            // the shared helper so the "Unknown" option is findable. A
            // `<select>` option label cannot carry a `title`, so log only.
            let label = u.display_name().unwrap_or_else(|| {
                let shown = "Unknown".to_string();
                let _ = crate::utils::unresolved(
                    "calendar.assignee_option",
                    "user",
                    Some(u.id),
                    &shown,
                );
                shown
            });
            opts.push(SelectOption::new(u.id.to_string(), label));
        }
        opts
    };

    // Picker options: a blank-appointment default plus one entry per
    // template, labeled by kind and length.
    let template_options: Vec<SelectOption> = {
        let mut opts = vec![SelectOption::new("", "None (blank appointment)")];
        for t in templates.iter() {
            opts.push(SelectOption::new(
                t.id.to_string(),
                template_option_label(t),
            ));
        }
        opts
    };
    // Snapshot the templates the picker's onchange handler needs so the
    // closure owns its data (it cannot borrow `templates` across the move).
    let pickable_templates = templates.clone();

    let onsaved = props.onsaved;
    let onclose = props.onclose;
    let edit_id = existing.as_ref().map(|a| a.id);

    // ---- Save (create or update) ----
    let handle_save = move |_| {
        if saving() || deleting() {
            return;
        }
        // Clear prior field errors, then flag the required fields
        // inline (both at once) instead of a single top-of-form banner.
        title_err.set(String::new());
        assignee_err.set(String::new());
        start_err.set(String::new());
        end_err.set(String::new());

        let title_val = title.read().trim().to_string();
        let assigned_to_id = uuid::Uuid::parse_str(assignee.read().trim()).ok();
        let mut blocked = false;
        // SPEC-14.2.18: Title is required; blocked with "Title is required."
        if title_val.is_empty() {
            title_err.set("Title is required.".to_string());
            blocked = true;
        }
        // SPEC-14.2.19: a technician must be assigned (a valid UUID); blocked
        // with "Pick a technician to assign."
        if assigned_to_id.is_none() {
            assignee_err.set("Pick a technician to assign.".to_string());
            blocked = true;
        }
        if blocked {
            return;
        }
        let assigned_to_id = assigned_to_id.expect("assignee validated above");
        let is_all_day = all_day();
        // Resolve the start/end instants from whichever editor is active:
        // an all-day date span, or the timed start + duration model.
        // SPEC-14.2.20: an all-day appointment requires both dates, and the
        // end date must be on/after the start date, else the field-specific
        // error below blocks submit.
        let (start_time, end_time) = if is_all_day {
            let Some(start_date) = parse_date_value(&start_date_value.read()) else {
                start_err.set("Enter a valid start date.".to_string());
                return;
            };
            let Some(end_date) = parse_date_value(&end_date_value.read()) else {
                end_err.set("Enter a valid end date.".to_string());
                return;
            };
            if end_date < start_date {
                end_err.set("End date must be on or after the start date.".to_string());
                return;
            }
            // SPEC-14.2.10: the persisted span runs from local 00:00 of the
            // start date to local 00:00 of the day after the (inclusive) end
            // date, so a single-day all-day event is a 24h span the grids
            // render.
            let start = local_date_start_utc(start_date);
            let end = local_date_start_utc(end_date + Duration::days(1));
            (start, end)
        } else {
            // SPEC-14.2.21: a timed appointment requires a valid start time.
            let Some(start) = parse_local_datetime_to_utc(&start_value.read()) else {
                start_err.set("Enter a valid start time.".to_string());
                return;
            };
            // SPEC-14.2.11: End follows Start + the chosen preset duration,
            // never stored independently; the Custom path stores an explicit
            // End in `end_value` instead.
            let end = if duration_choice.read().as_str() == DURATION_CUSTOM {
                let Some(custom_end) = parse_local_datetime_to_utc(&end_value.read()) else {
                    end_err.set("Enter a valid end time.".to_string());
                    return;
                };
                custom_end
            } else {
                start + Duration::minutes(duration_minutes())
            };
            (start, end)
        };
        // SPEC-14.2.21: End must be on or after Start.
        // Defensive guard: a non-positive custom duration would invert the
        // span. Presets and the all-day path can never trip this.
        if end_time < start_time {
            end_err.set("End time must be on or after the start time.".to_string());
            return;
        }

        let desc = optional(&description.read());
        let loc = optional(&location.read());
        let type_val = appointment_type.read().clone();
        let status_val = status.read().clone();
        let rrule = optional(&recurrence.read());
        // Linked ticket from a selected template (create mode only;
        // `None` for a blank appointment or in edit mode.
        let ticket_id = *template_ticket_id.read();

        // Reject a malformed RRULE at the field before submit so an invalid
        // rule is never persisted. Empty -> one-off, no rule.
        // SPEC-14.2.22: a malformed RRULE blocks submit with the field's
        // own validation message.
        if let Some(rule) = rrule.as_deref() {
            if let Err(msg) = validate_rrule(rule) {
                recurrence_error.set(msg);
                return;
            }
        }
        recurrence_error.set(String::new());

        // SPEC-14.2.26: `saving` blocks a re-entrant submit until the
        // request resolves.
        saving.set(true);
        error.set(String::new());

        spawn(async move {
            #[cfg(feature = "app")]
            {
                // SPEC-14.2.2: create POSTs to /appointments; update PUTs to
                // /appointments/{id}.
                let result: Result<(), crate::hooks::fetch::api::ApiError> = match edit_id {
                    None => {
                        let body = CreateAppointmentRequest {
                            title: title_val,
                            description: desc,
                            appointment_type: type_val,
                            ticket_id,
                            task_id: None,
                            site_id: None,
                            project_id: None,
                            company_id: None,
                            contact_id: None,
                            assigned_to_id,
                            start_time,
                            end_time,
                            all_day: is_all_day,
                            timezone: "UTC".to_string(),
                            location: loc,
                            recurrence_rule: rrule,
                        };
                        crate::hooks::fetch::api::post_authed_typed::<AppointmentResponse, _>(
                            "/appointments",
                            &body,
                        )
                        .await
                        .map(|_| ())
                    }
                    Some(id) => {
                        let body = UpdateAppointmentRequest {
                            title: Some(title_val),
                            description: desc,
                            appointment_type: Some(type_val),
                            assigned_to_id: Some(assigned_to_id),
                            start_time: Some(start_time),
                            end_time: Some(end_time),
                            all_day: Some(is_all_day),
                            timezone: None,
                            status: Some(status_val),
                            location: loc,
                            recurrence_rule: rrule,
                        };
                        let path = format!("/appointments/{id}");
                        crate::hooks::fetch::api::put_authed_typed::<AppointmentResponse, _>(
                            &path, &body,
                        )
                        .await
                        .map(|_| ())
                    }
                };
                // SPEC-14.2.26: a save failure shows "Could not save
                // appointment: <server message>".
                match result {
                    Ok(()) => onsaved.call(()),
                    Err(e) => {
                        error.set(format!("Could not save appointment: {}", e.user_message()))
                    }
                }
            }
            #[cfg(not(feature = "app"))]
            {
                let _ = (
                    edit_id,
                    title_val,
                    desc,
                    type_val,
                    status_val,
                    loc,
                    rrule,
                    assigned_to_id,
                    start_time,
                    end_time,
                );
            }
            saving.set(false);
        });
    };

    // ---- Delete (edit mode only, non-recurring) ----
    // The Delete button opens the styled ConfirmDialog instead
    // of the native window.confirm(); the DELETE fires from
    // `on_confirm_delete` once the user confirms.
    // SPEC-14.2.24: Delete opens a confirmation dialog; the DELETE request
    // fires only once the user confirms.
    let mut confirming_delete = use_signal(|| false);
    let handle_delete = move |_| {
        if edit_id.is_none() || saving() || deleting() {
            return;
        }
        confirming_delete.set(true);
    };
    let on_confirm_delete = move |_: ()| {
        let Some(id) = edit_id else { return };
        if deleting() {
            return;
        }
        deleting.set(true);
        error.set(String::new());
        spawn(async move {
            #[cfg(feature = "app")]
            {
                // SPEC-14.2.2: delete sends DELETE /appointments/{id}.
                // SPEC-14.2.26: a delete failure shows "Could not delete
                // appointment: <server message>".
                let path = format!("/appointments/{id}");
                match crate::hooks::fetch::api::delete_authed_typed(&path).await {
                    Ok(()) => onsaved.call(()),
                    Err(e) => error.set(format!(
                        "Could not delete appointment: {}",
                        e.user_message()
                    )),
                }
            }
            #[cfg(not(feature = "app"))]
            {
                let _ = id;
            }
            deleting.set(false);
            confirming_delete.set(false);
        });
    };

    let footer = rsx! {
        if is_edit && !is_recurring_instance {
            Button {
                variant: ButtonVariant::Danger,
                loading: *deleting.read(),
                // Block delete while the server is unreachable.
                disabled: !can_mutate || !can_write,
                title: (!can_mutate).then(|| "Can't delete while the server is unreachable".to_string()),
                onclick: handle_delete,
                "Delete"
            }
        }
        div { class: "flex-1" }
        Button {
            variant: ButtonVariant::Secondary,
            onclick: move |_| onclose.call(()),
            "Cancel"
        }
        if !is_recurring_instance {
            Button {
                variant: ButtonVariant::Primary,
                loading: *saving.read(),
                // Block save (create/update) while the server is unreachable.
                disabled: !can_mutate || !can_write,
                title: (!can_mutate).then(|| "Can't save while the server is unreachable".to_string()),
                onclick: handle_save,
                if is_edit { "Save Changes" } else { "Create Appointment" }
            }
        }
    };

    rsx! {
        Modal {
            open: true,
            title: modal_title,
            size: ModalSize::Large,
            onclose: move |_| onclose.call(()),
            footer,
            div { class: "space-y-4",
                if is_recurring_instance {
                    StatusBanner {
                        tone: BannerTone::Warning,
                        "This is an occurrence of a recurring series. Editing individual occurrences isn't supported yet; edit the series from its first appointment."
                    }
                }
                if !error.read().is_empty() {
                    ErrorBanner { "{error.read()}" }
                }
                // Template picker + scheduling-vs-template explainer
                // (create mode only). Hidden when editing an
                // existing appointment, where a template does not apply.
                if !is_edit {
                    StatusBanner {
                        tone: BannerTone::Info,
                        "You are scheduling an appointment now. To save a reusable shape (type, duration, title) for next time, create a template on the Scheduling Templates page instead."
                    }
                    // SPEC-14.2.6: selecting a template pre-fills type,
                    // title, location and duration from the template's
                    // defaults (blanks never clobber an existing field), and
                    // stashes its linked ticket id for the create request.
                    Select {
                        name: "appt_template",
                        label: "Start from a template",
                        options: template_options.clone(),
                        help: "Templates pre-fill an appointment; pick one, then choose a start time. Dispatch templates are for on-site work, calendar templates for client calls and status updates."
                            .to_string(),
                        value: selected_template.read().clone(),
                        onchange: move |e: FormEvent| {
                            let id = e.value();
                            selected_template.set(id.clone());
                            let Some(t) = pickable_templates
                                .iter()
                                .find(|t| t.id.to_string() == id)
                            else {
                                // "None (blank appointment)": clear the linked
                                // ticket but leave the user's other edits.
                                template_ticket_id.set(None);
                                return;
                            };
                            // Pre-fill type / title / location from the
                            // template defaults; blanks fall back to the
                            // existing field value rather than clobbering it.
                            if !t.appointment_type.trim().is_empty() {
                                appointment_type.set(t.appointment_type.clone());
                            }
                            if let Some(dt) = t.default_title.as_ref().filter(|s| !s.trim().is_empty())
                            {
                                title.set(dt.clone());
                            }
                            if let Some(dl) = t.default_location.as_ref() {
                                location.set(dl.clone());
                            }
                            template_ticket_id.set(t.default_ticket_id);
                            // Duration model: land on the matching
                            // preset, or fall into the Custom path with an
                            // explicit End computed from the current Start.
                            let mins = i64::from(t.duration_minutes.max(0));
                            duration_minutes.set(mins);
                            if PRESETS.contains(&mins) {
                                duration_choice.set(mins.to_string());
                            } else {
                                if let Some(end) =
                                    add_minutes_to_local(&start_value.read(), mins)
                                {
                                    end_value.set(end);
                                }
                                duration_choice.set(DURATION_CUSTOM.to_string());
                            }
                        },
                    }
                    div { class: "text-sm",
                        Link {
                            to: Route::SchedulingTemplates {},
                            class: "text-accent hover:opacity-90",
                            "Manage templates…"
                        }
                    }
                }
                Input {
                    name: "appt_title",
                    label: "Title",
                    placeholder: "e.g. Onsite: Acme Corp",
                    required: true,
                    maxlength: APPT_TITLE_MAX,
                    error: title_err(),
                    value: title.read().clone(),
                    oninput: clear_on_edit(title, title_err),
                }
                crate::components::Checkbox {
                    name: "appt_all_day",
                    label: "All day",
                    checked: all_day(),
                    help: "Switch to a multi-day date span. Off keeps a single date with start and end times.",
                    onchange: move |e: FormEvent| all_day.set(e.checked()),
                }
                if all_day() {
                    // Multi-day all-day span: Start date + (inclusive) End date.
                    div { class: "grid grid-cols-1 gap-4 sm:grid-cols-2",
                        Input {
                            name: "appt_start_date",
                            label: "Start date",
                            r#type: "date".to_string(),
                            required: true,
                            error: start_err(),
                            value: start_date_value.read().clone(),
                            oninput: clear_on_edit(start_date_value, start_err),
                        }
                        Input {
                            name: "appt_end_date",
                            label: "End date",
                            r#type: "date".to_string(),
                            required: true,
                            help: "Inclusive. The event spans whole days through this date.".to_string(),
                            error: end_err(),
                            value: end_date_value.read().clone(),
                            oninput: clear_on_edit(end_date_value, end_err),
                        }
                    }
                } else {
                    // Timed single-date: Start + duration; End is derived
                    // (preset) or explicit (Custom).
                    div { class: "grid grid-cols-1 gap-4 sm:grid-cols-2",
                        Input {
                            name: "appt_start",
                            label: "Start",
                            r#type: "datetime-local".to_string(),
                            required: true,
                            error: start_err(),
                            value: start_value.read().clone(),
                            oninput: move |e: FormEvent| {
                                start_err.set(String::new());
                                let next = e.value();
                                // Keep the Custom End anchored to the new Start
                                // by shifting it by the same delta, preserving
                                // the custom duration.
                                if duration_choice.read().as_str() == DURATION_CUSTOM {
                                    if let Some(shifted) =
                                        add_minutes_to_local(&next, duration_minutes())
                                    {
                                        end_value.set(shifted);
                                    }
                                }
                                start_value.set(next);
                            },
                        }
                        Select {
                            name: "appt_duration",
                            label: "Duration",
                            options: duration_options(),
                            help: "End time follows the start time; change the duration to resize."
                                .to_string(),
                            value: duration_choice.read().clone(),
                            onchange: move |e: FormEvent| {
                                let choice = e.value();
                                if choice.as_str() == DURATION_CUSTOM {
                                    // Seed the explicit End from the current
                                    // Start + last known duration.
                                    if let Some(end) =
                                        add_minutes_to_local(&start_value.read(), duration_minutes())
                                    {
                                        end_value.set(end);
                                    }
                                } else if let Ok(mins) = choice.parse::<i64>() {
                                    duration_minutes.set(mins);
                                }
                                duration_choice.set(choice);
                            },
                        }
                        if duration_choice.read().as_str() == DURATION_CUSTOM {
                            Input {
                                name: "appt_end",
                                label: "End",
                                r#type: "datetime-local".to_string(),
                                required: true,
                                error: end_err(),
                                value: end_value.read().clone(),
                                oninput: move |e: FormEvent| {
                                    end_err.set(String::new());
                                    let next = e.value();
                                    // Back-compute the duration so a later Start
                                    // edit preserves this custom span.
                                    if let (Some(start), Some(end)) = (
                                        parse_local_datetime_to_utc(&start_value.read()),
                                        parse_local_datetime_to_utc(&next),
                                    ) {
                                        duration_minutes.set((end - start).num_minutes());
                                    }
                                    end_value.set(next);
                                },
                            }
                        } else {
                            // Read-only derived End display in the local zone.
                            div { class: "space-y-1",
                                label { class: "block text-sm font-medium text-content", "End" }
                                div {
                                    class: "block w-full rounded-md border-line bg-surface text-muted sm:text-sm px-3 py-2",
                                    {
                                        add_minutes_to_local(&start_value.read(), duration_minutes())
                                            .unwrap_or_else(|| "-".to_string())
                                    }
                                }
                            }
                        }
                    }
                    // Advisory travel-buffer note for a selected dispatch
                    // template. Display-only: the saved
                    // appointment still spans just the on-site duration.
                    if let Some(buffer_help) = selected_buffer_help.clone() {
                        p { class: "text-sm leading-5 text-muted", "{buffer_help}" }
                    }
                }
                div { class: "grid grid-cols-1 gap-4 sm:grid-cols-2",
                    Select {
                        name: "appt_type",
                        label: "Type",
                        options: appointment_type_options(),
                        value: appointment_type.read().clone(),
                        onchange: move |e: FormEvent| appointment_type.set(e.value()),
                    }
                    Select {
                        name: "appt_assignee",
                        label: "Assigned to",
                        options: assignee_options.clone(),
                        error: assignee_err(),
                        value: assignee.read().clone(),
                        onchange: clear_on_edit(assignee, assignee_err),
                    }
                    if is_edit {
                        Select {
                            name: "appt_status",
                            label: "Status",
                            options: appointment_status_options(),
                            value: status.read().clone(),
                            onchange: move |e: FormEvent| status.set(e.value()),
                        }
                    }
                    Input {
                        name: "appt_location",
                        label: "Location",
                        placeholder: "e.g. Client site / Remote",
                        maxlength: APPT_LOCATION_MAX,
                        value: location.read().clone(),
                        oninput: move |e: FormEvent| location.set(e.value()),
                    }
                }
                Input {
                    name: "appt_recurrence",
                    label: "Recurrence (RRULE, optional)",
                    placeholder: "e.g. FREQ=WEEKLY;BYDAY=MO",
                    help: "RFC 5545 rule. Leave blank for a one-off. The series is anchored on the start time."
                        .to_string(),
                    error: recurrence_error.read().clone(),
                    value: recurrence.read().clone(),
                    oninput: move |e: FormEvent| {
                        recurrence_error.set(String::new());
                        recurrence.set(e.value());
                    },
                }
                Textarea {
                    name: "appt_description",
                    label: "Description",
                    rows: 3,
                    maxlength: APPT_DESCRIPTION_MAX,
                    value: description.read().clone(),
                    oninput: move |e: FormEvent| description.set(e.value()),
                }
            }
        }
        crate::components::ConfirmDialog {
            open: confirming_delete(),
            title: "Delete appointment".to_string(),
            message: "Delete this appointment? This cannot be undone.".to_string(),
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

/// Trim a field and return `None` when empty so optional request fields
/// are omitted (and the server keeps its existing value on update).
fn optional(value: &str) -> Option<String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

// ============================================================================
// Dispatch board page
// ============================================================================

/// Dispatch board: aggregated technician view over `GET /api/v1/dispatch`.
/// Day-by-day navigation; the Day view gives each assignee a column on a
/// shared vertical 24-hour axis, with availability, time-off,
/// and on-call context surfaced alongside.
#[component]
pub fn DispatchBoardPage() -> Element {
    use_page_title("Dispatch Board");
    let today_real = user_today();
    let mut active_day = use_signal(|| today_real);
    let mut form_state = use_signal(|| None::<Option<AppointmentResponse>>);
    // Day / Week / Month view-mode toggle. Day is the
    // per-technician column view (the rich existing render); Week and
    // Month re-use the calendar's WeekGrid / MonthGrid against the
    // dispatch appointments so a dispatcher can plan a week without
    // navigating away. The data range expands with the view so the
    // grid has every appointment in scope.
    let mut view = use_signal(|| CalendarView::Day);

    let users_resource = use_users_resource();
    let users = users_resource.read_unchecked().clone().unwrap_or_default();

    let day = active_day();

    let mut dispatch_resource = use_resource(move || async move {
        let _gen = crate::hooks::fetch::active_tenant_generation();
        // Subscribe to reachability so the board auto-refetches the
        // instant the server comes back (paired with the recovery poll).
        let _reachable = crate::hooks::use_server_reachable();
        // Read the `active_day` + `view` signals INSIDE the resource closure
        // so the resource subscribes to them and refetches when the
        // next/previous/Today/view controls change the range. Computing
        // outside the closure (from a value-captured `DateTime`) advanced
        // the header but never re-ran the fetch.
        let day = active_day();
        let view = *view.read();
        let (from_date, to_date) = match view {
            CalendarView::Day => (day, day + Duration::days(1)),
            CalendarView::Week => {
                let monday = day - Duration::days(day.weekday().num_days_from_monday() as i64);
                (monday, monday + Duration::days(7))
            }
            CalendarView::Month => {
                let first = day.with_day(1).unwrap_or(day);
                let next_month = if first.month() == 12 {
                    chrono::NaiveDate::from_ymd_opt(first.year() + 1, 1, 1)
                        .unwrap_or(first + Duration::days(31))
                } else {
                    chrono::NaiveDate::from_ymd_opt(first.year(), first.month() + 1, 1)
                        .unwrap_or(first + Duration::days(31))
                };
                (first, next_month)
            }
        };
        let from_utc = local_date_start_utc(from_date);
        let to_utc = local_date_start_utc(to_date);
        #[cfg(feature = "app")]
        {
            // Emit the UTC offset as `Z`, not `+00:00`. A literal `+` in
            // a query string URL-decodes to a space server-side, so
            // `to_rfc3339()` produces a value that fails chrono's
            // `DateTime<Utc>` parser after decoding and the request 400s
            // (same fix as the calendar list call above).
            // SPEC-14.2.4: the dispatch board fetches the aggregated
            // GET /dispatch?from&to payload (appointments, availability,
            // time off, on-call) for the active Day/Week/Month range.
            let path = format!(
                "/dispatch?from={}&to={}",
                from_utc.to_rfc3339_opts(SecondsFormat::Secs, true),
                to_utc.to_rfc3339_opts(SecondsFormat::Secs, true)
            );
            crate::hooks::fetch::api::get_authed::<DispatchResponse>(&path).await
        }
        #[cfg(not(feature = "app"))]
        {
            let _ = (from_utc, to_utc);
            Ok::<DispatchResponse, String>(DispatchResponse {
                appointments: Vec::new(),
                availability: Vec::new(),
                time_off: Vec::new(),
                on_call: Vec::new(),
            })
        }
    });

    let snapshot = dispatch_resource.read_unchecked();
    let is_loading = snapshot.is_none();
    let fetch_failed = matches!(*snapshot, Some(Err(_)));
    let dispatch: Option<DispatchResponse> = match &*snapshot {
        Some(Ok(d)) => Some(d.clone()),
        _ => None,
    };

    // A failed load while the server is flagged down is an outage,
    // not an empty board - render the honest unavailable state instead of an
    // empty timeline. A fetch that fails while still reachable (a 4xx) keeps
    // the inline banner below. Writes are blocked while down; `can_mutate`
    // disables the Schedule Appointment button and the modal's Save + Delete.
    // SPEC-14.2.25: a failed load while the server is flagged unreachable
    // renders ContentUnavailable instead of an empty timeline. SPEC-14.2.16:
    // write actions are disabled while the server is unreachable.
    let reachable = crate::hooks::use_server_reachable();
    let can_mutate = crate::hooks::use_can_mutate();
    let can_write = crate::hooks::use_auth().read().can_write();
    if fetch_failed && !reachable {
        return rsx! {
            crate::components::ContentUnavailable { title: "Dispatch Board".to_string() }
        };
    }

    // Title reflects the active view's range.
    let title = match *view.read() {
        CalendarView::Day => day.format("%A, %B %-d, %Y").to_string(),
        CalendarView::Week => {
            let monday = day - Duration::days(day.weekday().num_days_from_monday() as i64);
            let sunday = monday + Duration::days(6);
            format!(
                "{} - {}",
                monday.format("%b %-d"),
                sunday.format("%b %-d, %Y")
            )
        }
        CalendarView::Month => day.format("%B %Y").to_string(),
    };

    rsx! {
        PageHeader {
            title: "Dispatch Board",
            subtitle: "A per-technician day view: each technician's appointments, availability, time off, and on-call status laid out on one timeline. Schedule on-site work here, or start from a dispatch template.",
            actions: rsx! {
                Button {
                    variant: ButtonVariant::Primary,
                    // Block scheduling while the server is down.
                    disabled: !can_mutate || !can_write,
                    title: (!can_mutate).then(|| "Can't schedule an appointment while the server is unreachable".to_string()),
                    onclick: move |_| form_state.set(Some(None)),
                    PlusIcon { size: IconSize::Small, class: "mr-2".to_string() }
                    "Schedule Appointment"
                }
            },
        }

        // On-call banner (who is covering right now).
        if let Some(d) = dispatch.as_ref() {
            if !d.on_call.is_empty() {
                OnCallBanner { on_call: d.on_call.clone(), users: users.clone() }
            }
        }

        Card { padding: false,
            div { class: "flex items-center justify-between p-4 border-b border-line",
                div { class: "flex items-center space-x-4",
                    IconButton {
                        label: "Previous",
                        class: "p-2 hover:bg-surface-2 rounded",
                        onclick: move |_| {
                            let v = *view.read();
                            let step = match v {
                                CalendarView::Day => Duration::days(1),
                                CalendarView::Week => Duration::days(7),
                                CalendarView::Month => Duration::days(28),
                            };
                            active_day.set(active_day() - step);
                        },
                        ChevronLeftIcon { class: "h-5 w-5".to_string() }
                    }
                    h2 { class: "text-lg font-semibold text-content", "{title}" }
                    IconButton {
                        label: "Next",
                        class: "p-2 hover:bg-surface-2 rounded",
                        onclick: move |_| {
                            let v = *view.read();
                            let step = match v {
                                CalendarView::Day => Duration::days(1),
                                CalendarView::Week => Duration::days(7),
                                CalendarView::Month => Duration::days(28),
                            };
                            active_day.set(active_day() + step);
                        },
                        ChevronRightIcon { class: "h-5 w-5".to_string() }
                    }
                }
                div { class: "flex space-x-2",
                    Button {
                        variant: ButtonVariant::Secondary,
                        onclick: move |_| active_day.set(today_real),
                        "Today"
                    }
                    // Day / Week / Month view toggle.
                    // Day = per-technician columns (existing rich
                    // render). Week / Month re-use the calendar
                    // grids over the dispatch appointments so a
                    // dispatcher can plan a week without leaving
                    // the surface; per-technician week swimlanes
                    // are tracked as a follow-up under this ticket.
                    div { class: "flex border border-line rounded-md overflow-hidden",
                        ViewToggleButton {
                            label: "Day",
                            active: view() == CalendarView::Day,
                            onclick: move |_| view.set(CalendarView::Day),
                        }
                        ViewToggleButton {
                            label: "Week",
                            active: view() == CalendarView::Week,
                            onclick: move |_| view.set(CalendarView::Week),
                        }
                        ViewToggleButton {
                            label: "Month",
                            active: view() == CalendarView::Month,
                            onclick: move |_| view.set(CalendarView::Month),
                        }
                    }
                }
            }

            div { class: "p-4",
                if fetch_failed {
                    ErrorBanner { class: "mb-3",
                        "Could not load the dispatch board. Refresh the page to retry."
                    }
                }
                if is_loading {
                    div { class: "py-12 text-center text-sm text-muted", "Loading dispatch board…" }
                } else if let Some(d) = dispatch.as_ref() {
                    match view() {
                        CalendarView::Day => rsx! {
                            DispatchTimeline {
                                day,
                                dispatch: d.clone(),
                                users: users.clone(),
                                onpick: move |a| form_state.set(Some(Some(a))),
                            }
                        },
                        CalendarView::Week => rsx! {
                            WeekGrid {
                                active_date: day,
                                today: today_real,
                                appointments: d.appointments.clone(),
                                onpick: move |a| form_state.set(Some(Some(a))),
                                oncreate: move |d: NaiveDate| {
                                    active_day.set(d);
                                    form_state.set(Some(None));
                                },
                            }
                        },
                        CalendarView::Month => rsx! {
                            MonthGrid {
                                active_date: day,
                                today: today_real,
                                appointments: d.appointments.clone(),
                                onpick: move |a| form_state.set(Some(Some(a))),
                                oncreate: move |d: NaiveDate| {
                                    active_day.set(d);
                                    form_state.set(Some(None));
                                },
                            }
                        },
                    }
                }
            }
        }

        if let Some(editing) = form_state.read().clone() {
            AppointmentFormModal {
                existing: editing,
                users: users.clone(),
                default_date: active_day(),
                onclose: move |_| form_state.set(None),
                onsaved: move |_| {
                    form_state.set(None);
                    dispatch_resource.restart();
                },
            }
        }
    }
}

#[derive(Props, Clone, PartialEq)]
struct OnCallBannerProps {
    on_call: Vec<OnCallNowResponse>,
    users: Vec<RemoteUser>,
}

#[component]
fn OnCallBanner(props: OnCallBannerProps) -> Element {
    rsx! {
        StatusBanner { tone: BannerTone::Warning, class: "mb-4",
            p { class: "font-medium mb-1", "On call now" }
            div { class: "flex flex-wrap gap-x-6 gap-y-1",
                for entry in props.on_call.iter() {
                    {
                        let resolved = entry
                            .on_call_user_id
                            .and_then(|id| {
                                props
                                    .users
                                    .iter()
                                    .find(|u| u.id == id)
                                    .and_then(|u| u.display_name())
                            });
                        let (who, who_title) = match (entry.on_call_user_id, resolved) {
                            (Some(uid), None) => {
                                let shown = "Unassigned".to_string();
                                let title = crate::utils::unresolved(
                                    "calendar.on_call_user",
                                    "user",
                                    Some(uid),
                                    &shown,
                                );
                                (shown, Some(title))
                            }
                            (_, Some(name)) => (name, None),
                            (None, None) => ("Unassigned".to_string(), None),
                        };
                        let name = entry.schedule_name.clone();
                        rsx! {
                            span { key: "{entry.schedule_id}",
                                span { class: "font-medium", "{name}: " }
                                if let Some(ref t) = who_title {
                                    span { title: "{t}", "{who}" }
                                } else {
                                    "{who}"
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

#[derive(Props, Clone, PartialEq)]
struct DispatchTimelineProps {
    day: NaiveDate,
    dispatch: DispatchResponse,
    users: Vec<RemoteUser>,
    onpick: EventHandler<AppointmentResponse>,
}

/// Width of the hour gutter and the minimum width of one technician column
/// on the vertical dispatch day view.
const DISPATCH_GUTTER_PX: usize = 52;
const DISPATCH_COLUMN_MIN_PX: usize = 112;

#[component]
fn DispatchTimeline(props: DispatchTimelineProps) -> Element {
    // 0=Sunday .. 6=Saturday for matching availability windows.
    let dow = props.day.weekday().num_days_from_sunday() as i32;

    // Group appointments and availability by technician in one
    // pass each, instead of re-scanning the whole day's collections once per
    // column. `user_ids` is deduped via the HashMap/HashSet keys rather than
    // three O(n) `Vec::contains` checks per id.
    let mut appts_by_user: std::collections::HashMap<uuid::Uuid, Vec<AppointmentResponse>> =
        std::collections::HashMap::new();
    for a in props.dispatch.appointments.iter() {
        appts_by_user
            .entry(a.assigned_to_id)
            .or_default()
            .push(a.clone());
    }
    let mut windows_by_user: std::collections::HashMap<uuid::Uuid, Vec<UserAvailabilityResponse>> =
        std::collections::HashMap::new();
    for av in props.dispatch.availability.iter() {
        if av.day_of_week == dow && av.is_available {
            windows_by_user
                .entry(av.user_id)
                .or_default()
                .push(av.clone());
        }
    }

    // Which user ids to show as columns: everyone who has an appointment,
    // an availability window, or time off today. Sorted by display name
    // for a stable layout.
    let mut seen_ids: std::collections::HashSet<uuid::Uuid> = std::collections::HashSet::new();
    seen_ids.extend(props.dispatch.appointments.iter().map(|a| a.assigned_to_id));
    seen_ids.extend(props.dispatch.availability.iter().map(|av| av.user_id));
    seen_ids.extend(props.dispatch.time_off.iter().map(|t| t.user_id));
    let mut user_ids: Vec<uuid::Uuid> = seen_ids.into_iter().collect();
    // Tuple carries the display label plus the unresolved-ref
    // tooltip when the id did not match a roster row. `None` means the id
    // resolved cleanly and no tooltip is needed.
    let name_for = |id: uuid::Uuid| -> (String, Option<String>) {
        match props
            .users
            .iter()
            .find(|u| u.id == id)
            .and_then(|u| u.display_name())
        {
            Some(name) => (name, None),
            None => {
                let shown = "Unknown".to_string();
                let title =
                    crate::utils::unresolved("calendar.technician", "user", Some(id), &shown);
                (shown, Some(title))
            }
        }
    };
    user_ids.sort_by_key(|id| name_for(*id).0);

    // Time runs down the page like Google Calendar's day view, so
    // the 24-hour day scrolls vertically and opens on working hours.
    #[cfg(feature = "app")]
    use_effect(|| scroll_grid_to_work_hours("calendar-dispatch-scroll"));

    if user_ids.is_empty() {
        return rsx! {
            div { class: "py-12 text-center text-sm text-muted",
                "No technicians scheduled for this day."
            }
        };
    }

    let n = user_ids.len();
    let rows = (GRID_END_HOUR - GRID_START_HOUR) as usize;
    let cols_style =
        format!("grid-template-columns: {DISPATCH_GUTTER_PX}px repeat({n}, minmax(0, 1fr));");
    // Columns only overflow sideways when there are more technicians than fit.
    let min_width = DISPATCH_GUTTER_PX + n * DISPATCH_COLUMN_MIN_PX;

    rsx! {
        div {
            id: "calendar-dispatch-scroll",
            class: "overflow-auto max-h-[70vh]",
            div { style: "min-width: {min_width}px;",
                // Technician header row; sticks to the top while the day scrolls.
                div { class: "grid border-b border-line sticky top-0 z-20 bg-surface",
                    style: "{cols_style}",
                    div { class: "sticky left-0 z-10 bg-surface" }
                    for id in user_ids.iter() {
                        {
                            let uid = *id;
                            let (name, name_title) = name_for(uid);
                            let initial = name.chars().next().unwrap_or('?').to_string();
                            // When the id did not resolve, surface the unresolved
                            // hint; otherwise keep the plain-name tooltip the
                            // truncate-ellipsis column needs.
                            let header_title = name_title.clone().unwrap_or_else(|| name.clone());
                            let off_kind = props
                                .dispatch
                                .time_off
                                .iter()
                                .find(|t| t.user_id == uid)
                                .map(|t| t.kind.clone());
                            rsx! {
                                div { key: "{uid}",
                                    class: "p-2 flex items-center gap-2 min-w-0 border-l border-line",
                                    div { class: "w-8 h-8 shrink-0 rounded-full bg-accent-100 flex items-center justify-center",
                                        span { class: "text-sm font-medium text-accent", "{initial}" }
                                    }
                                    div { class: "min-w-0",
                                        div { class: "font-medium text-sm text-content truncate", title: "{header_title}", "{name}" }
                                        if let Some(kind) = off_kind {
                                            div { class: "text-xs text-amber-600 dark:text-amber-400 truncate", "Off: {kind}" }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                // Body: hour gutter + one positioned column per technician. `pt-2`
                // leaves room for the 12 AM label, which sits half above its line.
                div { class: "grid pt-2", style: "{cols_style}",
                    div { class: "sticky left-0 z-10 bg-surface",
                        for hour in GRID_START_HOUR..GRID_END_HOUR {
                            {
                                let label = hour_label(hour);
                                rsx! {
                                    div { class: "relative h-12",
                                        span { class: "absolute -top-2 right-2 text-xs leading-4 text-subtle whitespace-nowrap",
                                            "{label}"
                                        }
                                    }
                                }
                            }
                        }
                    }
                    for id in user_ids.iter() {
                        {
                            let uid = *id;
                            let col_appts = appts_by_user.remove(&uid).unwrap_or_default();
                            let windows = windows_by_user.remove(&uid).unwrap_or_default();
                            rsx! {
                                DispatchColumn {
                                    key: "{uid}",
                                    rows,
                                    appointments: col_appts,
                                    availability: windows,
                                    onpick: move |a| props.onpick.call(a),
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

#[derive(Props, Clone, PartialEq)]
struct DispatchColumnProps {
    rows: usize,
    appointments: Vec<AppointmentResponse>,
    availability: Vec<UserAvailabilityResponse>,
    onpick: EventHandler<AppointmentResponse>,
}

/// One technician's column on the dispatch day view: hour rows,
/// availability bands, and appointment blocks laid out in overlap lanes.
#[component]
fn DispatchColumn(props: DispatchColumnProps) -> Element {
    let lanes = overlap_lanes(&props.appointments);
    rsx! {
        div { class: "relative border-l border-line",
            style: "height: {props.rows as f64 * 3.0}rem;",
            // Hour rows; out-of-hours rows are muted, not struck through.
            for hour in GRID_START_HOUR..GRID_END_HOUR {
                div { class: "h-12 border-b border-line {hour_shade_class(hour)}" }
            }
            // Availability shading (one band per available window today).
            for w in props.availability.iter() {
                {
                    let (top, height) = availability_geometry(w);
                    rsx! {
                        div {
                            class: "absolute inset-x-0 bg-green-100/50 dark:bg-green-900/20 pointer-events-none",
                            style: "top: {top:.4}%; height: {height:.4}%;",
                        }
                    }
                }
            }
            // Concurrent appointments sit side by side in lanes.
            for (i, appt) in props.appointments.iter().enumerate() {
                {
                    let (top, height) = block_geometry(appt);
                    let (left, width) = lane_h_geometry(lanes[i]);
                    let color = type_color(&appt.appointment_type);
                    let past = past_class(appt);
                    let appt_clone = appt.clone();
                    let type_label = appointment_type_label(&appt.appointment_type);
                    let label = appt.title.clone();
                    let start_time = time_label(appt.start_time);
                    let start_time_iso = appt.start_time.to_rfc3339();
                    let end_time = time_label(appt.end_time);
                    let end_time_iso = appt.end_time.to_rfc3339();
                    rsx! {
                        button {
                            key: "{appt.id}",
                            r#type: "button",
                            class: "absolute rounded-md px-1.5 py-0.5 text-xs leading-tight text-white text-left overflow-hidden shadow-sm hover:opacity-90 {color} {past}",
                            style: "top: {top:.4}%; height: {height:.4}%; left: {left:.4}%; width: {width:.4}%;",
                            title: "{type_label} - {start_time} - {end_time}: {label}",
                            onclick: move |_| props.onpick.call(appt_clone.clone()),
                            div { class: "font-medium truncate", "{label}" }
                            div { class: "truncate opacity-90",
                                time { datetime: "{start_time_iso}", "{start_time}" }
                                " - "
                                time { datetime: "{end_time_iso}", "{end_time}" }
                            }
                        }
                    }
                }
            }
        }
    }
}

/// Top offset + height percentages of an availability window (NaiveTime
/// based) on the full-day dispatch column.
fn availability_geometry(w: &UserAvailabilityResponse) -> (f64, f64) {
    let start = w.start_time.hour() as f64 + w.start_time.minute() as f64 / 60.0;
    let end = w.end_time.hour() as f64 + w.end_time.minute() as f64 / 60.0;
    span_geometry(start, end, 0.0)
}

// ============================================================================
// Scheduling templates management page
// ============================================================================

/// Client `maxlength` caps for the template text fields, matching
/// the server's `validator` length bounds.
const TEMPLATE_NAME_MAX: i64 = 100;
const TEMPLATE_TITLE_MAX: i64 = 255;

/// Scheduling templates management page. Lists the tenant's
/// dispatch and calendar templates and lets a user create, edit, and delete
/// as many as they want via `GET|POST|PUT|DELETE /api/v1/scheduling-templates`.
/// Reachable from the sidebar and from the appointment form's picker.
#[component]
pub fn SchedulingTemplatesPage() -> Element {
    use_page_title("Scheduling Templates");
    // Modal state: None = closed, Some(None) = creating, Some(Some(t)) =
    // editing that template (mirrors the appointment form's `form_state`).
    let mut form_state = use_signal(|| None::<Option<SchedulingTemplateResponse>>);

    // Primary resource. This is a hand-rolled `use_resource` (not the
    // shared `use_templates_resource`, which degrades a failed load to an empty
    // vec) because the list must tell "no templates" apart from "server down" to
    // render ContentUnavailable, and because the create/edit/delete flows call
    // `.restart()`. The fetcher keeps `.ok()` (NOT `.unwrap_or_default()`) so a
    // failed load stays distinguishable, and subscribes to reachability so the
    // list auto-refetches on reconnect.
    let mut templates_resource = use_resource(move || async move {
        let _gen = crate::hooks::fetch::active_tenant_generation();
        let _reachable = crate::hooks::use_server_reachable();
        #[cfg(feature = "app")]
        {
            // SPEC-14.2.5: the management page lists templates via
            // GET /scheduling-templates.
            crate::hooks::fetch::api::get_all_authed::<SchedulingTemplateResponse>(
                "/scheduling-templates",
            )
            .await
            .inspect_err(|e| tracing::error!("scheduling template load failed: {e}"))
            .ok()
        }
        #[cfg(not(feature = "app"))]
        {
            Some(Vec::<SchedulingTemplateResponse>::new())
        }
    });
    let snapshot = templates_resource.read_unchecked();
    let is_loading = snapshot.is_none();
    let fetch_failed = matches!(*snapshot, Some(None));
    let templates: Vec<SchedulingTemplateResponse> = match &*snapshot {
        Some(Some(v)) => v.clone(),
        _ => Vec::new(),
    };

    // A failed load while the server is flagged down is an outage,
    // not an empty template list - render the honest unavailable state instead.
    // A fetch that fails while still reachable (a 4xx) keeps the empty state
    // below. Writes are blocked while down; `can_mutate` disables the New
    // Template buttons and the create/edit modal's Save + Delete.
    // SPEC-14.2.25: a failed load while the server is flagged unreachable
    // renders ContentUnavailable instead of an empty-state list.
    let reachable = crate::hooks::use_server_reachable();
    let can_mutate = crate::hooks::use_can_mutate();
    let can_write = crate::hooks::use_auth().read().can_write();
    if fetch_failed && !reachable {
        return rsx! {
            crate::components::ContentUnavailable { title: "Scheduling Templates".to_string() }
        };
    }

    rsx! {
        PageHeader {
            title: "Scheduling Templates",
            subtitle: "Reusable appointment shapes. Pick one on the appointment form to pre-fill the type, duration, title, and location, then just choose a start time. Dispatch templates are for on-site work; calendar templates are for client calls and status updates.",
            actions: rsx! {
                Button {
                    variant: ButtonVariant::Primary,
                    // Block creating a template while the server is down.
                    disabled: !can_mutate || !can_write,
                    title: (!can_mutate).then(|| "Can't create a template while the server is unreachable".to_string()),
                    onclick: move |_| form_state.set(Some(None)),
                    PlusIcon { size: IconSize::Small, class: "mr-2".to_string() }
                    "New Template"
                }
            },
        }

        Card { padding: false,
            if is_loading {
                div { class: "py-12 text-center text-sm text-muted", "Loading templates…" }
            } else if templates.is_empty() {
                div { class: "p-6",
                    EmptyState {
                        icon: rsx! { SwatchIcon { size: IconSize::Large } },
                        title: "No templates yet".to_string(),
                        description: "Create a dispatch or calendar template to speed up scheduling. Templates pre-fill an appointment so you only pick a start time.".to_string(),
                        actions: rsx! {
                            Button {
                                variant: ButtonVariant::Primary,
                                // Block creating a template while the server is down.
                                disabled: !can_mutate || !can_write,
                                title: (!can_mutate).then(|| "Can't create a template while the server is unreachable".to_string()),
                                onclick: move |_| form_state.set(Some(None)),
                                PlusIcon { size: IconSize::Small, class: "mr-2".to_string() }
                                "New Template"
                            }
                        },
                    }
                }
            } else {
                ul { class: "divide-y divide-line",
                    for t in templates.iter() {
                        {
                            let row = t.clone();
                            let edit_row = t.clone();
                            let kind_label = template_kind_label(&t.kind);
                            let type_label = t.appointment_type.clone();
                            let duration = humanize_minutes(t.duration_minutes);
                            let buffer = travel_buffer_help(t);
                            let name = t.name.clone();
                            rsx! {
                                li { key: "{row.id}", class: "flex items-center justify-between gap-4 p-4",
                                    div { class: "min-w-0",
                                        div { class: "flex items-center gap-2",
                                            span { class: "font-medium text-content", "{name}" }
                                            span { class: "text-xs rounded-full bg-surface-2 text-muted px-2 py-0.5", "{kind_label}" }
                                        }
                                        p { class: "text-sm text-muted",
                                            "{type_label} - {duration}"
                                        }
                                        if let Some(b) = buffer {
                                            p { class: "text-xs text-muted", "{b}" }
                                        }
                                    }
                                    div { class: "flex items-center gap-2 shrink-0",
                                        Button {
                                            variant: ButtonVariant::Ghost,
                                            size: ButtonSize::Small,
                                            onclick: move |_| form_state.set(Some(Some(edit_row.clone()))),
                                            PencilIcon { size: IconSize::Small, class: "mr-1".to_string() }
                                            "Edit"
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }

        if let Some(editing) = form_state.read().clone() {
            TemplateFormModal {
                existing: editing,
                onclose: move |_| form_state.set(None),
                // SPEC-14.2.28: a successful save or delete refetches the
                // template list.
                onsaved: move |_| {
                    form_state.set(None);
                    templates_resource.restart();
                },
            }
        }
    }
}

#[derive(Props, Clone, PartialEq)]
struct TemplateFormModalProps {
    /// `None` => create a new template; `Some(t)` => edit it.
    existing: Option<SchedulingTemplateResponse>,
    onclose: EventHandler<()>,
    onsaved: EventHandler<()>,
}

#[component]
fn TemplateFormModal(props: TemplateFormModalProps) -> Element {
    // Gate the write actions (Save / Delete) on server reachability and on
    // role, mirroring the appointment form. The modal opens from the Edit
    // button even during an outage or for a ReadOnly caller, so the
    // mutating buttons carry both guards.
    let can_mutate = crate::hooks::use_can_mutate();
    let can_write = crate::hooks::use_auth().read().can_write();
    let existing = props.existing.clone();
    let is_edit = existing.is_some();
    let modal_title = if is_edit {
        "Edit Template"
    } else {
        "New Template"
    };

    let init_name = existing
        .as_ref()
        .map(|t| t.name.clone())
        .unwrap_or_default();
    let init_kind = existing
        .as_ref()
        .map(|t| t.kind.clone())
        .filter(|k| !k.is_empty())
        .unwrap_or_else(|| "dispatch".to_string());
    let init_type = existing
        .as_ref()
        .map(|t| t.appointment_type.clone())
        .filter(|t| !t.is_empty())
        .unwrap_or_else(|| "meeting".to_string());
    let init_duration = existing
        .as_ref()
        .map(|t| t.duration_minutes.max(0))
        .unwrap_or(60);
    let init_before = existing
        .as_ref()
        .map(|t| t.travel_before_minutes.max(0))
        .unwrap_or(0);
    let init_after = existing
        .as_ref()
        .map(|t| t.travel_after_minutes.max(0))
        .unwrap_or(0);
    let init_title = existing
        .as_ref()
        .and_then(|t| t.default_title.clone())
        .unwrap_or_default();
    let init_location = existing
        .as_ref()
        .and_then(|t| t.default_location.clone())
        .unwrap_or_default();
    let init_notes = existing
        .as_ref()
        .and_then(|t| t.notes.clone())
        .unwrap_or_default();

    let mut name = use_signal(|| init_name);
    let mut kind = use_signal(|| init_kind);
    let mut appointment_type = use_signal(|| init_type);
    let mut duration_value = use_signal(|| init_duration.to_string());
    let mut before_value = use_signal(|| init_before.to_string());
    let mut after_value = use_signal(|| init_after.to_string());
    let mut default_title = use_signal(|| init_title);
    let mut default_location = use_signal(|| init_location);
    let mut notes = use_signal(|| init_notes);
    let mut saving = use_signal(|| false);
    let mut deleting = use_signal(|| false);
    let mut error = use_signal(String::new);
    let mut confirming_delete = use_signal(|| false);

    let onsaved = props.onsaved;
    let onclose = props.onclose;
    let edit_id = existing.as_ref().map(|t| t.id);
    let is_dispatch = kind.read().as_str() == "dispatch";

    let handle_save = move |_| {
        if saving() || deleting() {
            return;
        }
        // SPEC-14.2.23: template Name is required, Duration must be a
        // positive whole number of minutes, and (dispatch kind only) the
        // travel buffers must be non-negative whole numbers, each with its
        // own inline error message.
        let name_val = name.read().trim().to_string();
        if name_val.is_empty() {
            error.set("Name is required.".to_string());
            return;
        }
        let Some(duration) = parse_positive_i32(&duration_value.read()) else {
            error.set("Duration must be a whole number of minutes greater than 0.".to_string());
            return;
        };
        // Buffers are dispatch-only: a calendar template stores zeroes. A
        // blank buffer reads as 0.
        let (before, after) = if is_dispatch {
            let Some(b) = parse_nonneg_i32(&before_value.read()) else {
                error.set("Travel before must be 0 or more minutes.".to_string());
                return;
            };
            let Some(a) = parse_nonneg_i32(&after_value.read()) else {
                error.set("Travel after must be 0 or more minutes.".to_string());
                return;
            };
            (b, a)
        } else {
            (0, 0)
        };

        let kind_val = kind.read().clone();
        let type_val = appointment_type.read().clone();
        let title = optional(&default_title.read());
        let location = optional(&default_location.read());
        let notes_val = optional(&notes.read());

        saving.set(true);
        error.set(String::new());

        spawn(async move {
            #[cfg(feature = "app")]
            {
                // SPEC-14.2.5: create POSTs to /scheduling-templates;
                // update PUTs to /scheduling-templates/{id}.
                let result: Result<(), crate::hooks::fetch::api::ApiError> = match edit_id {
                    None => {
                        let body = CreateSchedulingTemplateRequest {
                            name: name_val,
                            kind: kind_val,
                            appointment_type: type_val,
                            duration_minutes: duration,
                            travel_before_minutes: before,
                            travel_after_minutes: after,
                            default_title: title,
                            default_location: location,
                            default_ticket_id: None,
                            notes: notes_val,
                        };
                        crate::hooks::fetch::api::post_authed_typed::<SchedulingTemplateResponse, _>(
                            "/scheduling-templates",
                            &body,
                        )
                        .await
                        .map(|_| ())
                    }
                    Some(id) => {
                        // `default_ticket_id` is intentionally omitted: this
                        // form has no ticket picker, and a missing field is
                        // COALESCE'd to the stored value server-side, so a
                        // ticket set via the API is preserved across edits.
                        let body = UpdateSchedulingTemplateRequest {
                            name: Some(name_val),
                            kind: Some(kind_val),
                            appointment_type: Some(type_val),
                            duration_minutes: Some(duration),
                            travel_before_minutes: Some(before),
                            travel_after_minutes: Some(after),
                            default_title: title,
                            default_location: location,
                            default_ticket_id: None,
                            notes: notes_val,
                        };
                        let path = format!("/scheduling-templates/{id}");
                        crate::hooks::fetch::api::put_authed_typed::<SchedulingTemplateResponse, _>(
                            &path, &body,
                        )
                        .await
                        .map(|_| ())
                    }
                };
                match result {
                    Ok(()) => onsaved.call(()),
                    Err(e) => error.set(format!("Could not save template: {}", e.user_message())),
                }
            }
            #[cfg(not(feature = "app"))]
            {
                let _ = (
                    edit_id, name_val, kind_val, type_val, duration, before, after, title,
                    location, notes_val,
                );
            }
            saving.set(false);
        });
    };

    // SPEC-14.2.24: Delete opens a confirmation dialog before the DELETE
    // request fires.
    let handle_delete = move |_| {
        if edit_id.is_none() || saving() || deleting() {
            return;
        }
        confirming_delete.set(true);
    };
    let on_confirm_delete = move |_: ()| {
        let Some(id) = edit_id else { return };
        if deleting() {
            return;
        }
        deleting.set(true);
        error.set(String::new());
        spawn(async move {
            #[cfg(feature = "app")]
            {
                // SPEC-14.2.5: delete sends DELETE /scheduling-templates/{id}.
                let path = format!("/scheduling-templates/{id}");
                match crate::hooks::fetch::api::delete_authed_typed(&path).await {
                    Ok(()) => onsaved.call(()),
                    Err(e) => error.set(format!("Could not delete template: {}", e.user_message())),
                }
            }
            #[cfg(not(feature = "app"))]
            {
                let _ = id;
            }
            deleting.set(false);
            confirming_delete.set(false);
        });
    };

    let footer = rsx! {
        if is_edit {
            Button {
                variant: ButtonVariant::Danger,
                loading: *deleting.read(),
                // Block delete while the server is unreachable or the caller is ReadOnly.
                disabled: !can_mutate || !can_write,
                title: (!can_mutate).then(|| "Can't delete while the server is unreachable".to_string()),
                onclick: handle_delete,
                "Delete"
            }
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
            // Block save (create/update) while the server is unreachable or the caller is ReadOnly.
            disabled: !can_mutate || !can_write,
            title: (!can_mutate).then(|| "Can't save while the server is unreachable".to_string()),
            onclick: handle_save,
            if is_edit { "Save Changes" } else { "Create Template" }
        }
    };

    rsx! {
        Modal {
            open: true,
            title: modal_title,
            size: ModalSize::Large,
            onclose: move |_| onclose.call(()),
            footer,
            div { class: "space-y-4",
                if !error.read().is_empty() {
                    ErrorBanner { "{error.read()}" }
                }
                Input {
                    name: "tmpl_name",
                    label: "Name",
                    placeholder: "e.g. On-site visit",
                    required: true,
                    maxlength: TEMPLATE_NAME_MAX,
                    value: name.read().clone(),
                    oninput: move |e: FormEvent| name.set(e.value()),
                }
                div { class: "grid grid-cols-1 gap-4 sm:grid-cols-2",
                    Select {
                        name: "tmpl_kind",
                        label: "Kind",
                        options: template_kind_options(),
                        help: "Dispatch templates are for on-site work (with optional travel buffers); calendar templates are for client calls and status updates."
                            .to_string(),
                        value: kind.read().clone(),
                        onchange: move |e: FormEvent| kind.set(e.value()),
                    }
                    Select {
                        name: "tmpl_type",
                        label: "Appointment type",
                        options: appointment_type_options(),
                        value: appointment_type.read().clone(),
                        onchange: move |e: FormEvent| appointment_type.set(e.value()),
                    }
                }
                div { class: "grid grid-cols-1 gap-4 sm:grid-cols-3",
                    Input {
                        name: "tmpl_duration",
                        label: "Duration (minutes)",
                        r#type: "number".to_string(),
                        min: "1".to_string(),
                        required: true,
                        value: duration_value.read().clone(),
                        oninput: move |e: FormEvent| duration_value.set(e.value()),
                    }
                    if is_dispatch {
                        Input {
                            name: "tmpl_before",
                            label: "Travel before (min)",
                            r#type: "number".to_string(),
                            min: "0".to_string(),
                            value: before_value.read().clone(),
                            oninput: move |e: FormEvent| before_value.set(e.value()),
                        }
                        Input {
                            name: "tmpl_after",
                            label: "Travel after (min)",
                            r#type: "number".to_string(),
                            min: "0".to_string(),
                            value: after_value.read().clone(),
                            oninput: move |e: FormEvent| after_value.set(e.value()),
                        }
                    }
                }
                Input {
                    name: "tmpl_default_title",
                    label: "Default title",
                    placeholder: "Pre-fills the appointment title (optional)",
                    maxlength: TEMPLATE_TITLE_MAX,
                    value: default_title.read().clone(),
                    oninput: move |e: FormEvent| default_title.set(e.value()),
                }
                Input {
                    name: "tmpl_default_location",
                    label: "Default location",
                    placeholder: "e.g. Client site / Remote (optional)",
                    value: default_location.read().clone(),
                    oninput: move |e: FormEvent| default_location.set(e.value()),
                }
                Textarea {
                    name: "tmpl_notes",
                    label: "Notes",
                    rows: 3,
                    help: "Internal notes about this template (optional).".to_string(),
                    value: notes.read().clone(),
                    oninput: move |e: FormEvent| notes.set(e.value()),
                }
            }
        }
        // SPEC-14.2.29: deleting a template never deletes or modifies any
        // appointment previously created from it.
        crate::components::ConfirmDialog {
            open: confirming_delete(),
            title: "Delete template".to_string(),
            message: "Delete this template? This cannot be undone. Existing appointments are not affected.".to_string(),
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

/// Parse a positive whole-number minutes string from a `type="number"` input.
/// `None` for empty / non-numeric / non-positive values so the form surfaces
/// a validation error.
fn parse_positive_i32(s: &str) -> Option<i32> {
    let n: i32 = s.trim().parse().ok()?;
    (n > 0).then_some(n)
}

/// Parse a non-negative whole-number minutes string; a blank value reads as
/// `0` (an omitted travel buffer). `None` for non-numeric / negative input.
fn parse_nonneg_i32(s: &str) -> Option<i32> {
    let trimmed = s.trim();
    if trimmed.is_empty() {
        return Some(0);
    }
    let n: i32 = trimmed.parse().ok()?;
    (n >= 0).then_some(n)
}

#[cfg(test)]
mod lanes_tests {
    use super::lanes_from_intervals;
    use chrono::{DateTime, Utc};

    /// Hour `h` of a fixed day as a UTC instant.
    fn t(h: i64) -> DateTime<Utc> {
        DateTime::<Utc>::from_timestamp(h * 3600, 0).unwrap()
    }

    #[test]
    fn empty_and_single() {
        assert_eq!(lanes_from_intervals(&[]), Vec::<(usize, usize)>::new());
        assert_eq!(lanes_from_intervals(&[(t(9), t(10))]), vec![(0, 1)]);
    }

    #[test]
    fn sequential_share_one_lane() {
        // 9-10 then 10-11: touching, not overlapping -> same lane, single column.
        let got = lanes_from_intervals(&[(t(9), t(10)), (t(10), t(11))]);
        assert_eq!(got, vec![(0, 1), (0, 1)]);
    }

    #[test]
    fn two_overlapping_split_into_two_columns() {
        let got = lanes_from_intervals(&[(t(9), t(11)), (t(10), t(12))]);
        assert_eq!(got, vec![(0, 2), (1, 2)]);
    }

    #[test]
    fn cluster_shares_column_count_and_reuses_freed_lane() {
        // A 9-10, B 9-11, C 10-11: all one cluster; C reuses A's freed lane 0.
        let got = lanes_from_intervals(&[(t(9), t(10)), (t(9), t(11)), (t(10), t(11))]);
        assert_eq!(got, vec![(0, 2), (1, 2), (0, 2)]);
    }

    #[test]
    fn disjoint_clusters_counted_independently() {
        // Two overlapping (cols=2), a gap, then a lone event (cols=1).
        let got = lanes_from_intervals(&[(t(9), t(11)), (t(10), t(12)), (t(14), t(15))]);
        assert_eq!(got, vec![(0, 2), (1, 2), (0, 1)]);
    }
}

#[cfg(test)]
mod rrule_tests {
    use super::validate_rrule;

    #[test]
    fn accepts_valid_rules() {
        assert!(validate_rrule("FREQ=WEEKLY;BYDAY=MO").is_ok());
        assert!(validate_rrule("FREQ=DAILY").is_ok());
        assert!(validate_rrule("FREQ=MONTHLY;BYDAY=-1FR;INTERVAL=2").is_ok());
        assert!(validate_rrule("FREQ=WEEKLY;COUNT=10;WKST=SU").is_ok());
        assert!(validate_rrule("FREQ=YEARLY;UNTIL=20271231").is_ok());
        assert!(validate_rrule("FREQ=DAILY;UNTIL=20271231T235959Z").is_ok());
        // Optional RRULE: prefix and lowercase keys/values tolerated.
        assert!(validate_rrule("RRULE:FREQ=WEEKLY;BYDAY=MO,WE,FR").is_ok());
        assert!(validate_rrule("freq=weekly;byday=mo").is_ok());
    }

    #[test]
    fn rejects_garbage() {
        assert!(validate_rrule("GARBAGE NOT A RULE").is_err());
        assert!(validate_rrule("").is_err());
        assert!(validate_rrule("   ").is_err());
    }

    #[test]
    fn requires_freq() {
        assert!(validate_rrule("COUNT=5").is_err());
        assert!(validate_rrule("INTERVAL=2;BYDAY=MO").is_err());
    }

    #[test]
    fn rejects_unknown_part_and_bad_values() {
        assert!(validate_rrule("FREQ=WEEKLY;BOGUS=1").is_err());
        assert!(validate_rrule("FREQ=FORTNIGHTLY").is_err());
        assert!(validate_rrule("FREQ=WEEKLY;COUNT=0").is_err());
        assert!(validate_rrule("FREQ=WEEKLY;INTERVAL=x").is_err());
        assert!(validate_rrule("FREQ=WEEKLY;BYDAY=XX").is_err());
        assert!(validate_rrule("FREQ=WEEKLY;UNTIL=notadate").is_err());
        assert!(validate_rrule("FREQ=WEEKLY;BYMONTH=abc").is_err());
        // Malformed structure.
        assert!(validate_rrule("FREQ=WEEKLY;;BYDAY=MO").is_err());
        assert!(validate_rrule("FREQ").is_err());
        assert!(validate_rrule("FREQ=WEEKLY;BYDAY=").is_err());
    }

    #[test]
    fn rejects_count_and_until_together() {
        assert!(validate_rrule("FREQ=DAILY;COUNT=5;UNTIL=20271231").is_err());
    }
}

#[cfg(test)]
mod duration_tests {
    use super::{add_minutes_to_local, parse_local_datetime_to_utc};

    // Outside a Dioxus runtime `user_timezone()` falls back to UTC, so the
    // local parse/format round-trips through UTC deterministically here.

    #[test]
    fn adds_preset_duration_to_start() {
        // Start + 60 minutes => End one hour later.
        assert_eq!(
            add_minutes_to_local("2026-06-18T09:00", 60).as_deref(),
            Some("2026-06-18T10:00")
        );
        // 90 minutes crosses the hour boundary.
        assert_eq!(
            add_minutes_to_local("2026-06-18T09:00", 90).as_deref(),
            Some("2026-06-18T10:30")
        );
        // Crossing midnight rolls the date forward.
        assert_eq!(
            add_minutes_to_local("2026-06-18T23:30", 60).as_deref(),
            Some("2026-06-19T00:30")
        );
    }

    #[test]
    fn shifting_start_preserves_duration() {
        // The derived End is always Start + duration, so moving Start by 30
        // minutes shifts End by the same delta with the duration intact.
        let early = add_minutes_to_local("2026-06-18T09:00", 60).unwrap();
        let late = add_minutes_to_local("2026-06-18T09:30", 60).unwrap();
        let early_end = parse_local_datetime_to_utc(&early).unwrap();
        let late_end = parse_local_datetime_to_utc(&late).unwrap();
        assert_eq!((late_end - early_end).num_minutes(), 30);
    }

    #[test]
    fn back_computes_custom_duration() {
        // The custom End path back-computes minutes from (end - start).
        let start = parse_local_datetime_to_utc("2026-06-18T09:00").unwrap();
        let end = parse_local_datetime_to_utc("2026-06-18T11:15").unwrap();
        assert_eq!((end - start).num_minutes(), 135);
    }

    #[test]
    fn rejects_malformed_start() {
        assert_eq!(add_minutes_to_local("", 60), None);
        assert_eq!(add_minutes_to_local("not-a-date", 60), None);
    }
}

#[cfg(test)]
mod template_tests {
    use super::{
        humanize_minutes, parse_nonneg_i32, parse_positive_i32, template_kind_label,
        template_option_label, travel_buffer_help,
    };
    use crate::modules::calendar::SchedulingTemplateResponse;

    fn template(
        kind: &str,
        name: &str,
        duration: i32,
        before: i32,
        after: i32,
    ) -> SchedulingTemplateResponse {
        SchedulingTemplateResponse {
            id: uuid::Uuid::nil(),
            name: name.to_string(),
            kind: kind.to_string(),
            appointment_type: "meeting".to_string(),
            duration_minutes: duration,
            travel_before_minutes: before,
            travel_after_minutes: after,
            default_title: None,
            default_location: None,
            default_ticket_id: None,
            notes: None,
            created_at: None,
            updated_at: None,
        }
    }

    #[test]
    fn humanizes_durations() {
        assert_eq!(humanize_minutes(45), "45m");
        assert_eq!(humanize_minutes(60), "1h");
        assert_eq!(humanize_minutes(90), "1h 30m");
        assert_eq!(humanize_minutes(120), "2h");
        // Defensive: a negative value clamps to zero rather than panicking.
        assert_eq!(humanize_minutes(-5), "0m");
    }

    #[test]
    fn labels_picker_option_by_kind_and_length() {
        let t = template("dispatch", "On-site visit", 120, 30, 30);
        assert_eq!(template_option_label(&t), "Dispatch: On-site visit (2h)");
        let c = template("calendar", "Discovery call", 60, 0, 0);
        assert_eq!(template_option_label(&c), "Calendar: Discovery call (1h)");
    }

    #[test]
    fn kind_label_falls_back_for_unknown() {
        assert_eq!(template_kind_label("dispatch"), "Dispatch");
        assert_eq!(template_kind_label("calendar"), "Calendar");
        assert_eq!(template_kind_label("mystery"), "Template");
    }

    #[test]
    fn travel_buffer_help_only_for_dispatch_with_buffers() {
        // Calendar templates never surface buffers.
        assert_eq!(
            travel_buffer_help(&template("calendar", "Call", 60, 30, 30)),
            None
        );
        // Dispatch with zero buffers => no note.
        assert_eq!(
            travel_buffer_help(&template("dispatch", "Visit", 60, 0, 0)),
            None
        );
        // Both buffers set.
        assert_eq!(
            travel_buffer_help(&template("dispatch", "Visit", 60, 30, 30)).as_deref(),
            Some("Includes 30m travel before and 30m after.")
        );
        // Only before.
        assert_eq!(
            travel_buffer_help(&template("dispatch", "Visit", 60, 15, 0)).as_deref(),
            Some("Includes 15m travel before.")
        );
        // Only after.
        assert_eq!(
            travel_buffer_help(&template("dispatch", "Visit", 60, 0, 45)).as_deref(),
            Some("Includes 45m travel after.")
        );
    }

    #[test]
    fn parses_positive_duration() {
        assert_eq!(parse_positive_i32("60"), Some(60));
        assert_eq!(parse_positive_i32("  90 "), Some(90));
        assert_eq!(parse_positive_i32("0"), None);
        assert_eq!(parse_positive_i32("-5"), None);
        assert_eq!(parse_positive_i32(""), None);
        assert_eq!(parse_positive_i32("abc"), None);
    }

    #[test]
    fn parses_nonneg_buffer_with_blank_as_zero() {
        assert_eq!(parse_nonneg_i32("0"), Some(0));
        assert_eq!(parse_nonneg_i32("30"), Some(30));
        // Blank reads as an omitted (zero) buffer.
        assert_eq!(parse_nonneg_i32(""), Some(0));
        assert_eq!(parse_nonneg_i32("   "), Some(0));
        assert_eq!(parse_nonneg_i32("-1"), None);
        assert_eq!(parse_nonneg_i32("x"), None);
    }
}

#[cfg(test)]
mod grid_geometry_tests {
    use super::{
        hour_shade_class, is_work_hour, span_geometry, GRID_END_HOUR, GRID_START_HOUR,
        WORK_END_HOUR, WORK_START_HOUR,
    };

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-6
    }

    #[test]
    fn grid_spans_full_midnight_to_midnight_day() {
        // The axis is a full 24-hour day, not a 7-19 window.
        assert_eq!(GRID_START_HOUR, 0);
        assert_eq!(GRID_END_HOUR, 24);
        let (off, size) = span_geometry(0.0, 24.0, 0.0);
        assert!(close(off, 0.0));
        assert!(close(size, 100.0));
    }

    #[test]
    fn in_hours_span_maps_to_true_fraction() {
        // 9:00-10:00 -> 9/24 offset, 1/24 size.
        let (off, size) = span_geometry(9.0, 10.0, 0.0);
        assert!(close(off, 9.0 / 24.0 * 100.0));
        assert!(close(size, 1.0 / 24.0 * 100.0));
    }

    #[test]
    fn out_of_hours_slots_render_at_true_offset_not_clamped() {
        // 2 AM used to clamp to the 7 AM edge (offset 0); now it sits at 2/24.
        let (early, _) = span_geometry(2.0, 3.0, 0.0);
        assert!(early > 0.0);
        assert!(close(early, 2.0 / 24.0 * 100.0));
        // 10 PM used to clamp to the 7 PM edge; now near the bottom of the day.
        let (late, _) = span_geometry(22.0, 23.0, 0.0);
        assert!(close(late, 22.0 / 24.0 * 100.0));
    }

    #[test]
    fn span_extending_past_working_hours_keeps_its_true_extent() {
        // A 6 AM-8 PM appointment spans past both old edges without being
        // squeezed into 7-19: offset 6/24, size 14/24.
        let (off, size) = span_geometry(6.0, 20.0, 0.0);
        assert!(close(off, 6.0 / 24.0 * 100.0));
        assert!(close(size, 14.0 / 24.0 * 100.0));
    }

    #[test]
    fn clamps_only_to_the_grid_edges_never_inverts() {
        // Defensive: out-of-grid inputs clamp to 0..24.
        let (off, size) = span_geometry(-1.0, 25.0, 0.0);
        assert!(close(off, 0.0));
        assert!(close(size, 100.0));
        // End before start collapses to zero width at the start offset.
        let (off2, size2) = span_geometry(10.0, 9.0, 0.0);
        assert!(close(off2, 10.0 / 24.0 * 100.0));
        assert!(close(size2, 0.0));
    }

    #[test]
    fn min_size_floors_short_or_zero_length_spans() {
        let (_, size) = span_geometry(9.0, 9.0, 3.0);
        assert!(close(size, 3.0));
    }

    #[test]
    fn working_hours_window_and_shading() {
        assert_eq!((WORK_START_HOUR, WORK_END_HOUR), (7, 19));
        // Inclusive start, exclusive end.
        assert!(!is_work_hour(6));
        assert!(is_work_hour(7));
        assert!(is_work_hour(18));
        assert!(!is_work_hour(19));
        assert!(!is_work_hour(0));
        assert!(!is_work_hour(23));
        // In-hours plain, out-of-hours muted (never struck through).
        assert_eq!(hour_shade_class(9), "");
        assert_eq!(hour_shade_class(2), "bg-surface-2");
        assert_eq!(hour_shade_class(22), "bg-surface-2");
    }

    /// Recurrence guard: nothing may announce itself as a button
    /// without being operable from the keyboard.
    ///
    /// A source scan, because these are Dioxus components that need a browser to
    /// render and what is being pinned is a property of the markup rather than
    /// of a value. The failure it catches is specific and silent: a keyboard
    /// user tabs to a cell, hears "Create appointment on this day, button",
    /// presses Enter, and nothing happens. That is strictly worse than the
    /// element not being focusable, because the user has been told it works.
    #[test]
    fn every_element_that_claims_to_be_a_button_can_be_activated_by_keyboard() {
        const SRC: &str = include_str!("calendar.rs");
        let production = SRC
            .split_once("#[cfg(test)]")
            .map(|(before, _)| before)
            .expect("this file has a test module");

        let declared = production.matches(r#"role: "button""#).count();
        assert_eq!(
            declared, 3,
            "the month cell, week column and day column are the three create-targets; \
             a fourth means this guard has not seen it"
        );
        // One `onkeydown` per create-target, plus one per appointment chip (see
        // below). Counting rather than parsing: an element that gained a
        // `role="button"` without a handler moves these two numbers apart.
        assert!(
            production.matches("onkeydown").count() >= declared,
            "every role=\"button\" element needs its own key handler"
        );
        assert!(
            production.contains("fn is_activation_key"),
            "Enter and Space are decided in one place so the three sites cannot drift"
        );
    }

    /// The chips inside each cell must stop keydown, not only click.
    ///
    /// The cell is the chip's ancestor and now activates on Enter/Space, so a
    /// chip that stopped only `onclick` propagation would open the appointment
    /// AND the New Appointment modal behind it. `stop_propagation` does not
    /// suppress the browser's own click synthesis, so the chip still works.
    #[test]
    fn an_appointment_chip_does_not_also_trigger_the_cell_behind_it() {
        const SRC: &str = include_str!("calendar.rs");
        let production = SRC
            .split_once("#[cfg(test)]")
            .map(|(before, _)| before)
            .expect("this file has a test module");

        let click_stops = production.matches("e.stop_propagation();").count();
        assert!(
            click_stops >= 6,
            "each of the three chips stops both click and keydown from reaching its \
             cell, so there are at least six; found {click_stops}"
        );
    }

    /// Why these are not simply `button` elements.
    ///
    /// The issue's acceptance criterion asked for exactly that, and it cannot be
    /// met: every create-target contains the appointment chips, which are
    /// themselves `button`s. A button inside a button is invalid HTML that the
    /// browser silently reparents, which breaks the layout and is its own
    /// accessibility defect. This pins the reason so the swap is not attempted
    /// again from the issue text.
    #[test]
    fn the_create_targets_contain_buttons_which_is_why_they_are_not_buttons() {
        const SRC: &str = include_str!("calendar.rs");
        let production = SRC
            .split_once("#[cfg(test)]")
            .map(|(before, _)| before)
            .expect("this file has a test module");
        assert!(
            production.matches(r#"r#type: "button""#).count() >= 3,
            "each create-target still nests at least one real button (the chips), so \
             promoting the cell itself to a button would nest one inside another"
        );
    }
}

#[cfg(test)]
mod dispatch_geometry_tests {
    use super::availability_geometry;
    use crate::modules::calendar::UserAvailabilityResponse;
    use chrono::NaiveTime;

    fn window(start: (u32, u32), end: (u32, u32)) -> UserAvailabilityResponse {
        UserAvailabilityResponse {
            id: uuid::Uuid::nil(),
            user_id: uuid::Uuid::nil(),
            day_of_week: 1,
            start_time: NaiveTime::from_hms_opt(start.0, start.1, 0).expect("valid start"),
            end_time: NaiveTime::from_hms_opt(end.0, end.1, 0).expect("valid end"),
            is_available: true,
        }
    }

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-6
    }

    #[test]
    fn working_day_window_maps_to_true_vertical_fraction() {
        // 9:00-17:00 starts 9/24 down the column and fills 8/24 of it.
        let (top, height) = availability_geometry(&window((9, 0), (17, 0)));
        assert!(close(top, 9.0 / 24.0 * 100.0));
        assert!(close(height, 8.0 / 24.0 * 100.0));
    }

    #[test]
    fn half_hour_edges_land_mid_row() {
        let (top, height) = availability_geometry(&window((8, 30), (12, 15)));
        assert!(close(top, 8.5 / 24.0 * 100.0));
        assert!(close(height, 3.75 / 24.0 * 100.0));
    }

    #[test]
    fn inverted_window_collapses_to_zero_height() {
        let (top, height) = availability_geometry(&window((14, 0), (10, 0)));
        assert!(close(top, 14.0 / 24.0 * 100.0));
        assert!(close(height, 0.0));
    }
}

#[cfg(test)]
mod readonly_gate_tests {
    /// every mutate control this file gates on `can_mutate`
    /// must also gate on `can_write`, so a ReadOnly caller sees it
    /// disabled even while the server is reachable. Slices off this
    /// module's own source first, since it quotes the exact pattern it
    /// checks for.
    fn code() -> String {
        let src = include_str!("calendar.rs");
        let end = src.find("mod readonly_gate_tests").unwrap();
        src[..end].split_whitespace().collect::<Vec<_>>().join(" ")
    }

    #[test]
    fn readonly_role_disables_every_target_control() {
        let code = code();
        assert_eq!(
            code.matches("let can_write = crate::hooks::use_auth().read().can_write();")
                .count(),
            5,
            "CalendarPage, AppointmentFormModal, DispatchBoardPage, \
             SchedulingTemplatesPage and TemplateFormModal must each read \
             can_write"
        );
        assert_eq!(
            code.matches("disabled: !can_mutate || !can_write,").count(),
            8,
            "New Appointment, Delete, Save/Create Appointment, Schedule \
             Appointment, both New Template buttons, and TemplateFormModal's \
             Delete/Save Changes buttons must combine can_mutate with \
             can_write"
        );
    }

    /// Renders each target control for a real `ReadOnly` fixture and
    /// asserts the `disabled` attribute actually lands in the output,
    /// rather than trusting the source-string check above on its own.
    /// `SchedulingTemplatesPage`'s second "New Template" button
    /// (line 3211, inside the empty-state card) only renders once its
    /// `templates_resource` resolves to an empty list; this harness
    /// never drives that resource to completion (no HTTP backend in a
    /// unit test), so that button is left on the grep-only coverage
    /// above along with the first one it duplicates.
    mod render_tests {
        use super::super::{
            AppointmentFormModal, CalendarPage, DispatchBoardPage, SchedulingTemplatesPage,
            TemplateFormModal,
        };
        use crate::hooks::auth::AuthContext;
        use crate::modules::calendar::{AppointmentResponse, SchedulingTemplateResponse};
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

        fn fixture_appointment() -> AppointmentResponse {
            serde_json::from_value(serde_json::json!({
                "id": "33333333-3333-3333-3333-333333333333",
                "title": "Site visit",
                "assigned_to_id": "44444444-4444-4444-4444-444444444444",
                "start_time": "2026-01-01T09:00:00Z",
                "end_time": "2026-01-01T10:00:00Z",
            }))
            .expect("fixture AppointmentResponse must deserialize")
        }

        fn fixture_template() -> SchedulingTemplateResponse {
            serde_json::from_value(serde_json::json!({
                "id": "55555555-5555-5555-5555-555555555555",
                "name": "Standard visit",
                "kind": "dispatch",
                "appointment_type": "meeting",
                "duration_minutes": 60,
            }))
            .expect("fixture SchedulingTemplateResponse must deserialize")
        }

        #[derive(Clone)]
        enum Target {
            Calendar,
            DispatchBoard,
            Templates,
            AppointmentModal,
            TemplateModal,
        }

        thread_local! {
            static FIXTURE: std::cell::RefCell<Option<(UserRole, Target)>> = const { std::cell::RefCell::new(None) };
        }

        #[derive(Clone, Routable, Debug, PartialEq)]
        enum TestRoute {
            #[route("/")]
            Root {},
        }

        #[component]
        fn Root() -> Element {
            let (role, target) = FIXTURE.with(|f| f.borrow().clone()).expect("fixture set");
            use_context_provider(|| {
                Signal::new(AuthContext {
                    user: Some(fixture_user(role)),
                    ..AuthContext::default()
                })
            });
            crate::components::use_page_title_provider();
            crate::hooks::use_user_roster_provider();
            match target {
                Target::Calendar => rsx! { CalendarPage {} },
                Target::DispatchBoard => rsx! { DispatchBoardPage {} },
                Target::Templates => rsx! { SchedulingTemplatesPage {} },
                Target::AppointmentModal => rsx! {
                    AppointmentFormModal {
                        existing: Some(fixture_appointment()),
                        users: Vec::new(),
                        default_date: chrono::NaiveDate::from_ymd_opt(2026, 1, 1).unwrap(),
                        onclose: move |_| {},
                        onsaved: move |_| {},
                    }
                },
                Target::TemplateModal => rsx! {
                    TemplateFormModal {
                        existing: Some(fixture_template()),
                        onclose: move |_| {},
                        onsaved: move |_| {},
                    }
                },
            }
        }

        fn render(role: UserRole, target: Target) -> String {
            FIXTURE.with(|f| *f.borrow_mut() = Some((role, target)));
            let mut dom = VirtualDom::new(|| rsx! { Router::<TestRoute> {} });
            dom.rebuild_in_place();
            dioxus_ssr::render(&dom)
        }

        macro_rules! readonly_gate_render_test {
            ($name_disabled:ident, $name_enabled:ident, $target:expr) => {
                #[test]
                fn $name_disabled() {
                    let out = render(UserRole::ReadOnly, $target);
                    assert!(
                        out.contains("disabled=\"true\""),
                        "a ReadOnly caller must see the control rendered disabled; got: {out}"
                    );
                }

                #[test]
                fn $name_enabled() {
                    let out = render(UserRole::Admin, $target);
                    assert!(
                        !out.contains("disabled=\"true\""),
                        "an Admin caller (server reachable) must not see the control \
                         disabled; got: {out}"
                    );
                }
            };
        }

        readonly_gate_render_test!(
            readonly_caller_sees_new_appointment_disabled,
            write_capable_caller_sees_new_appointment_enabled,
            Target::Calendar
        );
        readonly_gate_render_test!(
            readonly_caller_sees_schedule_appointment_disabled,
            write_capable_caller_sees_schedule_appointment_enabled,
            Target::DispatchBoard
        );
        readonly_gate_render_test!(
            readonly_caller_sees_new_template_disabled,
            write_capable_caller_sees_new_template_enabled,
            Target::Templates
        );
        readonly_gate_render_test!(
            readonly_caller_sees_appointment_delete_and_save_disabled,
            write_capable_caller_sees_appointment_delete_and_save_enabled,
            Target::AppointmentModal
        );
        readonly_gate_render_test!(
            readonly_caller_sees_template_delete_and_save_disabled,
            write_capable_caller_sees_template_delete_and_save_enabled,
            Target::TemplateModal
        );
    }
}
