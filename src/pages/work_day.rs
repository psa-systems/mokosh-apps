//! The work day, on the Time page. On the server a day
//! is a chain of `work` and `break` segments (`work_day_segments`), clocking
//! in opens a `work` segment, a break closes it and opens a `break` one in
//! one transaction, clocking out closes whichever is open, and
//! `GET /api/v1/workday` reads the day back with the time entries logged
//! that day grouped by what they are attached to, plus the signed gap
//! between clocked and logged minutes. The server reports the gap and never
//! resolves it; this strip shows it and offers "Log time" for the rest.
//!
//! Every route sits behind the time-tracking AND timesheets module gates and
//! answers 404 with either off, exactly as an unmounted route does. That 404
//! is the signal here: the strip renders nothing rather than an error. The
//! two break routes 404 on their own when the tenant's `track_breaks`
//! setting is off, and the day view says so in `track_breaks`, which is what
//! hides the break buttons.
//!
//! The card is weighted around its actual job. Three things about
//! it are decisions rather than styling, and each is easy to undo by accident.
//!
//! **The elapsed figure is anchored on a server value, not on the client
//! clock.** `live_minutes` is the server's own number plus the wall time since
//! this client received it, so a client whose clock is wrong by ten minutes
//! still shows the right elapsed - only the RATE of the local clock is
//! trusted, never its absolute reading. Computing `now - started_at` instead
//! would be simpler and would inherit every skew. This is billing-adjacent
//! data; it must not be invented here.
//!
//! **The state is readable without colour.** `ButtonVariant::Primary` is
//! `bg-accent` and the accent is chosen by the user from fourteen options, one
//! of which is `red`; `ButtonVariant::Danger` is a hardcoded `red-600`. On a
//! red-accent tenant `Clock in` and `Clock out` are nearly the same colour, so
//! the difference between the two states is carried by structure (a timer
//! present or absent, border weight) and by words, with colour as
//! reinforcement only.
//!
//! Segment correction uses the server's
//! `PUT`/`DELETE /workday/segments/{id}`; before it, nothing in this app
//! could reach them, so a mis-tapped clock-in was visible on this card and
//! not fixable from it. Two things about how it is gated.
//!
//! **Whether to draw the control is decided here, and whether to allow it is
//! decided by the server.** `timesheets/segment_editing` is fetched once and
//! evaluated against the segment's owner and the caller's role, so a control
//! is offered only where the request would succeed - the `can_edit` idea
//! without a server field to carry it. That means the rule exists in
//! two places, which is a real cost and is accepted deliberately: the server
//! still enforces, this only decides what to render, and a disagreement
//! surfaces as the server's own refusal rather than as a wrong write.
//!
//! **Reopening is its own action.** On the wire `ended_at` is a double
//! option: absent leaves the end alone, an explicit `null` reopens the
//! segment. A bare empty field meaning "undo the clock-out" is not something
//! anyone discovers, so "Reopen" is a button that sends the null.
//!
//! **A refetch does not blank the card.** The resource restarts on a timer,
//! and a restarted resource reads `None` again, so rendering nothing while
//! pending made the whole strip disappear on a cycle. The last loaded day is
//! held and re-rendered while the next one is in flight; only the very first
//! load renders nothing, which is deliberate and pinned by a test.

use chrono::{DateTime, NaiveDate, TimeZone, Utc};
use dioxus::prelude::*;
use serde::Deserialize;

use crate::components::{
    Button, ButtonSize, ButtonVariant, Card, ClockIcon, ErrorBanner, ExclamationIcon, IconSize,
};
use crate::utils::duration::fmt_duration;
use crate::Route;

/// One `work` or `break` segment as `GET /workday` returns it. `ended_at`
/// is null while the segment is open; `minutes` counts up to now then.
// SPEC-9.57.6: every field but id decodes when the server omits it.
#[derive(Clone, Debug, PartialEq, Deserialize)]
struct RemoteSegment {
    id: uuid::Uuid,
    // SPEC-9.2.15: kind defaults to empty string, not a closed set.
    #[serde(default)]
    kind: String,
    #[serde(default)]
    started_at: Option<DateTime<Utc>>,
    #[serde(default)]
    ended_at: Option<DateTime<Utc>>,
    #[serde(default)]
    minutes: i64,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Default)]
struct RemoteTicketLine {
    ticket_id: uuid::Uuid,
    #[serde(default)]
    ticket_number: Option<String>,
    #[serde(default)]
    ticket_title: Option<String>,
    #[serde(default)]
    minutes: i64,
    #[serde(default)]
    entry_count: i64,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Default)]
struct RemoteProjectLine {
    project_id: uuid::Uuid,
    #[serde(default)]
    project_name: Option<String>,
    #[serde(default)]
    minutes: i64,
    #[serde(default)]
    entry_count: i64,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Default)]
struct RemoteBucket {
    #[serde(default)]
    minutes: i64,
    #[serde(default)]
    entry_count: i64,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Default)]
struct RemoteBreakdown {
    #[serde(default)]
    tickets: Vec<RemoteTicketLine>,
    #[serde(default)]
    projects: Vec<RemoteProjectLine>,
    #[serde(default)]
    administrative: RemoteBucket,
    #[serde(default)]
    unattached: RemoteBucket,
}

/// `WorkDayResponse`, the server's view of one person's day.
// SPEC-9.2.16: every field below defaults to a safe empty value so an
// older or newer server payload still decodes.
#[derive(Clone, Debug, PartialEq, Deserialize)]
struct RemoteWorkDay {
    /// Whose day this is. Every segment on it belongs to this
    /// person, so the correction policy needs no per-segment owner. `Option`
    /// because an older server may not send it, and a day with no owner
    /// offers no correction rather than guessing one.
    #[serde(default)]
    user_id: Option<uuid::Uuid>,
    #[serde(default)]
    date: String,
    /// Where `date` came from - `requested`,
    /// `open_segment` or `today`. A string rather than an enum so an older
    /// server that omits it, or a newer one that adds a value, decodes to
    /// `None` and the card falls back to comparing dates rather than failing
    /// the whole day.
    #[serde(default)]
    date_source: Option<String>,
    #[serde(default)]
    is_clocked_in: bool,
    #[serde(default)]
    on_break: bool,
    #[serde(default)]
    track_breaks: bool,
    #[serde(default)]
    segments: Vec<RemoteSegment>,
    #[serde(default)]
    clocked_minutes: i64,
    #[serde(default)]
    break_minutes: i64,
    #[serde(default)]
    logged_minutes: i64,
    #[serde(default)]
    unlogged_minutes: i64,
    #[serde(default)]
    breakdown: RemoteBreakdown,
}

/// The viewing context the `last_day` fallback was captured for.
/// A refetch under the same key reuses the held day (that is the whole point
/// of the fallback), but a user, tenant or date switch invalidates it.
type LastDayKey = (u64, Option<uuid::Uuid>, Option<NaiveDate>);

/// What the strip loaded: the day, or nothing because the modules are off.
#[derive(Clone, Debug, PartialEq)]
enum DayLoad {
    /// The day, and the instant this client received it. The second half is
    /// what [`live_minutes`] counts from: the server's figures are true as of
    /// that moment and nothing else about the local clock is trusted.
    Day(Box<RemoteWorkDay>, DateTime<Utc>),
    /// The 404 both module gates answer with. Not an error: the feature is
    /// off for this tenant and the strip stays out of the page.
    ModulesOff,
}

/// What the reconciliation slot says about the signed gap.
///
/// `unlogged` is the server's own signed figure: positive when time was
/// clocked and not attributed to any work item, negative when more was logged
/// than clocked. The wording drops "accounted for", which is
/// jargon: it is an accounting word for a technician-facing
/// sentence, and the state it names most often is the one needing an action.
// SPEC-9.56.5: the three wordings of the signed gap.
pub(crate) fn unlogged_label(unlogged: i64) -> String {
    match unlogged {
        0 => "All clocked time is logged".to_string(),
        n if n > 0 => format!("{} not yet logged", fmt_duration(n)),
        n => format!("{} logged beyond the clock", fmt_duration(-n)),
    }
}

/// A clock running longer than this is almost certainly a forgotten
/// clock-out rather than a shift.
///
/// Sixteen hours: long enough that a genuine long day or a double shift does
/// not trip it, short enough that a Monday-evening miss is flagged on Tuesday
/// morning rather than on Wednesday. Hardcoded on purpose for now - a real
/// threshold belongs to the tenant and to a server that can act on it,
/// and inventing a tenant setting the server does not read would
/// be a promise this client cannot keep.
// SPEC-9.55.2: fixed client constant, not a tenant setting.
// SPEC-9.3.8: fixed client-side constant; no tenant setting for it exists server-side.
pub(crate) const STALE_AFTER_HOURS: i64 = 16;

/// The elapsed value to show, anchored on what the server said.
///
/// `base` is the server's own figure for this segment or day, true as of
/// `fetched_at`; the return is that plus the wall time since. The local clock
/// is trusted for how fast time passes and never for what time it is, so a
/// client whose clock is off by ten minutes still shows the right elapsed.
/// Clamped at `base`, because a clock that jumped backwards must not make an
/// elapsed figure shrink.
pub(crate) fn live_minutes(base: i64, fetched_at: DateTime<Utc>, now: DateTime<Utc>) -> i64 {
    // SPEC-9.52.5: server base plus whole minutes since receipt; never shrinks.
    // SPEC-9.52.6: anchored on the receive instant, not on started_at.
    let since = (now - fetched_at).num_minutes();
    base + since.max(0)
}

/// What the card is: out, on the clock, or on a break.
///
/// A break is still clocked in on the wire (`is_clocked_in` is any open
/// segment, `on_break` narrows it), and the two need different treatments, so
/// the three cases are named once here rather than re-derived at each use.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ClockState {
    Out,
    In,
    OnBreak,
}

impl ClockState {
    // SPEC-9.52.1: on_break wins over is_clocked_in.
    pub(crate) fn read(is_clocked_in: bool, on_break: bool) -> Self {
        match (is_clocked_in, on_break) {
            (_, true) => ClockState::OnBreak,
            (true, false) => ClockState::In,
            (false, false) => ClockState::Out,
        }
    }

    /// The words. Half of the non-colour distinction; the other half is that
    /// only the two running states carry a timer at all.
    // SPEC-9.52.2: exact state label strings.
    pub(crate) fn label(self) -> &'static str {
        match self {
            ClockState::Out => "Clocked out",
            ClockState::In => "Clocked in",
            ClockState::OnBreak => "On break",
        }
    }

    /// The container treatment. Border WEIGHT carries the distinction so it
    /// survives greyscale; the tint only reinforces it.
    // SPEC-9.52.4: states differ by border weight and style, not colour only.
    pub(crate) fn container_class(self) -> &'static str {
        match self {
            ClockState::Out => "border border-line bg-surface-2",
            ClockState::In => "border-2 border-accent bg-accent-50 dark:bg-surface-2",
            ClockState::OnBreak => "border-2 border-dashed border-line-strong bg-surface-2",
        }
    }

    // SPEC-9.52.3: In and OnBreak are the running states.
    pub(crate) fn is_running(self) -> bool {
        matches!(self, ClockState::In | ClockState::OnBreak)
    }
}

/// An `HH:MM` on a given day, in the viewer's zone, as an instant.
///
/// A `<input type="time">` yields a wall clock and nothing else, and the
/// segment's timestamps are instants, so the day and the zone are what join
/// them. The zone is the user's profile zone - the same one the segment times
/// are RENDERED in - and not the browser's, or a correction typed as "09:14"
/// would land at a different instant from the "09:14" shown beside it.
///
/// `None` for a time that does not exist in that zone (the hour a DST jump
/// skips) or is ambiguous, rather than silently picking one: the caller shows
/// the refusal instead of writing a time the person did not mean.
// SPEC-9.4.18: resolved against the viewer's profile zone, never the
// browser's, and rejected rather than guessed when the local time does not
// exist or is ambiguous.
pub(crate) fn local_time_to_utc(
    date: NaiveDate,
    hhmm: &str,
    tz: chrono_tz::Tz,
) -> Option<DateTime<Utc>> {
    // SPEC-9.59.1: profile zone, not the browser's.
    // SPEC-9.59.2: unparsable, nonexistent or ambiguous local time gives None.
    let time = chrono::NaiveTime::parse_from_str(hhmm, "%H:%M").ok()?;
    let naive = date.and_time(time);
    tz.from_local_datetime(&naive)
        .single()
        .map(|local| local.with_timezone(&Utc))
}

/// The `HH:MM` an instant reads as in the viewer's zone, for prefilling the
/// input above. Round-trips with `local_time_to_utc` for every time that
/// exists once in the zone.
// SPEC-9.59.3: inverse of local_time_to_utc for unambiguous times.
pub(crate) fn utc_to_local_time(dt: DateTime<Utc>, tz: chrono_tz::Tz) -> String {
    dt.with_timezone(&tz).format("%H:%M").to_string()
}

/// The tenant's segment-correction policy, as this card needs it.
///
/// The names are the server's closed set (`SegmentEditPolicy`) and
/// the default for an unset or unrecognised value is the server's too. The
/// page that WRITES this setting owns the list and its wording
/// (`settings_timesheet_editing`); this is only the read.
// SPEC-9.4.17: display gate only; "off" hides Correct even for the owner,
// "owner_or_manager" widens it, anything else falls back to owner-or-admin.
pub(crate) fn segment_edit_allowed(
    policy: &str,
    caller_id: uuid::Uuid,
    caller_is_admin: bool,
    caller_can_manage: bool,
    owner_id: uuid::Uuid,
) -> bool {
    // SPEC-9.58.3: off refuses everyone, the owner included.
    // SPEC-9.58.4: owner_or_manager allows anyone who can manage users.
    match policy {
        "off" => false,
        "owner_or_manager" => caller_id == owner_id || caller_can_manage,
        // SPEC-9.58.5: unknown values read as owner_or_admin.
        // `owner_or_admin` and anything this build does not recognise, which
        // is what the server falls back to as well.
        _ => caller_id == owner_id || caller_is_admin,
    }
}

/// The line that names the day when it is not the reader's today.
///
/// `GET /workday` with no date returns the OPEN segment's date, not today, so
/// a clock left running overnight shows yesterday's card - correct, and
/// baffling if the card does not say so. `None` when the day being shown IS
/// today, because then there is nothing to explain.
///
/// It reads `date_source` first. What that buys is
/// narrow and worth stating exactly: when the server says it answered with
/// `today`, the card believes it, instead of re-deciding "is this today?"
/// against this client's own clock and zone. Those agree almost always and
/// disagree precisely around midnight or on a skewed clock, which is when a
/// "Showing Tuesday" on what the server calls today would be wrong. Without
/// the field (an older server) the comparison is still the fallback.
pub(crate) fn other_day_note(
    shown: &str,
    source: Option<&str>,
    today: chrono::NaiveDate,
    running: bool,
) -> Option<String> {
    // SPEC-9.53.2: the server's `today` is believed over the client date.
    if source == Some("today") {
        return None;
    }
    // SPEC-9.53.4: an unparsable date yields no note.
    let shown_date = chrono::NaiveDate::parse_from_str(shown, "%Y-%m-%d").ok()?;
    // SPEC-9.53.3: otherwise compare with the viewer's today.
    if shown_date == today {
        return None;
    }
    let pretty = shown_date.format("%A %-d %b");
    // SPEC-9.53.1: note wording differs for a running clock.
    Some(if running {
        format!("Still clocked in from {pretty}")
    } else {
        format!("Showing {pretty}")
    })
}

/// Whether `WorkDayStrip` should skip `GET /workday` rather
/// than send a request the server is certain to answer 404, because the
/// module gate is known off. `None` (still loading, or an unreadable
/// generation) keeps today's behaviour of asking anyway and mapping a 404 to
/// [`DayLoad::ModulesOff`]; only a loaded [`crate::hooks::modules::ModuleFlags`]
/// missing either gate module is enough to skip.
pub(crate) fn should_skip_workday(flags: Option<&crate::hooks::modules::ModuleFlags>) -> bool {
    // SPEC-9.50.3: skip only when loaded flags lack either gate module.
    // SPEC-9.50.4: unknown flags still ask.
    match flags {
        None => false,
        Some(f) => {
            !f.enabled.iter().any(|m| m == "timesheets")
                || !f.enabled.iter().any(|m| m == "time_tracking")
        }
    }
}

/// The `date` query the strip sends: nothing for the server's own today
/// (the caller's zone, never the UTC day), or the picked day.
pub(crate) fn day_query(date: Option<NaiveDate>, user_id: Option<uuid::Uuid>) -> String {
    // SPEC-9.51.1: date then user_id; SPEC-9.51.2: nothing sent when unpicked.
    let mut parts = Vec::new();
    if let Some(d) = date {
        parts.push(format!("date={}", d.format("%Y-%m-%d")));
    }
    if let Some(u) = user_id {
        parts.push(format!("user_id={u}"));
    }
    if parts.is_empty() {
        "/workday".to_string()
    } else {
        format!("/workday?{}", parts.join("&"))
    }
}

/// What the Time page says in place of the clock when the
/// server answers 404 for the day, which is the timesheets module being
/// off for the tenant (a `personal` tenant starts with it off, an
/// `org` with it on; migration 120 backfilled the same rule). Named, so a
/// reader can ask for the right thing; there is no module page in this
/// client yet, so it does not promise a link it cannot make.
// SPEC-9.50.6: exact modules-off notice text.
pub(crate) const MODULES_OFF_NOTICE: &str = "Clocking in and out needs the Timesheets module, which is off for this organisation. An administrator can turn it on; time entries are unaffected.";

/// The strip on the Time page: clock in and out, breaks when the tenant
/// tracks them, the day's segments, the per-item breakdown and the gap.
// SPEC-9.50.1: mounted by the Time page; has no route of its own.
/// The name shown for a viewed day whose owner is not in the roster.
/// The id rides in the tooltip.
const UNKNOWN_PERSON: &str = "an unknown person";

#[component]
pub fn WorkDayStrip() -> Element {
    let auth = crate::hooks::use_auth();
    let is_admin = auth
        .read()
        .user
        .as_ref()
        .is_some_and(|u| u.role.can_manage_users());
    let mut picked_date = use_signal(|| None::<NaiveDate>);
    let mut picked_user = use_signal(|| None::<uuid::Uuid>);
    let mut busy = use_signal(|| false);
    let mut action_error = use_signal(String::new);
    let mut show_date_picker = use_signal(|| false);
    // Two ticks, on purpose. `refetch_tick` restarts the resource, which is
    // what picks up time logged elsewhere and re-anchors the elapsed figures
    // on a fresh server value. `clock_tick` only re-renders, so the displayed
    // minute rolls over promptly without a request behind it: before
    // this, the only tick was the refetch, so the timer cost a full
    // `GET /workday` per minute and still sat stale for up to sixty seconds.
    let mut refetch_tick = use_signal(|| 0u32);
    let mut clock_tick = use_signal(|| 0u32);
    // The last day this client actually received. Rendered while the next
    // load is in flight so a refetch does not blank the card; see the module
    // docs. Keyed on `(tenant_generation, picked_user, picked_date)` so a
    // switch of whose day (or which tenant's day) is being read falls back to
    // the first-load silent state instead of flashing the previous selection's
    // segments under the new label.
    let mut last_day = use_signal(|| None::<(LastDayKey, Box<RemoteWorkDay>, DateTime<Utc>)>);
    // Which segment's correction form is open, and what is typed
    // in it. One at a time: two open forms on a strip this size is a way to
    // save the wrong one.
    let mut correcting = use_signal(|| None::<uuid::Uuid>);
    // The segment a Remove is asking about. Removing a clock entry is a
    // destructive action on attendance data, so it confirms first
    // (docs/destructive-actions.md); the DELETE fires from the dialog.
    let mut removing = use_signal(|| None::<uuid::Uuid>);
    let mut edit_start = use_signal(String::new);
    let mut edit_end = use_signal(String::new);
    let can_mutate = crate::hooks::use_can_mutate();
    // Block clock in/out, break, and correction controls for a ReadOnly caller.
    let can_write = crate::hooks::use_auth().read().can_write();
    // Resolve once for the whole strip, not once per segment chip.
    let tz = crate::utils::datetime::user_timezone();
    let pref = crate::utils::datetime::user_format_pref();

    // Loads the flags when they are missing or stale. Called here, at the top
    // level, because it is a hook; the resource below reads the cache.
    // SPEC-9.50.12: hook called once here, at the top level.
    crate::hooks::modules::use_module_flags();

    // SPEC-9.53.14: the picked date and user feed the day request.
    let date_for_resource = picked_date();
    let user_for_resource = picked_user();
    let mut day_resource = use_resource(move || async move {
        // SPEC-9.51.3: these reads are the restart dependencies of the load.
        let _gen = crate::hooks::fetch::active_tenant_generation();
        let _reachable = crate::hooks::use_server_reachable();
        let _tick = refetch_tick();
        // Read inside this closure, not captured from the
        // component body, so a flags change restarts this resource on its
        // own account instead of waiting for the tenant, connectivity or
        // tick dependency to happen to fire too. The plain read,
        // not the hook: a hook called from this future lands in the strip's
        // hook list outside render and panics the next render.
        // SPEC-9.50.11: plain accessor, never the hook, inside this future.
        // SPEC-9.6.16: read here, inside the resource's own closure, not via
        // the reactive hook, to keep hook ordering stable across renders.
        let module_flags = crate::hooks::modules::module_flags();
        let skip_workday_request = should_skip_workday(module_flags.as_ref());
        // SPEC-9.7.12: GET /workday, optionally parameterized by date and viewed user.
        let path = day_query(date_for_resource, user_for_resource);
        if skip_workday_request {
            return Some(DayLoad::ModulesOff);
        }
        // SPEC-9.8.1: no-ops on a build without the `app` feature.
        #[cfg(feature = "app")]
        {
            // SPEC-9.50.2: GET /workday, stamped with the receive instant.
            match crate::hooks::fetch::api::get_authed_typed::<RemoteWorkDay>(&path).await {
                // Stamped here rather than at render: this is the instant the
                // server's figures were true, and every elapsed value on the
                // card counts from it.
                Ok(day) => Some(DayLoad::Day(Box::new(day), Utc::now())),
                // SPEC-9.50.5: 404 is the module gate, not a failure.
                Err(e) if e.status_code() == Some(404) => Some(DayLoad::ModulesOff),
                // SPEC-9.50.7: any other error is logged and shows the retry banner.
                // SPEC-9.5.15: logs a warning; the resulting None resolves to
                // the "Could not load today's clock." banner, distinct from
                // the module-off notice above.
                Err(e) => {
                    tracing::warn!("work day load failed: {e}");
                    None
                }
            }
        }
        #[cfg(not(feature = "app"))]
        {
            // SPEC-9.50.10: no request without the app feature.
            let _ = path;
            Some(DayLoad::ModulesOff)
        }
    });
    // SPEC-9.51.4: refetch every 60 seconds.
    // SPEC-9.6.14: restarts the day fetch every 60 seconds.
    use_future(move || async move {
        loop {
            crate::platform::timer::sleep_ms(60_000).await;
            refetch_tick.with_mut(|t| *t = t.wrapping_add(1));
        }
    });
    // Ten seconds, not one: the card shows whole minutes (`fmt_duration`
    // follows the user's duration preference and neither shape has seconds),
    // so this only has to be short enough that the minute turns over without
    // a visible lag. A one-second tick would re-render sixty times for one
    // changed digit.
    // SPEC-9.51.5: re-render every 10 seconds, no request.
    // SPEC-9.6.14: only forces a re-render every 10 seconds, with no fetch.
    use_future(move || async move {
        loop {
            crate::platform::timer::sleep_ms(10_000).await;
            clock_tick.with_mut(|t| *t = t.wrapping_add(1));
        }
    });
    // The tenant's correction policy, fetched once. It decides
    // whether to DRAW the controls; the server decides whether to allow the
    // request. An unreadable settings list reads as the server's default,
    // which is what an older server without the setting also gives.
    let policy_resource = use_resource(move || async move {
        let _gen = crate::hooks::fetch::active_tenant_generation();
        #[cfg(feature = "app")]
        {
            // SPEC-9.58.1: failure is logged and falls back to the default policy.
            // SPEC-9.7.12: the segment-edit policy comes from the settings endpoint.
            crate::hooks::fetch::api::get_all_authed::<
                crate::pages::settings_timesheet_editing::TenantSetting,
            >("/settings")
            .await
            .map(|rows| crate::pages::settings_timesheet_editing::policy_in(&rows).to_string())
            // SPEC-9.5.16: falls back silently to the default policy.
            .unwrap_or_else(|e| {
                tracing::warn!("segment editing policy load failed: {e}");
                crate::pages::settings_timesheet_editing::DEFAULT_POLICY.to_string()
            })
        }
        #[cfg(not(feature = "app"))]
        {
            crate::pages::settings_timesheet_editing::DEFAULT_POLICY.to_string()
        }
    });

    // Shared roster cache, not a per-page fetch.
    // SPEC-9.7.13: the Viewing picker's list comes from this shared cache.
    let users_resource = crate::hooks::use_user_roster(is_admin);

    let snap = day_resource.read_unchecked().clone();
    // Hold the day the last load produced. A resource that has
    // been restarted reads `None` again, so without this the card vanished
    // and the page jumped every time the refetch tick fired.
    let current_key: LastDayKey = (
        crate::hooks::fetch::active_tenant_generation(),
        user_for_resource,
        date_for_resource,
    );
    // SPEC-9.51.9: replace the held day only on a difference.
    // SPEC-9.51.10: only a received day is held, never a failure.
    if let Some(Some(DayLoad::Day(fresh, at))) = &snap {
        let incoming = Some((current_key, fresh.clone(), *at));
        if last_day.peek().as_ref().map(|(k, d, a)| (k, d, a))
            != incoming.as_ref().map(|(k, d, a)| (k, d, a))
        {
            last_day.set(incoming);
        }
    }
    let (day, fetched_at) = match snap {
        // Loading. A placeholder here would move the page twice on every load
        // for a strip that is usually small, so the FIRST load stays silent;
        // a later one re-renders what it already had. Only
        // reuse the held day when its key matches the current viewing
        // context; a user or tenant switch has to re-render as the first-load
        // silent state, not flash the previous selection.
        // SPEC-9.51.7: reuse the held day while a reload is in flight.
        // SPEC-9.51.8: only on a key match; SPEC-9.50.9: else first load is silent.
        // SPEC-9.1.26: only the first, still-loading fetch renders nothing;
        // a later refetch keeps showing the last loaded day.
        None => match last_day() {
            Some((key, prev, at)) if key == current_key => (*prev, at),
            _ => return rsx! {},
        },
        // The two states this used to hide. Both hid the clock
        // with nothing on the page to say why, and the nav's Timesheets
        // entries do not follow the module flag, so the reader had every
        // reason to expect a clock and no way to learn where it went.
        // SPEC-9.50.7: error banner with Retry.
        // SPEC-9.50.8: Retry restarts the load, no page reload.
        Some(None) => {
            return rsx! {
                div { class: "mb-6 flex items-center justify-between gap-3 rounded-lg border border-line bg-surface px-4 py-3",
                    ErrorBanner { class: "flex-1", "Could not load today's clock." }
                    Button {
                        variant: ButtonVariant::Secondary,
                        onclick: move |_| day_resource.restart(),
                        "Retry"
                    }
                }
            }
        }
        // SPEC-9.50.6: modules-off shows only the notice.
        Some(Some(DayLoad::ModulesOff)) => {
            return rsx! {
                p { class: "mb-6 text-sm text-subtle", "{MODULES_OFF_NOTICE}" }
            }
        }
        Some(Some(DayLoad::Day(day, at))) => (*day, at),
    };

    // SPEC-9.7.12: clock-in, clock-out, break-start, and break-end each post
    // to their own dedicated endpoint via this shared closure.
    let mut post = move |path: &'static str, body: serde_json::Value, verb: &'static str| {
        // SPEC-9.54.4: ignored while another action is in flight.
        // SPEC-9.6.13: no-ops if a mutation from this strip is already in flight.
        if *busy.read() {
            return;
        }
        busy.set(true);
        action_error.set(String::new());
        spawn(async move {
            #[cfg(feature = "app")]
            {
                match crate::hooks::fetch::api::post_authed_typed::<serde_json::Value, _>(
                    path, &body,
                )
                .await
                {
                    // SPEC-9.51.6: success reloads; SPEC-9.54.8: no optimistic update.
                    Ok(_) => day_resource.restart(),
                    // SPEC-9.54.5: failure shows "Could not <verb>: <message>".
                    Err(e) => action_error.set(format!("Could not {verb}: {}", e.user_message())),
                }
            }
            #[cfg(not(feature = "app"))]
            {
                let _ = (path, &body, verb);
            }
            // SPEC-9.54.7: cleared on success and on failure.
            busy.set(false);
        });
    };
    // The correction mutators. Same non-optimistic shape as
    // `post` above and for a stronger reason - this is attendance data, so a
    // failed correction must not leave a corrected time on the screen. The
    // server's own refusal is surfaced verbatim: each of the 400/403/409
    // messages names what is wrong, and re-wording them here would drift from
    // what the server actually enforces.
    let mut put_segment = move |id: uuid::Uuid, body: serde_json::Value| {
        // SPEC-9.59.9: ignored while another action is in flight.
        // SPEC-9.6.13: no-ops if a mutation from this strip is already in flight.
        if *busy.read() {
            return;
        }
        busy.set(true);
        action_error.set(String::new());
        spawn(async move {
            #[cfg(feature = "app")]
            {
                // SPEC-9.7.12: segment-update against its own dedicated endpoint.
                let path = format!("/workday/segments/{id}");
                match crate::hooks::fetch::api::put_authed::<serde_json::Value, _>(&path, &body)
                    .await
                {
                    // SPEC-9.59.7: success reloads; failure shows the server text unprefixed.
                    Ok(_) => day_resource.restart(),
                    Err(e) => action_error.set(e),
                }
            }
            #[cfg(not(feature = "app"))]
            {
                let _ = (id, &body);
            }
            busy.set(false);
        });
    };
    let mut delete_segment = move |id: uuid::Uuid| {
        // SPEC-9.6.13: no-ops if a mutation from this strip is already in flight.
        if *busy.read() {
            return;
        }
        busy.set(true);
        action_error.set(String::new());
        spawn(async move {
            #[cfg(feature = "app")]
            {
                // SPEC-9.7.12: segment-delete against its own dedicated endpoint.
                let path = format!("/workday/segments/{id}");
                // SPEC-9.60.3: DELETE then reload; SPEC-9.60.4: failure text unprefixed.
                // The confirmation closes only once the delete
                // has succeeded; a refusal stays in the dialog, which shows
                // `action_error` and the busy state while this runs.
                match crate::hooks::fetch::api::delete_authed(&path).await {
                    Ok(()) => {
                        removing.set(None);
                        day_resource.restart();
                    }
                    Err(e) => {
                        tracing::warn!("removing work-day segment {id} failed: {e}");
                        action_error.set(e);
                    }
                }
            }
            #[cfg(not(feature = "app"))]
            {
                let _ = id;
            }
            busy.set(false);
        });
    };
    // SPEC-9.54.1: the clock-in body carries the picked date, else is empty.
    let clock_in_body = match picked_date() {
        Some(d) => serde_json::json!({ "date": d.format("%Y-%m-%d").to_string() }),
        None => serde_json::json!({}),
    };
    let viewing_someone_else = picked_user().is_some();
    let state = ClockState::read(day.is_clocked_in, day.on_break);

    // Re-render on the clock tick, and read `now` once for every figure below
    // so they cannot disagree with each other by a tick.
    let _ = clock_tick();
    // SPEC-9.6.15: one "now" reading for clocked/break/session minutes below.
    let now = Utc::now();
    let open_segment = day.segments.iter().find(|s| s.ended_at.is_none());
    // Only a running clock accrues. Nothing here counts up for a day that is
    // closed, or for another user's day being read.
    // SPEC-9.52.7: accrue only when running on one's own day.
    let accruing = state.is_running() && !viewing_someone_else;
    // SPEC-9.52.8: session figure from the open segment.
    let session_minutes = open_segment.map(|s| {
        if accruing {
            live_minutes(s.minutes, fetched_at, now)
        } else {
            s.minutes
        }
    });
    // SPEC-9.52.9: clocked is live only In; break is live only OnBreak.
    let clocked_live = if accruing && state == ClockState::In {
        live_minutes(day.clocked_minutes, fetched_at, now)
    } else {
        day.clocked_minutes
    };
    let break_live = if accruing && state == ClockState::OnBreak {
        live_minutes(day.break_minutes, fetched_at, now)
    } else {
        day.break_minutes
    };
    // The gap follows the clocked figure, or it contradicts the number
    // printed beside it the moment the clock moves.
    // SPEC-9.56.4: computed here, not the server's unlogged_minutes.
    let unlogged_live = clocked_live - day.logged_minutes;
    let started_label = open_segment
        .and_then(|s| s.started_at)
        .map(|dt| clock_time(dt, pref.as_deref(), tz))
        .unwrap_or_default();
    // SPEC-9.55.1: threshold on the live session figure; SPEC-9.55.3: only while accruing.
    let stale = accruing && session_minutes.is_some_and(|m| m >= STALE_AFTER_HOURS * 60);
    let day_note = other_day_note(
        &day.date,
        day.date_source.as_deref(),
        crate::utils::datetime::user_today(),
        state.is_running(),
    );

    // SPEC-9.53.12: the date input shows the picked date, else the shown day.
    let date_value = picked_date()
        .map(|d| d.format("%Y-%m-%d").to_string())
        .unwrap_or_else(|| day.date.clone());
    let date_pretty = NaiveDate::parse_from_str(&date_value, "%Y-%m-%d")
        .map(|d| d.format("%A, %-d %b").to_string())
        .unwrap_or_else(|_| date_value.clone());
    let users = users_resource.read_unchecked().clone().unwrap_or_default();
    // An empty `viewing_name` renders as "'s day" with no trace of
    // who the day belongs to. Log the substitution through the shared helper
    // when the picked id did not resolve against the roster.
    let viewing_name = match picked_user() {
        Some(id) => {
            let resolved = users
                .iter()
                .find(|u| u.id == id)
                .and_then(|u| u.display_name());
            match resolved {
                Some(name) => (name, None),
                // A visible placeholder carrying the id, not an
                // empty name ("this is 's day").
                None => {
                    // SPEC-9.53.10: the unresolved id is logged.
                    let tooltip = crate::utils::unresolved(
                        "work_day.viewing_user",
                        "user",
                        Some(id),
                        UNKNOWN_PERSON,
                    );
                    (UNKNOWN_PERSON.to_string(), Some(tooltip))
                }
            }
        }
        None => (String::new(), None),
    };
    // SPEC-9.54.6: mutating buttons are disabled while the server is unreachable.
    let (viewing_name, viewing_name_title) = viewing_name;
    let disabled_title =
        (!can_mutate).then(|| "Can't change the day while the server is unreachable".to_string());

    // May this caller correct THIS day's segments? Every segment
    // on a day belongs to one person, so the answer is per day and not per
    // segment. A day whose owner the server did not name offers nothing
    // rather than guessing that it is the caller's own.
    // SPEC-9.58.2: default policy until loaded.
    let policy = policy_resource
        .read_unchecked()
        .clone()
        .unwrap_or_else(|| crate::pages::settings_timesheet_editing::DEFAULT_POLICY.to_string());
    let caller = auth.read().user.as_ref().map(|u| (u.id, u.role));
    // SPEC-9.58.7: this only decides drawing; the server's refusal is shown as is.
    // SPEC-9.58.6: no signed-in caller or no day owner offers no controls.
    let can_correct = match (caller, day.user_id) {
        (Some((caller_id, role)), Some(owner)) => segment_edit_allowed(
            &policy,
            caller_id,
            role.is_admin(),
            role.can_manage_users(),
            owner,
        ),
        _ => false,
    };
    let zone = crate::utils::datetime::user_timezone();
    let segment_day = NaiveDate::parse_from_str(&day.date, "%Y-%m-%d").ok();

    rsx! {
        Card { class: "mb-6",
            title: "Work day".to_string(),
            div { class: "space-y-4",
                // (Admin only) whose day is being read. The
                // card's name moved to `title`, so this row holds the picker alone
                // and its former flex spacer went with the heading. The picker
                // is labelled and out of the action row, where it read as a
                // mode selector for the clock, which it never was.
                div { class: "flex flex-wrap items-center gap-3",
                    // SPEC-9.53.5: admin-only picker; SPEC-9.53.8: never for others.
                    // SPEC-9.1.28: Viewing selector, defaulting to "My day",
                    // rendered only when the admin's roster is non-empty.
                    if is_admin && !users.is_empty() {
                        label { class: "flex items-center gap-2 text-sm text-muted",
                            "Viewing"
                            select {
                                class: "rounded-md border border-line bg-surface px-2 py-1 text-sm text-content",
                                // SPEC-9.53.6: an unparsable value clears the pick.
                                onchange: move |e: FormEvent| {
                                    picked_user.set(uuid::Uuid::parse_str(&e.value()).ok());
                                },
                                option { value: "", selected: picked_user().is_none(), "My day" }
                                for u in users.iter() {
                                    option {
                                        value: "{u.id}",
                                        selected: picked_user() == Some(u.id),
                                        "{u.display_name().unwrap_or_default()}"
                                    }
                                }
                            }
                        }
                    }
                    // The picker above also carries the "My day"
                    // reset. If the roster resolves empty (transient failure
                    // or a race) while an admin already has `picked_user` set,
                    // the whole `<select>` goes away and there is no way back
                    // to one's own day. Keep a reset affordance reachable in
                    // that case, independent of roster state.
                    // SPEC-9.53.7: reset stays reachable when the roster is empty.
                    if is_admin && picked_user().is_some() && users.is_empty() {
                        Button {
                            variant: ButtonVariant::Secondary,
                            onclick: move |_| picked_user.set(None),
                            "Back to my day"
                        }
                    }
                }

                // SPEC-9.53.9: read-only notice; the action controls below are hidden.
                if viewing_someone_else {
                    p { class: "text-sm text-muted",
                        "Read-only: this is "
                        span { title: viewing_name_title.clone().unwrap_or_default(), "{viewing_name}" }
                        "'s day. Clocking in and out acts on your own."
                    }
                }

                // SPEC-9.53.1: the day note.
                if let Some(note) = day_note.clone() {
                    p { class: "text-sm text-muted", "{note}" }
                }

                if !action_error.read().is_empty() {
                    ErrorBanner { "{action_error.read()}" }
                }

                // The card's actual job. Announced on state change only: the
                // elapsed value below updates silently, because a live region
                // that re-read the timer every minute would be unusable.
                div {
                    // SPEC-9.62.3: state shown by words and structure, not colour alone.
                    class: "rounded-lg p-4 {state.container_class()}",
                    // SPEC-9.62.1: polite live region holding the state label.
                    div {
                        class: "sr-only",
                        role: "status",
                        "aria-live": "polite",
                        "{state.label()}"
                    }
                    // SPEC-9.52.12: running card layout; the else branch is the clocked-out card.
                    if state.is_running() {
                        div { class: "flex flex-wrap items-center justify-between gap-4",
                            div { class: "flex items-start gap-3",
                                ClockIcon {
                                    size: IconSize::Medium,
                                    class: "mt-1 text-content".to_string(),
                                }
                                div {
                                    p { class: "text-sm font-medium text-content", "{state.label()}" }
                                    // The elapsed figure. Deliberately not in
                                    // a live region; see the div above.
                                    p {
                                        class: "text-3xl font-semibold tabular-nums text-content",
                                        // SPEC-9.62.2: the timer is not announced.
                                        "aria-live": "off",
                                        if let Some(m) = session_minutes {
                                            "{fmt_duration(m)}"
                                        }
                                    }
                                    // SPEC-9.52.10: no "since" line without a start.
                                    if !started_label.is_empty() {
                                        p { class: "text-sm text-muted", "since {started_label}" }
                                    }
                                }
                            }
                            // SPEC-9.1.27: Clock out and, when break tracking
                            // is on, Start/End break; never while viewing
                            // another user's day.
                            if !viewing_someone_else {
                                div { class: "flex flex-wrap gap-2",
                                    // SPEC-9.54.3: break buttons only when the tenant tracks breaks.
                                    if day.track_breaks {
                                        if day.on_break {
                                            Button {
                                                variant: ButtonVariant::Secondary,
                                                loading: *busy.read(),
                                                disabled: !can_mutate || !can_write,
                                                title: disabled_title.clone(),
                                                onclick: move |_| post("/workday/break/end", serde_json::json!({}), "end the break"),
                                                "End break"
                                            }
                                        } else {
                                            Button {
                                                variant: ButtonVariant::Secondary,
                                                loading: *busy.read(),
                                                disabled: !can_mutate || !can_write,
                                                title: disabled_title.clone(),
                                                onclick: move |_| post("/workday/break/start", serde_json::json!({}), "start a break"),
                                                "Start break"
                                            }
                                        }
                                    }
                                    // Match the Medium cadence of the adjacent Start/End-break buttons
                                    // instead of carrying the solo `Large` the clock-in state uses when no
                                    // break controls sit beside it.
                                    // SPEC-9.54.2: clock out.
                                    Button {
                                        variant: ButtonVariant::Danger,
                                        loading: *busy.read(),
                                        disabled: !can_mutate || !can_write,
                                        title: disabled_title.clone(),
                                        onclick: move |_| post("/workday/clock-out", serde_json::json!({}), "clock out"),
                                        "Clock out"
                                    }
                                }
                            }
                        }
                        // SPEC-9.55.1: forgotten clock-out warning.
                        if stale {
                            div { class: "mt-3 flex items-start gap-2 rounded-md border border-line-strong bg-surface px-3 py-2",
                                ExclamationIcon {
                                    size: IconSize::Small,
                                    class: "mt-0.5 shrink-0 text-content".to_string(),
                                }
                                p { class: "text-sm text-content",
                                    "This clock has been running for over {STALE_AFTER_HOURS} hours. If you forgot to clock out, clocking out now records the time up to this moment."
                                }
                            }
                        }
                    } else {
                        div { class: "flex flex-wrap items-center justify-between gap-4",
                            div {
                                p { class: "text-sm font-medium text-content", "{state.label()}" }
                                p { class: "text-lg text-content", "{date_pretty}" }
                            }
                            // SPEC-9.1.27: Clock in while out; never while
                            // viewing another user's day.
                            if !viewing_someone_else {
                                // SPEC-9.54.1: clock in, with the picked date when set.
                                Button {
                                    variant: ButtonVariant::Primary,
                                    size: ButtonSize::Large,
                                    loading: *busy.read(),
                                    disabled: !can_mutate || !can_write,
                                    title: disabled_title.clone(),
                                    onclick: {
                                        let body = clock_in_body.clone();
                                        move |_| post("/workday/clock-in", body.clone(), "clock in")
                                    },
                                    "Clock in"
                                }
                            }
                        }
                        // Backdating is the rare case, so it asks rather than
                        // occupying the widest control on the card.
                        if !viewing_someone_else {
                            div { class: "mt-3",
                                // SPEC-9.53.11: backdating is revealed on request.
                                if *show_date_picker.read() {
                                    label { class: "flex flex-wrap items-center gap-2 text-sm text-muted",
                                        "Clock in for"
                                        input {
                                            r#type: "date",
                                            class: "rounded-md border border-line bg-surface px-2 py-1 text-sm text-content",
                                            value: "{date_value}",
                                            // SPEC-9.53.12: an unparsable value clears the pick.
                                            oninput: move |e: FormEvent| {
                                                picked_date.set(NaiveDate::parse_from_str(&e.value(), "%Y-%m-%d").ok());
                                            },
                                        }
                                        Button {
                                            variant: ButtonVariant::Ghost,
                                            size: ButtonSize::Small,
                                            // SPEC-9.53.13: back to the server's today.
                                            onclick: move |_| {
                                                picked_date.set(None);
                                                show_date_picker.set(false);
                                            },
                                            "Back to today"
                                        }
                                    }
                                } else {
                                    Button {
                                        variant: ButtonVariant::Link,
                                        size: ButtonSize::Small,
                                        class: "px-0".to_string(),
                                        onclick: move |_| show_date_picker.set(true),
                                        "Log for another day"
                                    }
                                }
                            }
                        }
                    }
                }

                // The reconciliation: three facts, three slots. The gap is
                // the one that asks for something, so it is the one that
                // carries an action.
                // SPEC-9.56.1: three slots; SPEC-9.56.2: break line only when above 0.
                // SPEC-9.56.3: logged is the server figure; SPEC-9.56.8: shared duration format.
                div { class: "grid grid-cols-1 gap-3 sm:grid-cols-3",
                    div {
                        p { class: "text-xs uppercase tracking-wide text-subtle", "Clocked" }
                        p { class: "text-lg font-medium tabular-nums text-content", "{fmt_duration(clocked_live)}" }
                        if break_live > 0 {
                            p { class: "text-xs text-subtle", "plus {fmt_duration(break_live)} on breaks" }
                        }
                    }
                    div {
                        p { class: "text-xs uppercase tracking-wide text-subtle", "Logged to work" }
                        p { class: "text-lg font-medium tabular-nums text-content", "{fmt_duration(day.logged_minutes)}" }
                    }
                    div {
                        p { class: "text-xs uppercase tracking-wide text-subtle", "Unlogged" }
                        // SPEC-9.56.6: emphasis only for a positive gap.
                        p {
                            class: if unlogged_live > 0 { "text-lg font-medium tabular-nums text-content" } else { "text-lg font-medium tabular-nums text-muted" },
                            "{unlogged_label(unlogged_live)}"
                        }
                        // SPEC-9.56.7: the action link for a positive gap.
                        if unlogged_live > 0 && !viewing_someone_else {
                            Link {
                                to: Route::TimeEntryNew {},
                                class: "text-sm text-accent hover:opacity-90",
                                "Log this time"
                            }
                        }
                    }
                }

                // SPEC-9.57.1: server order, keyed by id; SPEC-9.57.5: break rows are muted.
                if !day.segments.is_empty() {
                    ul { class: "flex flex-col gap-2 text-xs",
                        for seg in day.segments.iter() {
                            li { key: "{seg.id}",
                                // SPEC-9.2.15: anything other than the literal "break" renders as work.
                                class: if seg.kind == "break" { "rounded-md border border-line px-2 py-1 text-muted" } else { "rounded-md border border-line bg-surface-2 px-2 py-1" },
                                div { class: "flex flex-wrap items-center gap-2",
                                    // SPEC-9.57.2: any kind other than break reads "Work".
                                    span { class: "font-medium", if seg.kind == "break" { "Break" } else { "Work" } }
                                    " "
                                    {segment_span_el(seg.started_at, seg.ended_at, pref.as_deref(), tz)}
                                    " "
                                    span { class: "text-muted", "({fmt_duration(seg.minutes)})" }
                                    // Offered only where the
                                    // tenant's policy and this caller's role
                                    // would let the request through. The
                                    // server still decides; this decides
                                    // whether to draw the control.
                                    // SPEC-9.58.8: Correct is drawn only when the policy allows.
                                    // SPEC-9.1.29: Correct offered only when
                                    // allowed and no other form is open.
                                    if can_correct && correcting() != Some(seg.id) {
                                        Button {
                                            variant: ButtonVariant::Link,
                                            size: ButtonSize::Small,
                                            class: "px-0".to_string(),
                                            disabled: !can_mutate || !can_write,
                                            title: disabled_title.clone(),
                                            onclick: {
                                                let id = seg.id;
                                                let started = seg.started_at;
                                                let ended = seg.ended_at;
                                                // SPEC-9.58.9: prefill in the viewer's zone; SPEC-9.58.10: one form open.
                                                move |_| {
                                                    edit_start.set(started.map(|t| utc_to_local_time(t, zone)).unwrap_or_default());
                                                    edit_end.set(ended.map(|t| utc_to_local_time(t, zone)).unwrap_or_default());
                                                    action_error.set(String::new());
                                                    correcting.set(Some(id));
                                                }
                                            },
                                            "Correct"
                                        }
                                    }
                                }
                                // SPEC-9.58.11: the correction form.
                                // SPEC-9.1.29: open form offers Save, Reopen
                                // (only when already closed), Remove, Cancel.
                                if can_correct && correcting() == Some(seg.id) {
                                    div { class: "mt-2 flex flex-wrap items-end gap-2",
                                        label { class: "flex flex-col gap-1",
                                            span { class: "text-muted", "Started" }
                                            input {
                                                r#type: "time",
                                                class: "rounded-md border border-line bg-surface px-2 py-1 text-content",
                                                value: "{edit_start}",
                                                oninput: move |e: FormEvent| edit_start.set(e.value()),
                                            }
                                        }
                                        // An open segment has no end to type;
                                        // it is ended by clocking out, and
                                        // showing an empty box here would
                                        // read as one that can be filled.
                                        if seg.ended_at.is_some() {
                                            label { class: "flex flex-col gap-1",
                                                span { class: "text-muted", "Ended" }
                                                input {
                                                    r#type: "time",
                                                    class: "rounded-md border border-line bg-surface px-2 py-1 text-content",
                                                    value: "{edit_end}",
                                                    oninput: move |e: FormEvent| edit_end.set(e.value()),
                                                }
                                            }
                                        }
                                        Button {
                                            variant: ButtonVariant::Primary,
                                            size: ButtonSize::Small,
                                            loading: *busy.read(),
                                            disabled: !can_mutate || !can_write,
                                            onclick: {
                                                let id = seg.id;
                                                let closed = seg.ended_at.is_some();
                                                // SPEC-9.59.4: PUT started_at, plus ended_at only for a closed segment.
                                                move |_| {
                                                    // SPEC-9.59.5: unreadable day date refuses the save.
                                                    // SPEC-9.5.17: an unparseable day date is reported
                                                    // and no request is sent.
                                                    let Some(date) = segment_day else {
                                                        action_error.set("This day's date could not be read, so a correction cannot be timed.".to_string());
                                                        return;
                                                    };
                                                    let mut body = serde_json::Map::new();
                                                    match local_time_to_utc(date, &edit_start.read(), zone) {
                                                        Some(at) => { body.insert("started_at".to_string(), serde_json::json!(at)); }
                                                        // SPEC-9.59.6: a start that does not convert is refused.
                                                        // SPEC-9.5.17: a typed time that does not exist
                                                        // in the viewer's zone is reported, not guessed.
                                                        None => {
                                                            action_error.set("That start time does not exist on this day in your time zone.".to_string());
                                                            return;
                                                        }
                                                    }
                                                    if closed {
                                                        match local_time_to_utc(date, &edit_end.read(), zone) {
                                                            Some(at) => { body.insert("ended_at".to_string(), serde_json::json!(at)); }
                                                            // SPEC-9.59.6: likewise an end that does not convert.
                                                            None => {
                                                                action_error.set("That end time does not exist on this day in your time zone.".to_string());
                                                                return;
                                                            }
                                                        }
                                                    }
                                                    // SPEC-9.59.7: the form closes as the request is sent.
                                                    // SPEC-9.9.7: cleared before the mutation fires.
                                                    correcting.set(None);
                                                    put_segment(id, serde_json::Value::Object(body));
                                                }
                                            },
                                            "Save"
                                        }
                                        // Reopen is its own button because on
                                        // the wire it is an explicit null,
                                        // and an empty field that means "undo
                                        // the clock-out" is not something
                                        // anyone discovers.
                                        if seg.ended_at.is_some() {
                                            Button {
                                                variant: ButtonVariant::Secondary,
                                                size: ButtonSize::Small,
                                                loading: *busy.read(),
                                                disabled: !can_mutate || !can_write,
                                                onclick: {
                                                    let id = seg.id;
                                                    // SPEC-9.59.8: an explicit null reopens the segment.
                                                    move |_| {
                                                        // SPEC-9.9.7: cleared before the mutation fires.
                                                        correcting.set(None);
                                                        // SPEC-9.2.17: explicit null, distinct from omitting the field.
                                                        put_segment(id, serde_json::json!({ "ended_at": serde_json::Value::Null }));
                                                    }
                                                },
                                                "Reopen"
                                            }
                                        }
                                        Button {
                                            variant: ButtonVariant::Danger,
                                            size: ButtonSize::Small,
                                            loading: *busy.read(),
                                            disabled: !can_mutate || !can_write,
                                            onclick: {
                                                let id = seg.id;
                                                // SPEC-9.60.1: opens the confirmation, sends nothing.
                                                move |_| removing.set(Some(id))
                                            },
                                            "Remove"
                                        }
                                        Button {
                                            variant: ButtonVariant::Ghost,
                                            size: ButtonSize::Small,
                                            // SPEC-9.58.12: Cancel sends no request.
                                            onclick: move |_| correcting.set(None),
                                            "Cancel"
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                // Named rather than generic: "Remove this clock entry?" beside
                // three chips does not say which. The span is what the person
                // is looking at on the chip they clicked.
                if let Some(id) = removing() {
                    {
                        // SPEC-9.60.2: the entry is named by kind and span.
                        let target = day.segments.iter().find(|s| s.id == id);
                        let label = target
                            .map(|s| {
                                format!(
                                    "{} {}",
                                    if s.kind == "break" { "break" } else { "work" },
                                    segment_span(s.started_at, s.ended_at, pref.as_deref(), tz)
                                )
                            })
                            .unwrap_or_else(|| "clock entry".to_string());
                        rsx! {
                            crate::components::ConfirmDialog {
                                open: true,
                                title: "Remove this clock entry".to_string(),
                                message: format!(
                                    "The {label} entry is removed from this day and the day's clocked total drops by its length. The removal is recorded. This cannot be undone; clocking in again starts a new entry."
                                ),
                                confirm_text: "Remove".to_string(),
                                cancel_text: "Cancel".to_string(),
                                destructive: true,
                                // SPEC-9.60.6: dialog shows the action error and busy state.
                                error: action_error.read().clone(),
                                loading: *busy.read(),
                                // SPEC-9.9.7: the correction form is cleared before the
                                // delete fires; the confirmation stays open, busy, until
                                // it settles. `delete_segment` no-ops while
                                // busy, so it cannot be sent twice.
                                onconfirm: move |_| {
                                    correcting.set(None);
                                    delete_segment(id);
                                },
                                // SPEC-9.60.5: cancel is ignored while a request is in flight.
                                oncancel: move |_| {
                                    if !*busy.read() {
                                        removing.set(None);
                                    }
                                },
                            }
                        }
                    }
                }
                // SPEC-9.61.1: breakdown only when something is logged.
                if day.logged_minutes > 0 {
                    // SPEC-9.61.5: one column, two from sm; labels truncate.
                    div { class: "grid grid-cols-1 gap-3 sm:grid-cols-2 text-sm",
                        div {
                            h3 { class: "font-medium text-content mb-1", "Tickets" }
                            // SPEC-9.61.2: "None" for no ticket lines, else linked rows.
                            if day.breakdown.tickets.is_empty() {
                                p { class: "text-subtle", "None" }
                            } else {
                                ul { class: "space-y-1",
                                    for t in day.breakdown.tickets.iter() {
                                        li { key: "{t.ticket_id}", class: "flex justify-between gap-2",
                                            Link {
                                                to: Route::TicketDetail { id: t.ticket_id.to_string() },
                                                class: "truncate text-accent hover:opacity-90",
                                                "{ticket_label(t)}"
                                            }
                                            span { class: "shrink-0", "{fmt_duration(t.minutes)}" }
                                        }
                                    }
                                }
                            }
                        }
                        div {
                            // SPEC-9.61.4: projects, then Administrative always, then unattached if above 0.
                            h3 { class: "font-medium text-content mb-1", "Projects and own time" }
                            ul { class: "space-y-1",
                                for p in day.breakdown.projects.iter() {
                                    li { key: "{p.project_id}", class: "flex justify-between gap-2",
                                        Link {
                                            to: Route::ProjectDetail { id: p.project_id.to_string() },
                                            class: "truncate text-accent hover:opacity-90",
                                            "{p.project_name.clone().unwrap_or_else(|| \"Project\".to_string())}"
                                        }
                                        span { class: "shrink-0", "{fmt_duration(p.minutes)}" }
                                    }
                                }
                                li { class: "flex justify-between gap-2",
                                    span { "Administrative" }
                                    span { "{fmt_duration(day.breakdown.administrative.minutes)}" }
                                }
                                if day.breakdown.unattached.minutes > 0 {
                                    li { class: "flex justify-between gap-2",
                                        span { "Unattached client work" }
                                        span { "{fmt_duration(day.breakdown.unattached.minutes)}" }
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

/// The clock face of an instant, in the viewer's own zone.
///
/// `format_user_datetime` renders against `users.timezone` (the same
/// preference the server dates a clock-in with), and only the time half is
/// wanted here: the day is named by the card itself.
// SPEC-9.52.11: only the time part of the user-formatted datetime.
fn clock_time(dt: DateTime<Utc>, pref: Option<&str>, tz: chrono_tz::Tz) -> String {
    let full = crate::utils::datetime::fmt_user_dt_in(dt, pref, tz, None);
    full.rsplit(' ').next().unwrap_or(&full).to_string()
}

/// "09:02 to 12:30", or "09:02 onward" while open, in the viewer's zone.
fn segment_span(
    started: Option<DateTime<Utc>>,
    ended: Option<DateTime<Utc>>,
    pref: Option<&str>,
    tz: chrono_tz::Tz,
) -> String {
    let clock = |dt| clock_time(dt, pref, tz);
    match (started, ended) {
        (Some(s), Some(e)) => format!("{} to {}", clock(s), clock(e)),
        (Some(s), None) => format!("{} onward", clock(s)),
        _ => String::new(),
    }
}

/// [`segment_span`] rendered as `time` elements with an ISO `datetime` on
/// each endpoint, for the segment list (N5).
// SPEC-9.57.3: closed "to", open "onward", RFC 3339 datetime attributes.
// SPEC-9.57.4: no start renders nothing.
fn segment_span_el(
    started: Option<DateTime<Utc>>,
    ended: Option<DateTime<Utc>>,
    pref: Option<&str>,
    tz: chrono_tz::Tz,
) -> Element {
    let clock = |dt| clock_time(dt, pref, tz);
    match (started, ended) {
        (Some(s), Some(e)) => rsx! {
            time { datetime: "{s.to_rfc3339()}", "{clock(s)}" }
            " to "
            time { datetime: "{e.to_rfc3339()}", "{clock(e)}" }
        },
        (Some(s), None) => rsx! {
            time { datetime: "{s.to_rfc3339()}", "{clock(s)}" }
            " onward"
        },
        _ => rsx! {},
    }
}

// SPEC-9.61.3: number and title, either, or "Ticket".
fn ticket_label(t: &RemoteTicketLine) -> String {
    match (t.ticket_number.as_deref(), t.ticket_title.as_deref()) {
        (Some(n), Some(title)) => format!("{n} {title}"),
        (Some(n), None) => n.to_string(),
        (None, Some(title)) => title.to_string(),
        (None, None) => "Ticket".to_string(),
    }
}

/// The removal message, the removal dialog's lifetime, and the
/// unresolved owner's name.
#[cfg(test)]
mod removal_and_owner_tests {
    fn code() -> String {
        let src = include_str!("work_day.rs");
        src[..src.find("mod removal_and_owner_tests").unwrap()].to_string()
    }

    fn flat() -> String {
        code().split_whitespace().collect::<Vec<_>>().join(" ")
    }

    #[test]
    fn the_removal_message_has_one_space_between_sentences() {
        let code = code();
        assert!(code.contains("drops by its length. The removal is recorded."));
        assert!(!code.contains("by its length.  "));
    }

    #[test]
    fn the_removal_dialog_stays_open_until_the_delete_settles() {
        let flat = flat();
        let confirm =
            flat.find("onconfirm: move |_| { correcting.set(None); delete_segment(id); },");
        assert!(
            confirm.is_some(),
            "the confirm no longer closes the dialog itself"
        );
        assert!(flat.contains("Ok(()) => { removing.set(None); day_resource.restart(); }"));
        assert!(flat.contains("removing work-day segment {id} failed: {e}"));
    }

    #[test]
    fn an_unresolved_owner_shows_a_placeholder_with_the_id() {
        let flat = flat();
        assert!(flat.contains("(UNKNOWN_PERSON.to_string(), Some(tooltip))"));
        assert!(flat.contains(
            "span { title: viewing_name_title.clone().unwrap_or_default(), \"{viewing_name}\" }"
        ));
        assert!(!flat.contains("Some(id), \"\"); String::new()"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The signed gap reads back as the server reports it, and the wording
    /// no longer says "accounted for" (it was jargon:
    /// it is an accounting word in a technician's sentence).
    #[test]
    fn the_unlogged_slot_reads_the_servers_number() {
        assert_eq!(unlogged_label(0), "All clocked time is logged");
        assert!(unlogged_label(30).ends_with("not yet logged"));
        assert!(unlogged_label(-135).ends_with("logged beyond the clock"));
        for n in [-135, 0, 30] {
            assert!(
                !unlogged_label(n).contains("accounted for"),
                "the jargon stays gone"
            );
        }
    }

    /// The elapsed figure is the SERVER's number plus wall time since this
    /// client received it, so a client clock that is wrong in absolute terms
    /// still shows the right elapsed. Only its rate is trusted.
    #[test]
    fn elapsed_is_anchored_on_what_the_server_said() {
        let at = DateTime::parse_from_rfc3339("2026-06-15T09:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        // Server said 40 minutes; 5 minutes of wall time have passed.
        assert_eq!(live_minutes(40, at, at + chrono::Duration::minutes(5)), 45);
        // Same instant as the fetch: exactly what the server said, never more.
        assert_eq!(live_minutes(40, at, at), 40);
        // A clock that jumped backwards must not shrink an elapsed figure.
        assert_eq!(live_minutes(40, at, at - chrono::Duration::hours(3)), 40);
    }

    /// The card names the day whenever it is not the reader's own today,
    /// which is the overnight case: `GET /workday` returns the OPEN segment's
    /// date, so a clock left running shows yesterday and must say so.
    #[test]
    fn a_day_that_is_not_today_says_which_day_it_is() {
        let today = NaiveDate::from_ymd_opt(2026, 6, 15).unwrap();
        assert_eq!(other_day_note("2026-06-15", None, today, true), None);
        assert_eq!(other_day_note("2026-06-15", None, today, false), None);
        let running = other_day_note("2026-06-14", None, today, true).expect("a note");
        assert!(running.starts_with("Still clocked in from"), "{running}");
        let closed = other_day_note("2026-06-14", None, today, false).expect("a note");
        assert!(closed.starts_with("Showing"), "{closed}");
        // A date the server did not send in the expected shape is not worth
        // a wrong sentence.
        assert_eq!(other_day_note("not-a-date", None, today, true), None);
    }

    /// When the server says it answered with today, the card does
    /// not second-guess it against its own clock. The case this exists for is
    /// the one where the two disagree: a client whose day has already rolled
    /// over (a skewed clock, or the minutes either side of midnight) must not
    /// label the server's today as another day.
    #[test]
    fn the_servers_today_is_believed_over_this_clients_clock() {
        let client_thinks = NaiveDate::from_ymd_opt(2026, 6, 16).expect("a date");
        // The server answered with the 15th and says that IS today.
        assert_eq!(
            other_day_note("2026-06-15", Some("today"), client_thinks, false),
            None,
            "no 'Showing Monday' on what the server calls today"
        );
        // Without the field the old comparison is the fallback, which is
        // exactly the case that mislabels it.
        assert!(other_day_note("2026-06-15", None, client_thinks, false).is_some());
    }

    /// The other two sources keep the wording the comparison always produced:
    /// the server choosing an open segment's day is the overnight clock, and a
    /// requested day that is not today is named as the day being shown.
    #[test]
    fn an_open_segment_or_a_requested_day_is_still_named() {
        let today = NaiveDate::from_ymd_opt(2026, 6, 16).expect("a date");
        let open = other_day_note("2026-06-15", Some("open_segment"), today, true)
            .expect("the overnight clock is named");
        assert!(open.starts_with("Still clocked in from"), "{open}");
        let asked = other_day_note("2026-06-15", Some("requested"), today, false)
            .expect("a picked day is named");
        assert!(asked.starts_with("Showing"), "{asked}");
        // A value this build has not heard of falls back to the comparison
        // rather than suppressing the note.
        assert!(other_day_note("2026-06-15", Some("something_new"), today, true).is_some());
    }

    /// The field decodes when present and is absent without breaking the day,
    /// because an older server does not send it.
    #[test]
    fn date_source_decodes_and_its_absence_is_harmless() {
        let with: RemoteWorkDay = serde_json::from_value(serde_json::json!({
            "date": "2026-06-15", "date_source": "open_segment"
        }))
        .expect("decodes");
        assert_eq!(with.date_source.as_deref(), Some("open_segment"));
        let without: RemoteWorkDay =
            serde_json::from_value(serde_json::json!({ "date": "2026-06-15" })).expect("decodes");
        assert_eq!(without.date_source, None);
    }

    /// The policy decides whether the control is drawn, and the
    /// three names are the server's. `off` refuses the owner too, which is
    /// the half a reader is most likely to assume is exempt.
    #[test]
    fn the_policy_decides_who_sees_a_correction_control() {
        let me = uuid::Uuid::new_v4();
        let someone_else = uuid::Uuid::new_v4();

        // off: nobody, including the person whose day it is.
        assert!(!segment_edit_allowed("off", me, false, false, me));
        assert!(!segment_edit_allowed("off", me, true, true, me));

        // owner_or_admin, the default: my own always, another's only as admin.
        assert!(segment_edit_allowed("owner_or_admin", me, false, false, me));
        assert!(!segment_edit_allowed(
            "owner_or_admin",
            me,
            false,
            true,
            someone_else
        ));
        assert!(segment_edit_allowed(
            "owner_or_admin",
            me,
            true,
            true,
            someone_else
        ));

        // owner_or_manager widens it to anyone who manages users.
        assert!(segment_edit_allowed(
            "owner_or_manager",
            me,
            false,
            true,
            someone_else
        ));
        assert!(!segment_edit_allowed(
            "owner_or_manager",
            me,
            false,
            false,
            someone_else
        ));
    }

    /// A policy this build does not know reads as the default, which is what
    /// the server does with one - not as `off`, which would hide a control
    /// the request would have been allowed to make.
    #[test]
    fn an_unknown_policy_reads_as_the_default_not_as_off() {
        let me = uuid::Uuid::new_v4();
        assert!(segment_edit_allowed("something_new", me, false, false, me));
        assert!(segment_edit_allowed("", me, false, false, me));
    }

    /// A typed `HH:MM` is a wall clock and the stored value is an instant, so
    /// the day and the USER's zone are what join them. The browser's zone is
    /// deliberately not used: the times shown beside the input are rendered
    /// in the profile zone, and a correction typed as "09:14" has to land on
    /// the "09:14" the person is reading.
    #[test]
    fn a_typed_time_is_read_in_the_users_own_zone() {
        let date = NaiveDate::from_ymd_opt(2026, 6, 15).expect("a date");
        let ny: chrono_tz::Tz = "America/New_York".parse().expect("a zone");
        let at = local_time_to_utc(date, "09:14", ny).expect("a real time");
        // 09:14 in New York in June is 13:14 UTC.
        assert_eq!(at.to_rfc3339(), "2026-06-15T13:14:00+00:00");
        // And it round-trips back to what the person typed.
        assert_eq!(utc_to_local_time(at, ny), "09:14");

        // A zone far from UTC lands on a different UTC day, which is the case
        // that would silently move a segment if the day were dropped.
        let auckland: chrono_tz::Tz = "Pacific/Auckland".parse().expect("a zone");
        let at = local_time_to_utc(date, "09:14", auckland).expect("a real time");
        assert_eq!(at.to_rfc3339(), "2026-06-14T21:14:00+00:00");
        assert_eq!(utc_to_local_time(at, auckland), "09:14");
    }

    /// A time that does not exist in the zone (the hour a spring-forward
    /// skips) is refused rather than silently resolved, so nobody stores a
    /// time they did not mean.
    #[test]
    fn a_time_that_does_not_exist_is_refused() {
        let ny: chrono_tz::Tz = "America/New_York".parse().expect("a zone");
        // 2026-03-08 02:30 does not happen in New York: the clock goes
        // 01:59:59 -> 03:00:00.
        let spring_forward = NaiveDate::from_ymd_opt(2026, 3, 8).expect("a date");
        assert_eq!(local_time_to_utc(spring_forward, "02:30", ny), None);
        // Garbage is refused the same way.
        let date = NaiveDate::from_ymd_opt(2026, 6, 15).expect("a date");
        assert_eq!(local_time_to_utc(date, "", ny), None);
        assert_eq!(local_time_to_utc(date, "25:00", ny), None);
        assert_eq!(local_time_to_utc(date, "9am", ny), None);
    }

    /// Sixteen hours is the threshold, and it is a whole number of hours in
    /// minutes: an off-by-sixty here either never fires or fires on every
    /// normal day.
    #[test]
    fn the_stale_threshold_is_sixteen_hours_of_minutes() {
        assert_eq!(STALE_AFTER_HOURS * 60, 960);
    }

    /// No date means the server's own today, never a date computed here.
    #[test]
    fn the_query_sends_only_what_was_picked() {
        assert_eq!(day_query(None, None), "/workday");
        let d = NaiveDate::from_ymd_opt(2026, 6, 15).unwrap();
        assert_eq!(day_query(Some(d), None), "/workday?date=2026-06-15");
        let u = uuid::Uuid::nil();
        assert_eq!(
            day_query(Some(d), Some(u)),
            format!("/workday?date=2026-06-15&user_id={u}")
        );
    }

    /// A break wins over clocked in; out is out. `is_clocked_in` is any open
    /// segment on the wire, so a break satisfies it too.
    #[test]
    fn the_state_follows_the_flags() {
        assert_eq!(ClockState::read(true, true), ClockState::OnBreak);
        assert_eq!(ClockState::read(true, false), ClockState::In);
        assert_eq!(ClockState::read(false, false), ClockState::Out);
        assert!(ClockState::In.is_running() && ClockState::OnBreak.is_running());
        assert!(!ClockState::Out.is_running());
    }

    /// The two running states must differ from each other and from the third
    /// by something that survives greyscale, because the accent may itself be
    /// red on this tenant and `Danger` is a hardcoded red: colour alone
    /// cannot carry this distinction.
    #[test]
    fn every_state_is_distinguishable_without_colour() {
        let states = [ClockState::Out, ClockState::In, ClockState::OnBreak];
        for (i, a) in states.iter().enumerate() {
            for b in states.iter().skip(i + 1) {
                assert_ne!(a.label(), b.label(), "the words differ");
                assert_ne!(
                    a.container_class(),
                    b.container_class(),
                    "the container differs, not only its colour"
                );
            }
        }
        // Border weight, not hue, is what carries it.
        assert!(ClockState::In.container_class().contains("border-2"));
        assert!(ClockState::OnBreak.container_class().contains("dashed"));
        assert!(!ClockState::Out.container_class().contains("border-2"));
    }

    /// No request goes out once the flags are loaded and say
    /// either gate module is off; an unknown state (`None`) still asks, so
    /// the 404 fallback below keeps covering it.
    #[test]
    fn the_request_is_skipped_only_once_both_gates_are_known_on() {
        assert!(
            !should_skip_workday(None),
            "unknown flags still ask, and a 404 maps to ModulesOff as today"
        );
        let both_on = crate::hooks::modules::ModuleFlags {
            generation: 1,
            enabled: vec!["timesheets".to_string(), "time_tracking".to_string()],
        };
        assert!(!should_skip_workday(Some(&both_on)));
        let timesheets_off = crate::hooks::modules::ModuleFlags {
            generation: 1,
            enabled: vec!["time_tracking".to_string()],
        };
        assert!(should_skip_workday(Some(&timesheets_off)));
        let time_tracking_off = crate::hooks::modules::ModuleFlags {
            generation: 1,
            enabled: vec!["timesheets".to_string()],
        };
        assert!(should_skip_workday(Some(&time_tracking_off)));
        let both_off = crate::hooks::modules::ModuleFlags {
            generation: 1,
            enabled: vec![],
        };
        assert!(should_skip_workday(Some(&both_off)));
    }

    /// The wire shape decodes with its nested breakdown, and a 404 is not a
    /// day: the module gate answers it for both modules.
    #[test]
    fn the_day_decodes_from_the_wire() {
        let day: RemoteWorkDay = serde_json::from_value(serde_json::json!({
            "user_id": uuid::Uuid::nil(), "date": "2026-06-15",
            "is_clocked_in": true, "on_break": false, "track_breaks": true,
            "segments": [{ "id": uuid::Uuid::nil(), "kind": "work",
                           "started_at": "2026-06-15T09:02:00Z", "ended_at": null, "minutes": 40 }],
            "clocked_minutes": 40, "break_minutes": 0, "logged_minutes": 30, "unlogged_minutes": 10,
            "breakdown": { "tickets": [{ "ticket_id": uuid::Uuid::nil(), "ticket_number": "T000123",
                                         "ticket_title": "Printer", "minutes": 30, "entry_count": 1 }],
                           "projects": [], "administrative": { "minutes": 0, "entry_count": 0 },
                           "unattached": { "minutes": 0, "entry_count": 0 } }
        }))
        .expect("decodes");
        assert!(day.is_clocked_in && day.track_breaks);
        assert_eq!(day.segments[0].kind, "work");
        assert_eq!(ticket_label(&day.breakdown.tickets[0]), "T000123 Printer");
        assert_eq!(day.unlogged_minutes, 10);
    }
}

/// The strip says why the clock is absent.
#[cfg(test)]
mod strip_says_why_tests {
    use super::MODULES_OFF_NOTICE;

    /// Only the loading state renders nothing; a failed load offers a retry
    /// and a 404 names the module, so "where is the clock in UI?" is
    /// answered on the page.
    #[test]
    fn a_failed_load_and_a_disabled_module_both_say_so() {
        let src = include_str!("work_day.rs");
        let head = &src[..src.find("mod strip_says_why_tests").expect("this module")];
        // The FIRST load stays silent when nothing
        // matches `last_day`. A restarted resource reads `None` again, so a
        // bare `None => rsx! {}` made the whole card disappear on every
        // refetch tick; the match arm above routes through `last_day()` and
        // falls through to `_ => return rsx! {},` when the cached day is
        // missing or its key does not match the current viewing context,
        // which is still the first-load silent state.
        assert!(
            head.contains("None => match last_day() {"),
            "a refetch re-renders the last day rather than blanking the card"
        );
        assert!(
            head.contains("_ => return rsx! {},"),
            "the FIRST load (no matching cached day) stays silent"
        );
        assert!(
            !head
                .contains("None | Some(None) | Some(Some(DayLoad::ModulesOff)) => return rsx! {},"),
            "the silent arm is gone"
        );
        assert!(head.contains("\"Could not load today's clock.\""));
        assert!(
            head.contains("onclick: move |_| day_resource.restart(),"),
            "a retry, not a reload"
        );
        assert!(head.contains("\"{MODULES_OFF_NOTICE}\""));
        assert!(
            MODULES_OFF_NOTICE.contains("Timesheets module"),
            "the module is named"
        );
        assert!(
            !MODULES_OFF_NOTICE.contains("Settings"),
            "no link is promised that the client cannot make"
        );
    }
}

/// `should_skip_workday`'s input must be read inside
/// `day_resource`'s own closure so Dioxus's dependency tracker attaches the
/// resource's own subscription to it, the same defect class once fixed
/// for `page`/`search`/`status` on the other list pages. This reproduces
/// that shape with a signal standing in for `MODULE_FLAGS` (a `GlobalSignal`
/// shared across the whole test binary is not safe to flip from one test)
/// and proves that resolving it from `None` to a value that flips
/// `should_skip_workday`'s answer, with nothing else touched, restarts the
/// resource on its own account rather than riding an unrelated re-render.
///
/// `tokio` is only a dev-dependency on non-wasm targets, so this module is
/// skipped on `check-web`'s wasm32 target rather than failing there for a
/// crate it cannot see.
// SPEC-9.8.2: wasm32 excluded because this relies on a dev-only async runtime.
#[cfg(all(test, not(target_arch = "wasm32")))]
mod reactive_dependency_tests {
    use super::should_skip_workday;
    use crate::hooks::modules::ModuleFlags;
    use dioxus::prelude::*;
    use dioxus::dioxus_vdom::NoOpMutations;
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::time::Duration;

    #[derive(Default)]
    struct RunCounter {
        component: usize,
        resource: usize,
    }

    #[tokio::test]
    async fn resolving_module_flags_alone_restarts_the_day_resource() {
        let counter = Rc::new(RefCell::new(RunCounter::default()));

        let mut dom = VirtualDom::new_with_props(
            |counter: Rc<RefCell<RunCounter>>| {
                counter.borrow_mut().component += 1;

                let mut module_flags = use_signal(|| None::<ModuleFlags>);

                let _resource = {
                    let counter = counter.clone();
                    use_resource(move || {
                        // Mirrors the fixed shape in `WorkDayStrip`: the
                        // read happens here, inside the resource's own
                        // closure, so resolving `module_flags` alone
                        // restarts this resource on its own account.
                        let _skip = should_skip_workday(module_flags.read().as_ref());
                        counter.borrow_mut().resource += 1;
                        async move {}
                    })
                };

                // Stands in for `refresh_module_flags()` landing some time
                // after the initial render, with nothing else on the page
                // prompting a re-render.
                use_future(move || async move {
                    module_flags.set(Some(ModuleFlags {
                        generation: 1,
                        enabled: vec!["time_tracking".to_string()],
                    }));
                });

                rsx! {}
            },
            counter.clone(),
        );

        dom.rebuild_in_place();
        // `wait_for_work` drives the resource's own restart-watching task to
        // completion as a side effect of polling it, but only returns once
        // new renderable mutations are pending; since none of this
        // harness's own scopes ever go dirty, it never resolves on its own,
        // so its completion is not the signal to wait for (mirrors dioxus's
        // own `effects_rerun_without_rerender` test).
        tokio::select! {
            _ = dom.wait_for_work() => {}
            _ = tokio::time::sleep(Duration::from_millis(500)) => {}
        };
        dom.render_immediate(&mut NoOpMutations);

        let final_counts = counter.borrow();
        assert_eq!(
            final_counts.component, 1,
            "the component itself must not have re-rendered"
        );
        assert_eq!(
            final_counts.resource, 2,
            "resolving module_flags alone, with nothing else re-rendering, must \
             restart the resource on its own account"
        );
    }
}

/// A hook called from the day resource's future registered itself
/// outside render, and the next render that reached that slot froze the app
/// on the Time page. A source scan, because the panic only shows once a real
/// load resolves.
#[cfg(test)]
mod hook_placement_tests {
    const SRC: &str = include_str!("work_day.rs");

    #[test]
    fn the_day_resource_reads_the_module_flags_without_calling_the_hook() {
        let body = SRC
            .split_once("let mut day_resource = use_resource(move || async move {")
            .map(|(_, after)| after)
            .and_then(|after| after.split_once("use_future(move || async move {"))
            .map(|(closure, _)| closure)
            .expect("WorkDayStrip builds its day resource");
        assert!(body.contains("crate::hooks::modules::module_flags()"));
        assert!(
            !body.contains("use_module_flags("),
            "a hook inside the resource future corrupts the hook order"
        );
    }
}

#[cfg(test)]
mod readonly_gate_tests {
    /// Every mutate control this strip gates on `can_mutate` must also gate
    /// on `can_write`, so a ReadOnly caller sees it disabled even while the
    /// server is reachable. Slices off this module's own source first,
    /// since it quotes the exact pattern it checks for.
    ///
    /// This stays a source check rather than a real render, unlike the
    /// render-based coverage added for contracts.rs, time.rs and bills.rs:
    /// every one of these 8 controls sits behind `day_resource` resolving to
    /// `Some(Some(DayLoad::Day(..)))` (the happy path of a real
    /// `GET /workday`), with no synchronous fallback. Until the first poll
    /// resolves, `WorkDayStrip` returns `rsx! {}`. This crate has no HTTP
    /// mock harness (`get_authed_typed` hits a real `reqwest`/`gloo-net`
    /// request through `ensure_fresh_access_token`), so a unit test cannot
    /// reach the "Day" state without a live server.
    fn code() -> String {
        let src = include_str!("work_day.rs");
        let end = src.find("mod readonly_gate_tests").unwrap();
        src[..end].split_whitespace().collect::<Vec<_>>().join(" ")
    }

    #[test]
    fn readonly_role_disables_every_target_control() {
        let code = code();
        assert_eq!(
            code.matches("let can_write = crate::hooks::use_auth().read().can_write();")
                .count(),
            1,
            "WorkDayStrip must read can_write"
        );
        assert_eq!(
            code.matches("disabled: !can_mutate || !can_write,").count(),
            8,
            "Clock in/out, Start/End break, Correct, Save, Reopen and Remove \
             must each combine can_mutate with can_write"
        );
    }
}
