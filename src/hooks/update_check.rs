//! Auto-reload when a new SPA build is deployed.
//!
//! The Mokosh SPA is a static WASM bundle served by Caddy. Once an open
//! tab has loaded the bundle, the user is pinned to that build forever
//! unless they hard-reload (Ctrl+Shift+R). When a fresh deploy lands,
//! they keep running the old code, miss bug fixes, and silently 401
//! against a renamed endpoint. This hook is the auto-update path.
//!
//! ## How it works
//!
//! 1. **Boot snapshot.** At mount, we capture the build hash baked
//!    into THIS bundle (`crate::utils::version::GIT_HASH`, baked by
//!    `build.rs` from the `APP_GIT_HASH` env). That is the build the
//!    user is currently running.
//!
//! 2. **Runtime probe.** `_mokosh_config.json` is generated per-container
//!    by `oci-build/entrypoint.sh` (the same field list as the
//!    `_mokosh_config.js` shim) and carries a `build_sha` field (the
//!    `GIT_SHA` env baked into the image at build time). The Caddyfile
//!    already serves it with `Cache-Control: no-cache`, so a fresh
//!    fetch always returns the deployed value.
//!
//! 3. **Detection loop.** Every `POLL_INTERVAL_SECS` (and immediately
//!    on `visibilitychange` to `visible`, so users coming back to a
//!    backgrounded tab probe right away), we re-check the live
//!    `build_sha`. The browser fetches the no-cache
//!    `_mokosh_config.json` for each check via the fetch API and reads
//!    the field straight out of the parsed JSON, no script evaluation
//!    involved.
//!
//! 4. **Reload at a safe boundary.** When the live build differs from
//!    the bundle's own hash, we trigger `location.reload()` on the
//!    NEXT `visibilitychange` to `hidden` (the user is switching away
//!    from the tab; they will not notice the reload). If the tab stays
//!    foregrounded for too long, we fall back to an immediate reload
//!    after `MAX_DEFERRED_SECS`, otherwise users on a single-tab setup
//!    would never auto-update.
//!
//! 5. **Tell the user.** Detection also flips the
//!    [`UPDATE_PENDING`] global, which drives the app-wide
//!    [`crate::components::UpdateAvailableBanner`]. Until the banner
//!    landed the detection was completely silent, so a stale tab's
//!    only feedback was per-page "Could not load X. Refresh the page
//!    to retry." errors that blamed the form for an app-wide
//!    condition.
//!
//! Skips the whole machinery when the compile-time `GIT_HASH` is empty
//! or `"unknown"` (dev builds), so `cargo run --features web` does not
//! reload itself out from under a developer iterating on the SPA.
//!
//! Inert on the desktop build, and deliberately so. The problem it
//! solves is a browser tab pinned to the bundle it loaded; a desktop
//! binary is not served a bundle and updates through its installer,
//! so `fetch_live_build_sha` reports nothing there and
//! `UPDATE_PENDING` never flips.

use dioxus::prelude::*;

/// How long to wait between background polls.
// SPEC-4.47.7: poll every 300 s.
const POLL_INTERVAL_SECS: u64 = 5 * 60;

/// Hard cap on how long we defer a reload after detecting a new build.
/// The intended path is "user switches tabs, we reload while hidden, no
/// disruption." This cap covers the always-on dashboard case so users
/// who never leave the tab still eventually pick up the new build.
// SPEC-4.47.9: the deferred-reload cap is 1800 s.
const MAX_DEFERRED_SECS: u64 = 30 * 60;

// Not wasm-gated: `build_sha_from_config` reads them and is tested natively.
const BUILD_SHA_FIELD: &str = "build_sha";
const CONFIG_JSON_PATH: &str = "/_mokosh_config.json";

/// App-wide "the bundle this tab is running is out of date" flag. Set
/// once a `build_sha` mismatch is confirmed, never cleared (a
/// confirmed-update signal stays confirmed; only a reload resolves it).
///
/// A `GlobalSignal` for the same reason
/// [`crate::hooks::fetch::SERVER_REACHABLE`] is one: it is written from
/// plain async fns that cannot reach a context-provided signal, and read
/// by [`crate::components::UpdateAvailableBanner`] mounted in `AppShell`,
/// so no props are threaded through the layout.
// SPEC-4.47.2: one-way flag, set on a confirmed mismatch and never cleared.
#[cfg(feature = "app")]
pub static UPDATE_PENDING: GlobalSignal<bool> = Signal::global(|| false);

/// "The fetch layer just saw a failure that looks like a version
/// skew; probe `_mokosh_config.json` now". Set by
/// [`note_possible_version_skew`], consumed by the probe resource in
/// [`use_update_check`], which clears it when the probe finishes.
///
/// Being a flag rather than a counter is what debounces the probe: while
/// one check is in flight the flag is already `true`, so a burst of
/// failing requests writes nothing and fans out into exactly one
/// `_mokosh_config.json` fetch.
// SPEC-4.47.14: a flag, not a counter, so a burst of failures yields one probe.
#[cfg(feature = "app")]
static SKEW_PROBE_REQUESTED: GlobalSignal<bool> = Signal::global(|| false);

// When the current `UPDATE_PENDING` was first observed, as a
// `performance.now()` second count. Drives the `MAX_DEFERRED_SECS` cap.
// A `thread_local` rather than a signal because nothing re-renders on
// it; WASM is single-threaded so a `Cell` is sufficient.
#[cfg(feature = "app")]
thread_local! {
    static DETECTED_AT_SECS: std::cell::Cell<Option<f64>> = const { std::cell::Cell::new(None) };
}

/// Whether an HTTP status is consistent with this tab running a bundle
/// older than the deployed one: a `404` (the new build renamed or
/// removed the endpoint the old bundle calls) or a `5xx` (the server
/// rejecting a request shaped by the old bundle).
///
/// Transport failures are deliberately NOT in this set: they mean the
/// server is unreachable, which is [`crate::hooks::fetch::SERVER_REACHABLE`]'s
/// job and already has its own banner. Probing a host we cannot reach
/// would only fail again.
pub(crate) fn is_version_skew_status(status: u16) -> bool {
    // SPEC-4.47.13: only 404 and 5xx look like a skewed bundle.
    status == 404 || (500..600).contains(&status)
}

/// Whether a build hash marks a dev build: empty or `"unknown"`. Such a
/// build has nothing meaningful to compare against, so the whole
/// machinery (auto-reload AND the update banner) stays off.
fn is_dev_sha(sha: &str) -> bool {
    // SPEC-4.47.1: empty or "unknown" marks a dev build.
    let sha = sha.trim();
    sha.is_empty() || sha == "unknown"
}

/// Compile-time build hash. When empty or `"unknown"` we treat the
/// build as a dev build and disable the auto-reload behaviour.
#[cfg(feature = "app")]
fn baseline_sha() -> Option<String> {
    // SPEC-4.47.1: a dev build has no baseline.
    let sha = crate::utils::version::GIT_HASH.trim();
    if is_dev_sha(sha) {
        None
    } else {
        Some(sha.to_string())
    }
}

/// Fetch `_mokosh_config.json` and read its `build_sha` field. Returns
/// the freshly-read value. The Caddyfile serves the file with
/// `Cache-Control: no-cache`, so the network request actually round-
/// trips; the SPA's compiled-in fetch never returns a stale value.
///
/// The served CSP (`oci-build/Caddyfile`) allows `WebAssembly.instantiate`
/// only (`script-src 'self' 'wasm-unsafe-eval'`), not `eval()`, so a prior
/// version of this probe that re-evaluated `_mokosh_config.js` as script
/// was silently blocked on every deployed image and `UPDATE_PENDING` never
/// flipped. Reading the same field set from the sibling
/// `_mokosh_config.json` (emitted by `oci-build/entrypoint.sh` from the
/// same field list as the JS shim) needs no `eval`.
#[cfg(all(feature = "app", target_arch = "wasm32"))]
async fn fetch_live_build_sha() -> Option<String> {
    use crate::platform::http::Request;

    // SPEC-4.47.3 / SPEC-4.47.4: fresh read of build_sha; each failure warns.
    // Best-effort, and it runs every POLL_INTERVAL_SECS: a `None` only means
    // this round found no newer build, which is also what a broken poll looks
    // like, so each failure names itself rather than going quiet.
    let resp = Request::get(CONFIG_JSON_PATH)
        .send()
        .await
        .inspect_err(|e| tracing::warn!("update check could not fetch {CONFIG_JSON_PATH}: {e}"))
        .ok()?;
    if !resp.ok() {
        tracing::warn!(
            "update check got {} from {CONFIG_JSON_PATH}, skipping this round",
            resp.status()
        );
        return None;
    }
    let cfg = resp
        .json::<serde_json::Value>()
        .await
        .inspect_err(|e| tracing::warn!("update check could not parse {CONFIG_JSON_PATH}: {e}"))
        .ok()?;
    // SPEC-4.47.3: a missing, non-string or empty field is "no live id" for the round.
    build_sha_from_config(&cfg)
}

/// The `build_sha` a parsed `_mokosh_config.json` carries.
///
/// A body without the field, with a non-string, or with an empty
/// string used to answer `None` silently, which reads exactly like
/// "no newer build" and so quietly disabled auto-update on a mis-built
/// deploy. Each now warns, naming the path and what was there, as the
/// other failure arms of `fetch_live_build_sha` do.
#[cfg_attr(not(all(feature = "app", target_arch = "wasm32")), allow(dead_code))]
fn build_sha_from_config(cfg: &serde_json::Value) -> Option<String> {
    match cfg.get(BUILD_SHA_FIELD) {
        Some(serde_json::Value::String(s)) if !s.is_empty() => Some(s.clone()),
        Some(serde_json::Value::String(_)) => {
            tracing::warn!("update check: {CONFIG_JSON_PATH} has an empty {BUILD_SHA_FIELD}; auto-update is off until it is set");
            None
        }
        Some(other) => {
            tracing::warn!("update check: {CONFIG_JSON_PATH} has a non-string {BUILD_SHA_FIELD} ({other}); auto-update is off until it is fixed");
            None
        }
        None => {
            tracing::warn!("update check: {CONFIG_JSON_PATH} has no {BUILD_SHA_FIELD}; auto-update is off until it is set");
            None
        }
    }
}

/// What a `visibilitychange` should do.
#[derive(Debug, PartialEq, Eq)]
enum VisibilityAction {
    /// A pending update reaches its reload boundary.
    Reload,
    /// Back in view with nothing pending: check the live build now, which is
    /// what the module doc promised and the listener never did, so a tab
    /// backgrounded across a deploy waited for the next 5-minute poll.
    Probe,
    Nothing,
}

#[cfg_attr(not(all(feature = "app", target_arch = "wasm32")), allow(dead_code))]
fn on_visibility_change(pending: bool, hidden: bool, cap_elapsed: bool) -> VisibilityAction {
    match (pending, hidden) {
        (true, true) => VisibilityAction::Reload,
        (true, false) if cap_elapsed => VisibilityAction::Reload,
        (true, false) => VisibilityAction::Nothing,
        (false, false) => VisibilityAction::Probe,
        (false, true) => VisibilityAction::Nothing,
    }
}

/// There is nothing to detect on the desktop. The whole mechanism
/// exists because an open browser tab is pinned to the bundle it
/// loaded; a desktop binary is not a bundle a server can replace
/// underneath it, and it updates through its installer.
#[cfg(any(not(feature = "app"), not(target_arch = "wasm32")))]
async fn fetch_live_build_sha() -> Option<String> {
    // SPEC-4.47.5: the desktop host never reports a live id.
    None
}

/// Reload the tab now. `pub(crate)` so the
/// [`crate::components::UpdateAvailableBanner`] "Reload page" button
/// performs exactly the same reload the automatic path does.
#[cfg(feature = "app")]
pub(crate) fn reload_now() {
    // `location.reload()` issues a normal reload (re-validates
    // index.html against the no-cache directive, picks up the new
    // bundle filenames). No need for the deprecated reload(true)
    // hard-reload argument.
    //
    // Unreachable on the desktop, where nothing ever flips
    // `UPDATE_PENDING`. Logged rather than ignored so that if it ever
    // does get called there, it does not fail in silence.
    // SPEC-4.47.16: a host that cannot reload is logged at warn level.
    if !crate::platform::location::reload() {
        tracing::warn!("asked to reload for a new build, but this host cannot reload");
    }
}

#[cfg(not(feature = "app"))]
pub(crate) fn reload_now() {}

/// Record a confirmed `build_sha` mismatch. Idempotent: the flag is
/// one-way, so a second detection (poll and skew probe racing) neither
/// re-logs nor moves the deferred-reload deadline.
#[cfg(feature = "app")]
fn note_new_build_detected(baseline: &str, live: &str) {
    // SPEC-4.47.8: idempotent; a repeat neither re-logs nor moves the deadline.
    if *UPDATE_PENDING.peek() {
        return;
    }
    tracing::info!(
        baseline = %baseline,
        live = %live,
        "auto-update: new SPA build detected, scheduling reload at next safe boundary"
    );
    DETECTED_AT_SECS.with(|cell| cell.set(Some(performance_now_secs().unwrap_or(0.0))));
    *UPDATE_PENDING.write() = true;
}

/// Whether a pending reload has been deferred past `MAX_DEFERRED_SECS`.
#[cfg(feature = "app")]
fn deferred_cap_elapsed() -> bool {
    let Some(detected_at) = DETECTED_AT_SECS.with(|cell| cell.get()) else {
        return false;
    };
    // SPEC-4.47.9: the cap is inclusive, 1800 s since detection.
    performance_now_secs().unwrap_or(0.0) - detected_at >= MAX_DEFERRED_SECS as f64
}

/// Called by the fetch layer when a request fails in a way consistent
/// with a version skew. Asks the probe resource in [`use_update_check`]
/// to check `build_sha` now, so the banner appears in the same
/// interaction that produced the error the user is looking at instead
/// of up to `POLL_INTERVAL_SECS` later.
///
/// No-op on a dev build, once the update is already known, and while a
/// probe is in flight.
#[cfg(feature = "app")]
pub(crate) fn note_possible_version_skew() {
    // SPEC-4.47.14: no probe when pending, already requested, or on a dev build.
    if *UPDATE_PENDING.peek() || *SKEW_PROBE_REQUESTED.peek() || baseline_sha().is_none() {
        return;
    }
    *SKEW_PROBE_REQUESTED.write() = true;
}

// SPEC-4.47.17: a non-app build has no skew probe.
#[cfg(not(feature = "app"))]
pub(crate) fn note_possible_version_skew() {}

/// Root-level update-check hook. Mount once at `App`. No-op when the
/// build hash is unknown (dev builds) or `web_sys` is unavailable.
#[cfg(feature = "app")]
pub fn use_update_check() {
    // `baseline_sha()` is a compile-time constant (None only on dev
    // builds), so its value never varies across renders; still, call every hook
    // unconditionally and no-op inside when there is no baseline instead of
    // returning before the hooks, so the hook set stays stable.
    let baseline = baseline_sha();

    // Background polling loop.
    let baseline_for_future = baseline.clone();
    use_future(move || {
        let baseline = baseline_for_future.clone();
        async move {
            // SPEC-4.47.1: a dev build never polls.
            // Dev build (no baseline): nothing to poll for.
            let Some(baseline) = baseline else {
                return;
            };
            loop {
                crate::platform::timer::sleep_ms(POLL_INTERVAL_SECS as u32 * 1000).await;
                // SPEC-4.47.7: pending rounds only check the cap; SPEC-4.47.10: cap checked here.
                if *UPDATE_PENDING.peek() {
                    // Already flagged; the visibilitychange listener
                    // fires the reload at the next hidden boundary.
                    //
                    // The `MAX_DEFERRED_SECS` cap is evaluated HERE, not
                    // only in that listener. A tab that is never hidden
                    // nor re-shown fires no `visibilitychange` at all,
                    // so the listener-only check meant the fallback
                    // reload never happened and the user stayed on the
                    // stale bundle indefinitely.
                    if deferred_cap_elapsed() {
                        reload_now();
                    }
                    // Keep polling silently in case the deploy gets rolled
                    // back, but never un-flag (a confirmed-update signal
                    // stays confirmed).
                    continue;
                }
                if let Some(live) = fetch_live_build_sha().await {
                    // SPEC-4.47.6: equality needs the entrypoint's 12-char sha to match the baked baseline.
                    if live != baseline {
                        note_new_build_detected(&baseline, &live);
                    }
                }
            }
        }
    });

    // On-demand probe. The fetch layer flips `SKEW_PROBE_REQUESTED`
    // when a request fails in a way consistent with a version skew;
    // this resource re-runs on that transition and checks `build_sha`
    // immediately instead of waiting for the next 5-minute poll.
    // Clearing the flag at the end re-runs the closure once more,
    // which lands on the early return below, so exactly one probe runs
    // per request, and none while one is in flight.
    let baseline_for_probe = baseline.clone();
    let _skew_probe = use_resource(move || {
        let baseline = baseline_for_probe.clone();
        async move {
            // Subscribe: a flip to `true` re-runs this closure.
            if !*SKEW_PROBE_REQUESTED.read() {
                return;
            }
            // Dev build (no baseline): nothing to compare against.
            // `note_possible_version_skew` already refuses to set the flag
            // there, so this is belt-and-braces.
            if let Some(baseline) = baseline {
                if let Some(live) = fetch_live_build_sha().await {
                    if live != baseline {
                        note_new_build_detected(&baseline, &live);
                    }
                }
            }
            // SPEC-4.47.15: cleared whether or not the probe found a newer build.
            *SKEW_PROBE_REQUESTED.write() = false;
        }
    });

    // visibilitychange handler: reload when the tab goes hidden after
    // a pending update, OR when it comes back visible and we have not
    // yet caught up (covers the "tab was backgrounded across a deploy"
    // case so users probe immediately on return).
    use_effect(move || {
        // Dev build (no baseline): register no visibilitychange listener.
        if baseline.is_some() {
            #[cfg(target_arch = "wasm32")]
            subscribe_to_visibility_change();
        }
    });
}

/// Reload when the tab goes hidden after a pending update (or comes back
/// visible past the cap), and probe the live build immediately when it
/// comes back visible with nothing pending, which covers the "tab was
/// backgrounded across a deploy" case. See [`on_visibility_change`].
///
/// Browser-only, and not because of the bindings: a desktop window
/// has no tab to background and no bundle to swap.
#[cfg(all(feature = "app", target_arch = "wasm32"))]
fn subscribe_to_visibility_change() {
    use dioxus::core::{Runtime, RuntimeGuard};
    use wasm_bindgen::closure::Closure;
    use wasm_bindgen::JsCast;

    let Some(doc) = web_sys::window().and_then(|w| w.document()) else {
        return;
    };
    // Raw JS callbacks run with no dioxus scope on the stack; every signal
    // access panics in release (abort), leaking a borrow that kills every
    // later render. Capture the runtime at install time (we are inside a
    // dioxus hook here) and enter it as the first statement of the callback.
    let runtime = Runtime::current();
    let cb = Closure::wrap(Box::new(move |_: web_sys::Event| {
        let _guard = RuntimeGuard::new(runtime.clone());
        let Some(doc) = web_sys::window().and_then(|w| w.document()) else {
            return;
        };
        // SPEC-4.47.11: not enforced here, see the tracked defect (no immediate probe on becoming visible with nothing pending).
        // SPEC-4.47.9: hidden reloads at once; visible reloads only past the cap.
        let pending = *UPDATE_PENDING.peek();
        // Hidden with a pending update: reload while the user is not
        // looking. Foregrounded with one: stay polite unless the reload has
        // been held past the cap, so users who never leave the tab still
        // update. Foregrounded with none: probe now, through the same
        // debounced on-demand probe the fetch layer uses.
        match on_visibility_change(pending, doc.hidden(), pending && deferred_cap_elapsed()) {
            VisibilityAction::Reload => reload_now(),
            VisibilityAction::Probe => note_possible_version_skew(),
            VisibilityAction::Nothing => {}
        }
    }) as Box<dyn FnMut(web_sys::Event)>);
    if doc
        .add_event_listener_with_callback("visibilitychange", cb.as_ref().unchecked_ref())
        .is_err()
    {
        // SPEC-4.47.12: a refused listener is logged at error level.
        // Without this listener a detected update never reaches its
        // reload boundary, so the tab stays on the old bundle forever.
        tracing::error!("could not subscribe to visibilitychange; auto-update will not reload");
        return;
    }
    // Lives for the lifetime of the app; nothing else removes it.
    cb.forget();
}

// SPEC-4.47.17: a non-app build has no update check.
#[cfg(not(feature = "app"))]
pub fn use_update_check() {}

/// Seconds on a clock that only has to be consistent with itself: the
/// only use is the elapsed time since a detection was recorded.
///
/// Was `performance.now()`; now the shared wall clock, which both
/// targets have. `Option` is kept because the callers already branch
/// on it.
#[cfg(feature = "app")]
fn performance_now_secs() -> Option<f64> {
    Some(crate::platform::clock::now_ms() as f64 / 1000.0)
}

/// Recurrence gates. The hook itself needs a browser to run, so the
/// loop-placement gate is a source scan over this file; the
/// classification and dev-build gates are ordinary unit tests over the
/// pure helpers the hook calls. Also covers the visibility decision
/// and the config-field read.
#[cfg(test)]
mod probe_decision_tests {
    use super::{build_sha_from_config, on_visibility_change, VisibilityAction};
    use serde_json::json;

    #[test]
    fn coming_back_into_view_with_nothing_pending_probes() {
        assert_eq!(
            on_visibility_change(false, false, false),
            VisibilityAction::Probe
        );
    }

    #[test]
    fn a_pending_update_reloads_at_the_same_boundaries_as_before() {
        assert_eq!(
            on_visibility_change(true, true, false),
            VisibilityAction::Reload
        );
        assert_eq!(
            on_visibility_change(true, false, true),
            VisibilityAction::Reload
        );
        assert_eq!(
            on_visibility_change(true, false, false),
            VisibilityAction::Nothing
        );
        assert_eq!(
            on_visibility_change(false, true, false),
            VisibilityAction::Nothing
        );
    }

    #[test]
    fn only_a_non_empty_string_is_a_build_sha() {
        assert_eq!(
            build_sha_from_config(&json!({"build_sha": "abc"})).as_deref(),
            Some("abc")
        );
        for bad in [
            json!({}),
            json!({"build_sha": ""}),
            json!({"build_sha": 7}),
            json!({"build_sha": null}),
        ] {
            assert_eq!(build_sha_from_config(&bad), None, "{bad}");
        }
        let src = include_str!("update_check.rs");
        let code = &src[..src.find("mod probe_decision_tests").unwrap()];
        assert!(code.contains("has no {BUILD_SHA_FIELD}; auto-update is off"));
        assert!(code.contains("has a non-string {BUILD_SHA_FIELD}"));
        assert!(code.contains("has an empty {BUILD_SHA_FIELD}"));
    }
}

#[cfg(test)]
mod tests {
    use super::{is_dev_sha, is_version_skew_status};

    const SRC: &str = include_str!("update_check.rs");

    /// This file minus its test module, which names the same symbols.
    fn production_src() -> &'static str {
        SRC.split("#[cfg(test)]")
            .next()
            .expect("split always yields a first segment")
    }

    /// A dev build (`GIT_HASH` empty or `"unknown"`) has no baseline, so
    /// nothing polls, nothing probes, and the banner never shows.
    #[test]
    fn dev_builds_have_no_baseline() {
        assert!(is_dev_sha(""));
        assert!(is_dev_sha("   "));
        assert!(is_dev_sha("unknown"));
        assert!(!is_dev_sha("f98fb4a"));
    }

    /// Only statuses that can mean "this bundle is older than the deploy"
    /// kick a probe. A 401/403/409 is ordinary app behaviour and must not
    /// re-fetch `_mokosh_config.json` on every occurrence.
    #[test]
    fn only_skew_shaped_statuses_probe() {
        for status in [404, 500, 502, 503, 599] {
            assert!(is_version_skew_status(status), "{status} should probe");
        }
        for status in [200, 201, 304, 400, 401, 403, 409, 410, 422, 600] {
            assert!(!is_version_skew_status(status), "{status} should not probe");
        }
    }

    /// The `MAX_DEFERRED_SECS` fallback must be evaluated in the polling
    /// loop, not only in the `visibilitychange` listener: a tab that is
    /// never hidden nor re-shown fires no visibility event at all, so a
    /// listener-only check never fires and the tab stays stale forever.
    #[test]
    fn deferred_cap_is_checked_from_the_polling_loop() {
        let src = production_src();
        let after_sleep = src
            .split_once("sleep_ms(POLL_INTERVAL_SECS")
            .expect("polling loop still sleeps on POLL_INTERVAL_SECS")
            .1;
        let loop_body = after_sleep
            .split_once("fetch_live_build_sha()")
            .expect("polling loop still probes for the live build sha")
            .0;
        assert!(
            loop_body.contains("deferred_cap_elapsed()"),
            "the MAX_DEFERRED_SECS cap must be evaluated in the polling loop"
        );
    }

    /// The stale-build flag is a global signal, so the banner reads it
    /// directly and no props are threaded through the layout.
    #[test]
    fn stale_flag_is_a_global_signal() {
        assert!(production_src().contains("pub static UPDATE_PENDING: GlobalSignal<bool>"));
    }

    /// `fetch_live_build_sha` compares the container's live `build_sha`
    /// against the desktop build's baseline directly (`live !=
    /// baseline`), so the two sides must emit the same-length sha or
    /// the comparison is never equal. `build.rs` bakes the baseline with
    /// `.take(12)`; `entrypoint.sh` must truncate to the same length.
    #[test]
    fn container_and_desktop_agree_on_the_build_sha_length() {
        let build_rs = include_str!("../../build.rs");
        let take_len = build_rs
            .split_once(".chars().take(")
            .expect("build.rs still truncates the baked sha with .chars().take(N)")
            .1
            .split_once(')')
            .expect("take(N) call is closed")
            .0
            .parse::<usize>()
            .expect("take(N) argument is a plain integer");

        let entrypoint_sh = include_str!("../../oci-build/entrypoint.sh");
        let emit_line = entrypoint_sh
            .lines()
            .find(|line| line.contains("printf") && line.contains("build_sha\\t"))
            .expect("entrypoint.sh still emits build_sha via printf");
        let precision = emit_line
            .split_once("%.")
            .map(|(_, rest)| rest.split_once('s').expect("printf format closes with s").0)
            .expect("entrypoint.sh must truncate build_sha with a printf precision (%.Ns)")
            .parse::<usize>()
            .expect("printf precision is a plain integer");

        assert_eq!(
            take_len, precision,
            "build.rs takes {take_len} chars but entrypoint.sh emits {precision}: \
             the update probe compares them directly and must see the same length"
        );
    }
}
