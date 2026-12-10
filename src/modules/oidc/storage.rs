//! Tiny `sessionStorage` helpers used to bridge the redirect AND to
//! survive a full page reload.
//!
//! sessionStorage is cleared when the tab closes and is per-origin.
//! Distinct payloads:
//!
//!  * `STATE_KEY` (`PendingFlow`) - short-lived OIDC code-flow state
//!    (verifier + state + nonce). Written by `start_login`, removed by
//!    `complete_login`.
//!  * `AUTH_KEY` (`StoredTokens`) - the access/id/refresh-token bundle
//!    after a successful login, so URL-bar navigation and tab reload
//!    rehydrate `AuthContext` instead of dropping the user back on the
//!    login page. We deliberately use sessionStorage rather than
//!    localStorage: the bundle disappears when the tab closes, which
//!    matches user expectations and matches the lifetime of the OP
//!    session cookie. An XSS in the SPA can already read tokens out
//!    of memory, so writing them to sessionStorage adds little
//!    additional exposure compared to the alternative
//!    (localStorage cross-tab leak, or background-refresh complexity
//!    via `prompt=none`).
//!
//!    MAPPS-661: this bundle is a CACHE, not evidence that a session
//!    exists. It survives a tab the browser unloads and restores, and
//!    it records nothing about whether the SSO session it was minted
//!    under has since ended, so rehydrating from it produces an
//!    unconfirmed `AuthContext` that `crate::hooks::auth` confirms
//!    against the OP before the signed-in shell renders.
//!  * `CALLBACK_RETRY_KEY` (a counter) - MAPPS-432: how many login restarts
//!    `/auth/callback` has taken for a recoverable error, so the silent retry
//!    is bounded. Cleared on a successful exchange.
//!
//! The full accepted-risk decision (mitigations, the httpOnly-cookie BFF option,
//! and why the refresh token lives in the browser) is recorded in
//! `docs/oidc-token-storage.md` (MAPPS-362).

// SPEC-3.11.1: tab-scoped session store keys; nothing here goes to localStorage.
const STATE_KEY: &str = "mokosh_oidc_flow_v1";
const AUTH_KEY: &str = "mokosh_auth_bundle_v1";

// SPEC-3.11.2: the persisted bundle shape.
#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct StoredTokens {
    pub access_token: String,
    pub id_token: String,
    pub refresh_token: Option<String>,
    pub expires_at: chrono::DateTime<chrono::Utc>,
    pub scope: String,
}

// MAPPS-863: `load_auth` used to re-parse `AUTH_KEY` out of `sessionStorage`
// on every one of the ~455 authed call sites that end up asking
// `persisted_expiry` for the held bearer's expiry. The bundle only ever
// changes through `save_auth` or `clear_auth` (both defined in this
// module, so every write is visible here), so the parsed value is cached
// here and invalidated on those writes rather than re-derived on every read.
//
// `None` means "not yet asked this session"; `Some(None)` means "asked, and
// nothing is persisted" - both are cache HITS, distinct from "go parse it".
//
// MAPPS-881: on `wasm32` the runtime is single-threaded, so a `thread_local!`
// is equivalent to a global and stays cheap. On desktop it is not: dioxus-desktop
// runs component tasks on a multi-threaded tokio runtime with no thread-pinning
// (`dioxus::LaunchBuilder::desktop()`, `src/main.rs`), so a `thread_local!` here
// let a `save_auth`/`clear_auth` on one OS thread leave another thread's cache
// stale. `platform::store`'s underlying map is already a process-wide
// `Mutex<HashMap>` for exactly this reason; the cache in front of it now
// matches.
#[cfg(target_arch = "wasm32")]
thread_local! {
    static AUTH_CACHE: std::cell::RefCell<Option<Option<StoredTokens>>> =
        const { std::cell::RefCell::new(None) };
}

// SPEC-3.11.5: process-wide on desktop so a save on one thread is seen on all.
#[cfg(not(target_arch = "wasm32"))]
static AUTH_CACHE: std::sync::OnceLock<std::sync::Mutex<Option<Option<StoredTokens>>>> =
    std::sync::OnceLock::new();

#[cfg(not(target_arch = "wasm32"))]
fn auth_cache() -> &'static std::sync::Mutex<Option<Option<StoredTokens>>> {
    AUTH_CACHE.get_or_init(|| std::sync::Mutex::new(None))
}

// MAPPS-863: counts the actual `sessionStorage` read + JSON parse inside
// `load_auth`, i.e. a cache MISS. Test-only, same intent as `RESOLVE_CALLS`
// in `hooks::fetch` (MAPPS-858); thread-local (like `AUTH_CACHE` itself) so
// it starts fresh on the new thread a test spawns rather than being shared
// with whatever else `cargo test` is running concurrently.
#[cfg(test)]
thread_local! {
    static AUTH_PARSE_CALLS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(target_arch = "wasm32")]
fn auth_cache_get() -> Option<Option<StoredTokens>> {
    AUTH_CACHE.with(|c| c.borrow().clone())
}

#[cfg(target_arch = "wasm32")]
fn auth_cache_set(value: Option<Option<StoredTokens>>) {
    AUTH_CACHE.with(|c| *c.borrow_mut() = value);
}

#[cfg(not(target_arch = "wasm32"))]
fn auth_cache_get() -> Option<Option<StoredTokens>> {
    auth_cache()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
}

#[cfg(not(target_arch = "wasm32"))]
fn auth_cache_set(value: Option<Option<StoredTokens>>) {
    *auth_cache().lock().unwrap_or_else(|e| e.into_inner()) = value;
}

// SPEC-3.11.3: writes JSON to the store and refreshes the cache.
/// MAPPS-1235: write a session entry, logging any failure with its key. The
/// callers still set the in-memory cache, because that is what keeps this tab
/// signed in; what a failure loses is surviving a reload, and the log is
/// where that is said instead of the next reload signing the person out
/// with no trace.
fn persist<T: serde::Serialize>(key: &str, value: &T) {
    let storage = match session_storage() {
        Ok(s) => s,
        Err(e) => {
            tracing::error!("session store unavailable, {key} will not survive a reload: {e}");
            return;
        }
    };
    let json = match serde_json::to_string(value) {
        Ok(j) => j,
        Err(e) => {
            tracing::error!("{key} could not be serialized, it will not survive a reload: {e}");
            return;
        }
    };
    if let Err(e) = storage.set_item(key, &json) {
        tracing::error!(
            "writing {key} to the session store failed, it will not survive a reload: {e}"
        );
    }
}

/// MAPPS-1235: read a session entry. Absent is `None` quietly; an unreadable
/// store or an entry that does not parse is logged, with the key and the
/// cause, before it also reads as signed out.
fn restore<T: serde::de::DeserializeOwned>(key: &str) -> Option<T> {
    let storage = session_storage()
        .inspect_err(|e| tracing::warn!("session store unavailable reading {key}: {e}"))
        .ok()?;
    let raw = storage
        .get_item(key)
        .inspect_err(|e| tracing::warn!("reading {key} from the session store failed: {e}"))
        .ok()
        .flatten()?;
    serde_json::from_str(&raw)
        .inspect_err(|e| tracing::warn!("stored {key} is corrupt, reading it as signed out: {e}"))
        .ok()
}

pub fn save_auth(t: &StoredTokens) {
    persist(AUTH_KEY, t);
    auth_cache_set(Some(Some(t.clone())));
}

// SPEC-3.11.3: cache hit returns directly; a miss parses the store once.
// SPEC-3.11.2: the result is an unconfirmed cache, not proof of a live session.
pub fn load_auth() -> Option<StoredTokens> {
    if let Some(cached) = auth_cache_get() {
        return cached;
    }
    #[cfg(test)]
    AUTH_PARSE_CALLS.with(|c| c.set(c.get() + 1));
    let parsed: Option<StoredTokens> = restore(AUTH_KEY);
    auth_cache_set(Some(parsed.clone()));
    parsed
}

// SPEC-3.11.4: also clears the standalone session so sign-out is complete on every path.
pub fn clear_auth() {
    // A storage that refuses to serve itself or refuses the remove leaves the
    // token bundle in sessionStorage, and a reload of the same tab would
    // rehydrate the signed-out user through `load_auth`. Say so, the same
    // shape `take_pending` logs for the spent flow state.
    match session_storage() {
        Ok(storage) => {
            if let Err(e) = storage.remove_item(AUTH_KEY) {
                tracing::warn!(
                    "removing the stored OIDC session ({AUTH_KEY}) failed, it may survive a reload: {e:?}"
                );
            }
        }
        Err(e) => tracing::warn!(
            "sessionStorage unavailable on sign-out, the stored OIDC session ({AUTH_KEY}) may survive a reload: {e}"
        ),
    }
    auth_cache_set(Some(None));
    // MAPPS-368: also drop any standalone (non-OIDC) session so logout is
    // complete regardless of which path signed the user in; otherwise the
    // stored standalone session would rehydrate the user right after logout.
    clear_standalone();
}

/// MAPPS-368: standalone (non-OIDC) session key. Kept separate from `AUTH_KEY`
/// so the two rehydrate paths never collide.
// SPEC-3.11.1: separate key so the two rehydrate paths never collide.
const STANDALONE_KEY: &str = "mokosh_standalone_session_v1";

/// MAPPS-368: a persisted standalone username/password session. Unlike
/// [`StoredTokens`] there is no `id_token` to rebuild the user from, so the
/// `CurrentUser` view model is stored directly alongside the tokens. Rehydrated
/// at boot by `crate::hooks::auth`.
// SPEC-3.11.6: stores the CurrentUser directly because there is no id_token to rebuild it from.
#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct StandaloneSession {
    pub access_token: String,
    pub refresh_token: Option<String>,
    pub expires_at: chrono::DateTime<chrono::Utc>,
    pub user: crate::CurrentUser,
}

// MAPPS-863: the standalone-session counterpart to `AUTH_CACHE`. Same
// invalidate-on-write, cache-on-read shape, and MAPPS-881's same
// shared-lock-on-desktop / thread-local-on-wasm32 split.
#[cfg(target_arch = "wasm32")]
thread_local! {
    static STANDALONE_CACHE: std::cell::RefCell<Option<Option<StandaloneSession>>> =
        const { std::cell::RefCell::new(None) };
}

// SPEC-3.11.5: same process-wide rule as the token bundle cache.
#[cfg(not(target_arch = "wasm32"))]
static STANDALONE_CACHE: std::sync::OnceLock<std::sync::Mutex<Option<Option<StandaloneSession>>>> =
    std::sync::OnceLock::new();

#[cfg(not(target_arch = "wasm32"))]
fn standalone_cache() -> &'static std::sync::Mutex<Option<Option<StandaloneSession>>> {
    STANDALONE_CACHE.get_or_init(|| std::sync::Mutex::new(None))
}

#[cfg(target_arch = "wasm32")]
fn standalone_cache_get() -> Option<Option<StandaloneSession>> {
    STANDALONE_CACHE.with(|c| c.borrow().clone())
}

#[cfg(target_arch = "wasm32")]
fn standalone_cache_set(value: Option<Option<StandaloneSession>>) {
    STANDALONE_CACHE.with(|c| *c.borrow_mut() = value);
}

#[cfg(not(target_arch = "wasm32"))]
fn standalone_cache_get() -> Option<Option<StandaloneSession>> {
    standalone_cache()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
}

#[cfg(not(target_arch = "wasm32"))]
fn standalone_cache_set(value: Option<Option<StandaloneSession>>) {
    *standalone_cache().lock().unwrap_or_else(|e| e.into_inner()) = value;
}

// SPEC-3.11.6: save, load and clear follow the token bundle's rules.
pub fn save_standalone(s: &StandaloneSession) {
    persist(STANDALONE_KEY, s);
    standalone_cache_set(Some(Some(s.clone())));
}

pub fn load_standalone() -> Option<StandaloneSession> {
    if let Some(cached) = standalone_cache_get() {
        return cached;
    }
    let parsed: Option<StandaloneSession> = restore(STANDALONE_KEY);
    standalone_cache_set(Some(parsed.clone()));
    parsed
}

pub fn clear_standalone() {
    // Same shape as `clear_auth`: a silent remove failure lets the stored
    // standalone session outlive the sign-out and rehydrate on reload.
    match session_storage() {
        Ok(storage) => {
            if let Err(e) = storage.remove_item(STANDALONE_KEY) {
                tracing::warn!(
                    "removing the stored standalone session ({STANDALONE_KEY}) failed, it may survive a reload: {e:?}"
                );
            }
        }
        Err(e) => tracing::warn!(
            "sessionStorage unavailable on sign-out, the stored standalone session ({STANDALONE_KEY}) may survive a reload: {e}"
        ),
    }
    standalone_cache_set(Some(None));
}

/// MAPPS-432: consecutive login restarts kicked off by a recoverable
/// `/auth/callback` failure. Tab-scoped like the flow state itself, so the
/// budget dies with the tab it was spent in.
// SPEC-3.11.1: the restart counter key, tab-scoped like the flow state.
const CALLBACK_RETRY_KEY: &str = "mokosh_oidc_callback_retry_v1";

/// MAPPS-432: restarts allowed before `/auth/callback` gives up and shows the
/// underlying error. The 3rd consecutive recoverable failure renders instead of
/// navigating, so a callback that keeps failing cannot loop the user forever.
// SPEC-3.11.11: restart budget before the underlying error is shown.
pub const MAX_CALLBACK_RETRIES: u32 = 2;

/// Count this restart and return the number taken in this tab so far,
/// including this one. `Err` when the counter cannot be read or written: the
/// caller must not restart without a working guard, or the loop is unbounded.
// SPEC-3.11.10: every failure is an Err, so the caller never restarts unguarded.
pub fn bump_callback_retry() -> Result<u32, String> {
    let storage = session_storage()?;
    let previous = storage
        .get_item(CALLBACK_RETRY_KEY)
        .map_err(|_| "sessionStorage read failed".to_string())?
        .map(|raw| {
            raw.parse::<u32>()
                .map_err(|e| format!("corrupt callback retry counter {raw:?}: {e}"))
        })
        .transpose()?
        .unwrap_or(0);
    let count = previous.saturating_add(1);
    storage
        .set_item(CALLBACK_RETRY_KEY, &count.to_string())
        .map_err(|_| "sessionStorage write failed".to_string())?;
    Ok(count)
}

/// Reset the restart budget. Called on a successful token exchange so a later
/// legitimate reload starts with a full one.
// SPEC-3.11.11: resets the restart budget after a successful exchange.
pub fn clear_callback_retry() -> Result<(), String> {
    session_storage()?
        .remove_item(CALLBACK_RETRY_KEY)
        .map_err(|_| "sessionStorage delete failed".to_string())
}

#[derive(serde::Serialize, serde::Deserialize)]
pub struct PendingFlow {
    pub code_verifier: String,
    pub state: String,
    pub nonce: String,
    pub return_to: String,
    /// MAPPS-338: epoch milliseconds when this flow was issued. Read on
    /// `take_pending` to reject flows older than `PENDING_FLOW_TTL_MS`;
    /// a stale flow from a tab opened a week ago should not satisfy the
    /// OIDC callback today. `#[serde(default)]` keeps deserialization
    /// compatible with rows minted before this field existed (they
    /// default to `0`, which `is_expired` reads as "expired" so the user
    /// re-authenticates cleanly).
    #[serde(default)]
    pub issued_at_ms: u64,
}

/// MAPPS-338: maximum age of a `PendingFlow` before `take_pending`
/// rejects it. 10 minutes mirrors the upstream OIDC code TTL window; a
/// flow older than that would fail the code-redemption side anyway.
// SPEC-3.11.9: the 10-minute pending-flow lifetime enforced by `take_pending`.
pub const PENDING_FLOW_TTL_MS: u64 = 10 * 60 * 1000;

/// MAPPS-338: current epoch milliseconds, via
/// [`crate::platform::clock`] so the same reading works in a browser and
/// on the desktop.
fn now_ms() -> u64 {
    crate::platform::clock::now_ms()
}

// SPEC-3.11.7: stamps the issue time at save and reports a write failure.
pub fn save_pending(flow: &mut PendingFlow) -> Result<(), String> {
    // MAPPS-338: stamp issuance time at save so `take_pending` can age it.
    if flow.issued_at_ms == 0 {
        flow.issued_at_ms = now_ms();
    }
    let storage = session_storage()?;
    let json = serde_json::to_string(flow).map_err(|e| e.to_string())?;
    storage
        .set_item(STATE_KEY, &json)
        .map_err(|_| "sessionStorage write failed".to_string())
}

pub fn take_pending() -> Result<PendingFlow, String> {
    // SPEC-3.11.8: the entry is removed before validation, so a flow is single-use.
    let storage = session_storage()?;
    let raw = storage
        .get_item(STATE_KEY)
        .map_err(|_| "sessionStorage read failed".to_string())?
        .ok_or_else(|| "no pending OIDC flow".to_string())?;
    // MAPPS-1235: a flow left behind could be replayed; say so if it was.
    if let Err(e) = storage.remove_item(STATE_KEY) {
        tracing::warn!("removing the spent OIDC flow state failed, it may be replayable: {e}");
    }
    let flow: PendingFlow =
        serde_json::from_str(&raw).map_err(|e| format!("corrupt flow state: {e}"))?;
    // MAPPS-338: reject stale flows. A week-old tab should not authenticate.
    // SPEC-3.11.9: an unstamped (0) flow is ancient by construction, hence expired.
    let age = now_ms().saturating_sub(flow.issued_at_ms);
    if age > PENDING_FLOW_TTL_MS {
        return Err(format!(
            "pending OIDC flow expired (age {} ms > {} ms)",
            age, PENDING_FLOW_TTL_MS
        ));
    }
    Ok(flow)
}

/// MAPPS-504: `sessionStorage` in the browser, an in-process map on the
/// desktop, where the window IS the session. Same lifetime either way:
/// nothing here survives the app closing.
fn session_storage() -> Result<crate::platform::store::Store, String> {
    crate::platform::store::session()
}

/// MAPPS-863: `load_auth` used to re-parse `AUTH_KEY` out of the session
/// store on every one of the ~455 authed call sites that funnel through
/// `hooks::fetch::persisted_expiry`. This proves the cache added above
/// actually gates that parse down to once per token change instead of once
/// per read.
// A single test function: both cases write `AUTH_KEY` in the shared
// session store (an in-process map on non-wasm, see `platform::store`), so
// splitting them across `#[test]` fns that `cargo test` runs concurrently
// would let one test's `save_auth`/`clear_auth` race the other's read.
#[cfg(test)]
mod token_bundle_cache_tests {
    use super::*;

    #[test]
    fn load_auth_caches_the_parse_and_clear_auth_invalidates_it() {
        save_auth(&StoredTokens {
            access_token: "a1".to_string(),
            id_token: "id1".to_string(),
            refresh_token: None,
            expires_at: chrono::Utc::now(),
            scope: "openid".to_string(),
        });
        // MAPPS-881: `AUTH_CACHE` is process-wide on non-wasm32, so the
        // `save_auth` above already populated it; a fresh thread's first
        // `load_auth` is served from that shared cache and never has to
        // parse the bundle itself.
        std::thread::spawn(|| {
            for _ in 0..5 {
                assert_eq!(load_auth().map(|t| t.access_token), Some("a1".to_string()));
            }
            assert_eq!(
                AUTH_PARSE_CALLS.with(|c| c.get()),
                0,
                "a fresh thread must be served from the shared cache another thread's \
                 save_auth already populated, not parse the bundle again itself"
            );
        })
        .join()
        .unwrap();

        clear_auth();
        assert!(
            load_auth().is_none(),
            "clear_auth must invalidate the cached bundle, not leave the old one readable"
        );

        // MAPPS-881: regression coverage for the thread-local cache that used
        // to sit in front of `platform::store`'s process-wide
        // `Mutex<HashMap>`. On desktop, dioxus-desktop's multi-threaded tokio
        // runtime can resume a component task on a different OS thread than
        // the one that started it, so a cache invisible across threads could
        // serve a stale or just-cleared token bundle. `AUTH_CACHE` must now
        // be shared: a write on one OS thread is immediately visible to a
        // read on another. Kept in this same test function, not a separate
        // `#[test]` fn, for the reason given above: every case here shares
        // `AUTH_KEY` in the same process-wide store and cache, so a second
        // test function running concurrently would race this one.
        std::thread::spawn(|| {
            save_auth(&StoredTokens {
                access_token: "cross-thread".to_string(),
                id_token: "id-cross".to_string(),
                refresh_token: None,
                expires_at: chrono::Utc::now(),
                scope: "openid".to_string(),
            });
        })
        .join()
        .unwrap();
        assert_eq!(
            load_auth().map(|t| t.access_token),
            Some("cross-thread".to_string()),
            "a save_auth on one OS thread must be visible to load_auth on another"
        );

        std::thread::spawn(clear_auth).join().unwrap();
        assert!(
            load_auth().is_none(),
            "a clear_auth on one OS thread must invalidate the cache another thread reads, \
             not leave it serving the cleared bundle"
        );
    }
}

/// MAPPS-1235: session writes and reads say when they fail.
#[cfg(test)]
mod mapps1235_storage_tests {
    use super::{persist, restore, session_storage};

    const KEY: &str = "mapps1235_storage_test_v1";

    #[test]
    fn a_written_entry_reads_back() {
        persist(KEY, &vec![1u32, 2, 3]);
        assert_eq!(restore::<Vec<u32>>(KEY), Some(vec![1, 2, 3]));
    }

    /// A corrupt entry is still "signed out", but no longer silently.
    #[test]
    fn a_corrupt_entry_reads_as_none() {
        let key = "mapps1235_storage_test_corrupt_v1";
        session_storage()
            .expect("store")
            .set_item(key, "{not json")
            .expect("write");
        assert_eq!(restore::<Vec<u32>>(key), None);
        let src = include_str!("storage.rs");
        let head = &src[..src
            .find("mod mapps1235_storage_tests")
            .expect("this module")];
        assert!(head.contains("stored {key} is corrupt, reading it as signed out"));
    }

    #[test]
    fn no_session_write_or_removal_is_dropped_silently() {
        let src = include_str!("storage.rs");
        let head = &src[..src
            .find("mod mapps1235_storage_tests")
            .expect("this module")];
        assert!(!head.contains("let _ = storage.set_item("));
        assert!(!head.contains("let _ = storage.remove_item(STATE_KEY);"));
        assert!(head.contains("removing the spent OIDC flow state failed"));
        // The sign-out removes must warn on failure too: a silent
        // `remove_item` leaves the stored session in sessionStorage,
        // and a reload of the same tab rehydrates the signed-out user
        // through `load_auth` / `load_standalone`.
        assert!(!head.contains("let _ = storage.remove_item(AUTH_KEY);"));
        assert!(!head.contains("let _ = storage.remove_item(STANDALONE_KEY);"));
        assert!(head.contains("removing the stored OIDC session"));
        assert!(head.contains("removing the stored standalone session"));
        assert!(head.contains("sessionStorage unavailable on sign-out"));
    }
}
