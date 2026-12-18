//! Update-available banner shown to admins when the server reports
//! that a newer image is available in the registry.
//!
//! The version skew is read from mokosh-server's public
//! `GET /api/v1/version` endpoint; on any fetch error the banner
//! renders nothing, and the error is logged at warn, so
//! "could not check for updates" is findable rather than looking exactly
//! like "no update". Non-admin users never see it (the check is in
//! this component, not the layout, so adding it does not change
//! non-admin renders).
//!
//! Also gated on [`crate::modules::oidc::is_standalone`].
//! The banner's remediation (`docker compose pull && docker compose up
//! --detach` on the host) only makes sense to someone who controls the
//! host, the compose file, and the image tags. On a SaaS deployment
//! every signed-in user is a tenant-scoped admin with no host access,
//! so the banner is suppressed (and `/api/v1/version` is never
//! fetched) regardless of role, including `SuperAdmin`.
//!
//! Dismissal is keyed on the latest version string so a *new* update
//! resurfaces after the user clicked dismiss on the previous one.

use dioxus::prelude::*;

use crate::components::{IconSize, XMarkIcon};
use crate::hooks::{use_auth, use_version_cache};
use crate::modules::system::{get_version, SystemVersion};

// SPEC-5.73.7: dismissal record key prefix in the durable preference store
const DISMISS_KEY_PREFIX: &str = "mokosh-update-dismissed-";

/// True when the durable store holds a dismissal record for this exact
/// pair of latest versions. Failing closed (returning false) on any
/// access error means the banner still shows; an admin who can't
/// dismiss is better than an admin who never sees the notification.
// SPEC-5.73.9: a missing record or store failure means not dismissed
fn is_dismissed(key: &str) -> bool {
    crate::platform::prefs::get(key).is_some()
}

// SPEC-5.73.7: dismissal stored as "1"
fn mark_dismissed(key: &str) {
    crate::platform::prefs::set(key, "1");
}

/// Build the dismissal key from both the server and client latest
/// versions. Either bump re-shows the banner because the key changes.
// SPEC-5.73.8: "-" stands in for a missing latest version
fn dismissal_key(v: &SystemVersion) -> String {
    let s = v.server.latest.as_deref().unwrap_or("-");
    let c = v.client.latest.as_deref().unwrap_or("-");
    format!("{DISMISS_KEY_PREFIX}s{s}-c{c}")
}

/// The banner's remediation only applies to a standalone
/// operator who controls the host; a SaaS tenant admin does not, so role
/// alone is no longer sufficient.
// SPEC-5.71.1: both admin and standalone are required
fn should_check_for_update(is_admin: bool, standalone: bool) -> bool {
    is_admin && standalone
}

#[component]
pub fn UpdateBanner() -> Element {
    // SPEC-5.71.4: hooks run before the gate so the hook order stays stable
    // Hooks first, gating render afterwards. Dioxus requires the set
    // of hooks called per render to stay stable across that component
    // instance's lifetime; bailing on `!is_admin` before
    // `use_resource` / `use_signal` would skip them on the non-admin
    // render and then add them on the next render if the user becomes
    // admin (tenant switch, late hydration), violating that invariant.
    //
    // The resource keys on a memoized admin flag (not the raw `auth`
    // context): it re-runs the fetch when admin-ness flips and skips the
    // network call entirely while the user is not an admin, keeping the
    // hook order stable without burning a `GET /api/v1/version` on every
    // non-admin mount. Reading `auth` directly re-fired this
    // resource because the context is written more than once during startup
    // (OIDC callback, then rehydration) with the same user; the memo only
    // notifies when the bool actually changes, so /version is fetched once.
    let auth = use_auth();
    // SPEC-5.71.3: admin check lives in this component
    let is_admin = use_memo(move || auth.read().user.as_ref().is_some_and(|u| u.role.is_admin()));
    // Standalone-ness never changes within a session (it is
    // derived from build-time OIDC config), but folding it into the same
    // memo that keys the fetch below keeps the gate in one place and
    // reuses the identical value for the render-time early return.
    // SPEC-5.71.5: memoized gate keys the fetch; SPEC-5.71.2 SaaS never fetches
    let should_check = use_memo(move || {
        should_check_for_update(is_admin(), crate::modules::oidc::is_standalone())
    });
    let mut dismissed_local = use_signal(|| false);
    // Read the cached App-root version signal first. If it
    // already carries a result, the banner skips its `Reserving` state
    // entirely on this mount - no reserve-then-collapse animation, no
    // page jump. Only the very first admin mount of the App's lifetime
    // sees `None` here and falls through to the local `use_resource`.
    let mut cached_version = use_version_cache();
    // Keep the local fetch so the banner refreshes on each admin
    // navigation; the cache is updated when it resolves so subsequent
    // mounts benefit. The non-admin early-out below means we still
    // skip the network call entirely for non-admins.
    // SPEC-5.71.6: gate false resolves to an error with no request
    //
    // `None` means the gate refused, which is not a fetch result.
    // It used to be the sentinel `Err("not admin")`, which the effect below
    // wrote into the shared App-root cache, so an admin mounting later read a
    // recorded "failure" first and sat Collapsed until its own fetch landed.
    let version_resource = use_resource(move || {
        let check = should_check();
        async move {
            if !check {
                return None;
            }
            Some(
                get_version()
                    .await
                    .inspect_err(|e| tracing::warn!("could not check for an update: {e}")),
            )
        }
    });
    // SPEC-5.71.7: write the result through to the App-root cache
    // Each time a real fetch resolves, write through to the App-root cache
    // so the next AppLayout re-mount (any nav click) starts at a resolved
    // state instead of `Reserving`. A gated (`None`) result is not cached.
    use_effect(move || {
        if let Some(Some(result)) = version_resource.read().as_ref() {
            cached_version.set(Some(result.clone()));
        }
    });

    // SPEC-5.71.1: render nothing when the gate is false
    if !should_check() {
        return rsx! {};
    }

    // Zero layout shift across both first paint
    // AND every subsequent navigation.
    //
    // First, the first-paint case, since fixed: the async version check used
    // to make this component render nothing until a result arrived,
    // then pop a ~40px banner in and shove the TopBar / sidebar /
    // content down on every admin login.
    //
    // Second, the subsequent-nav case: because every page
    // re-mounts AppLayout (and therefore this component), the local
    // `use_resource` started at `None` every time, dropping us into
    // `Reserving` for one tick before transitioning to `Collapsed`,
    // which animated the row from 1fr to 0fr over 200ms - visibly
    // shifting the layout below on every nav click. The App-root
    // `cached_version` signal short-circuits that: on any mount where
    // the App has already seen a result, we derive the final state
    // (`Show` or `Collapsed`) directly with no intermediate
    // `Reserving` row, so the transition never runs.
    //
    // Resolution order: cached -> live resource -> Reserving.
    // `read()` here for its checked lifetime; `read_unchecked()` would
    // subscribe identically, so this is not a reactivity choice.
    enum BannerState {
        /// Version check in flight: reserve height, paint nothing.
        Reserving,
        /// Update available and not dismissed: show the banner.
        Show(SystemVersion),
        /// Resolved with no update, fetch error, or dismissed: collapse.
        Collapsed,
    }

    // SPEC-5.72.4: show on any update or client-ahead unless dismissed
    let derive_state = |v: &SystemVersion| -> BannerState {
        let has_update =
            v.server.update_available() || v.client.update_available() || v.client.running_ahead();
        let dismissed = *dismissed_local.read() || is_dismissed(&dismissal_key(v));
        if has_update && !dismissed {
            BannerState::Show(v.clone())
        } else {
            BannerState::Collapsed
        }
    };

    // SPEC-5.72.1: cache, then live resource, then reserving; SPEC-5.72.3, 5.82.5
    // SPEC-5.72.5: an Err result, cached or live, collapses the banner.
    let state = match (
        cached_version.read().as_ref(),
        version_resource.read().as_ref(),
    ) {
        (Some(Ok(v)), _) => derive_state(v),
        (Some(Err(_)), _) => BannerState::Collapsed,
        (None, Some(Some(Ok(v)))) => derive_state(v),
        (None, Some(Some(Err(_)))) | (None, Some(None)) => BannerState::Collapsed,
        (None, None) => BannerState::Reserving,
    };

    // SPEC-5.72.6: collapse and fade transition values
    // `1fr` reserves/keeps the row's natural height; `0fr` collapses it.
    let rows = match &state {
        BannerState::Collapsed => "grid-rows-[0fr]",
        _ => "grid-rows-[1fr]",
    };
    // Only the shown banner is visible; the reserved placeholder and the
    // collapsing row stay transparent (AC: invisible on first paint).
    // SPEC-5.72.7: only the shown state is opaque
    let opacity = match &state {
        BannerState::Show(_) => "opacity-100",
        _ => "opacity-0",
    };

    rsx! {
        // SPEC-5.72.8: this container stays mounted in every state so the height transition runs on it.
        div {
            class: "grid overflow-hidden transition-all duration-200 ease-in-out {rows} {opacity}",
            // Inner wrapper is the grid row whose height the transition
            // animates; `overflow-hidden` clips its content as it collapses.
            div { class: "overflow-hidden",
                {match state {
                    // `update_available()` / `running_ahead()` both only
                    // return true when `latest` is `Some` and parses, so the
                    // unwraps here are unreachable; they avoid carrying owned
                    // `String`s into the rsx! closures just to please the
                    // borrow checker.
                    BannerState::Show(v) => {
                        let server_update = v.server.update_available();
                        let client_update = v.client.update_available();
                        // The loaded client bundle is newer than the
                        // server it talks to, so the server image lags. Distinct
                        // message and remediation from the client-stale case.
                        let server_behind = v.client.running_ahead();
                        let client_running = v.client.running.clone();
                        let client_latest =
                            v.client.latest.clone().unwrap_or_else(|| "unknown".to_string());
                        let server_running = v.server.running.clone();
                        let server_latest =
                            v.server.latest.clone().unwrap_or_else(|| "unknown".to_string());
                        let key = dismissal_key(&v);
                        rsx! {
                            div {
                                class: "border-b border-amber-200 dark:border-amber-900 bg-amber-50 dark:bg-amber-950/30 text-amber-900 dark:text-amber-200",
                                div {
                                    class: "max-w-7xl mx-auto px-4 sm:px-6 lg:px-8 py-2 flex items-center justify-between gap-4 text-sm",
                                    div { class: "flex-1",
                                        // SPEC-5.73.1, SPEC-5.73.5: update message takes precedence over server-behind
                                        if client_update || server_update {
                                            span { class: "font-medium", "Update available." }
                                            " "
                                            if client_update {
                                                span {
                                                    // Whitespace outside the aria-hidden span so AT
                                                    // reads "1.2.3 2.0.0", not "1.2.32.0.0".
                                                    "Client: {client_running} "
                                                    span { aria_hidden: "true", "\u{2192} " }
                                                    "{client_latest}. "
                                                }
                                            }
                                            if server_update {
                                                span {
                                                    "Server: {server_running} "
                                                    span { aria_hidden: "true", "\u{2192} " }
                                                    "{server_latest}. "
                                                }
                                            }
                                            // SPEC-5.73.2: update-available remediation text
                                            span { class: "text-amber-700 dark:text-amber-300",
                                                "Bump the tag(s) in your compose.yml and run "
                                                code { class: "px-1 py-0.5 bg-amber-100 dark:bg-amber-900/50 rounded text-xs",
                                                    "docker compose pull && docker compose up --detach"
                                                }
                                                " on the host to apply."
                                            }
                                        // SPEC-5.73.3: server-behind message
                                        } else if server_behind {
                                            span { class: "font-medium", "Server needs updating." }
                                            " "
                                            span { "The client bundle ({client_running}) is newer than the server ({client_latest}). " }
                                            // SPEC-5.73.4: server-behind remediation text
                                            span { class: "text-amber-700 dark:text-amber-300",
                                                "Upgrade the server image: bump its tag in your compose.yml and run "
                                                code { class: "px-1 py-0.5 bg-amber-100 dark:bg-amber-900/50 rounded text-xs",
                                                    "docker compose pull && docker compose up --detach"
                                                }
                                                " on the host."
                                            }
                                        }
                                    }
                                    // SPEC-5.73.6: dismiss button
                                    button {
                                        class: "shrink-0 p-1 rounded hover:bg-amber-100 dark:hover:bg-amber-900/40",
                                        title: "Dismiss until next update",
                                        aria_label: "Dismiss update notification",
                                        onclick: {
                                            let key = key.clone();
                                            move |_| {
                                                mark_dismissed(&key);
                                                dismissed_local.set(true);
                                            }
                                        },
                                        XMarkIcon { size: IconSize::Small, class: "text-amber-700 dark:text-amber-300".to_string() }
                                    }
                                }
                            }
                        }
                    }
                    // SPEC-5.72.2: reserving row
                    // One banner-line tall, transparent: reserves the
                    // height so the real banner fades in without shifting
                    // anything below it.
                    BannerState::Reserving => rsx! {
                        div { class: "border-b border-transparent py-2 text-sm", "\u{00a0}" }
                    },
                    BannerState::Collapsed => rsx! {},
                }}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::should_check_for_update;

    #[test]
    fn admin_and_standalone_checks() {
        assert!(should_check_for_update(true, true));
    }

    #[test]
    fn admin_but_not_standalone_does_not_check() {
        assert!(!should_check_for_update(true, false));
    }

    #[test]
    fn standalone_but_not_admin_does_not_check() {
        assert!(!should_check_for_update(false, true));
    }

    #[test]
    fn not_admin_and_not_standalone_does_not_check() {
        assert!(!should_check_for_update(false, false));
    }
}

/// A failed version check is logged, and the gate is not cached
/// as a failure.
#[cfg(test)]
mod version_check_failure_tests {
    fn code() -> String {
        let src = include_str!("update_banner.rs");
        src[..src.find("mod version_check_failure_tests").unwrap()]
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    }

    #[test]
    fn a_failed_check_is_logged() {
        assert!(code().contains("tracing::warn!(\"could not check for an update: {e}\")"));
    }

    #[test]
    fn the_gate_is_not_written_to_the_shared_cache() {
        let code = code();
        assert!(!code.contains("Err(\"not admin\".to_string())"));
        assert!(code.contains("if !check { return None; }"));
        assert!(code.contains("if let Some(Some(result)) = version_resource.read().as_ref() { cached_version.set(Some(result.clone())); }"));
    }
}
