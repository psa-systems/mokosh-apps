//! The boundary between the app and whatever is hosting it.
//!
//! Everything the app needs from its host - HTTP, storage, timers, the
//! current location, the DOM, the local timezone, saving a file - is
//! declared here once and implemented twice: against the browser on
//! `wasm32`, against the OS everywhere else.
//!
//! The split is on `target_arch`, NOT on a cargo feature. The `app`
//! feature is the app-runtime gate and is on for the desktop build too
//! (see `Cargo.toml`); what changes between a browser and a desktop
//! window is the architecture the same code is compiled for.
//!
//! `web-sys`, `js-sys`, `gloo-net`, `gloo-timers` and `wasm-bindgen` are
//! declared only under `[target.'cfg(target_arch = "wasm32")'.dependencies]`,
//! so a browser call that escapes this module fails to resolve on the
//! desktop build. Before that, those crates compiled fine on a native
//! target and produced bindings that panicked when called, which is the
//! failure mode this arrangement exists to prevent.

// SPEC-3.38.1: arch split, browser-only crates per SPEC-3.38.2
pub mod anchor_dom;
pub mod clipboard;
pub mod clock;
pub mod config;
// Browser-locale to ISO 4217 currency, so the invoice detail
// page can warn a customer whose card statement will show the invoice
// currency at their bank's FX rate. Web reads `navigator.language`;
// the desktop shell has no such signal and returns `None`.
pub mod currency;
// The per-OS origin dioxus-desktop's webview sends, mirrored
// here so docs/desktop.md and CORS_ORIGIN name the right value. Native
// only, like loopback.rs: a browser tab has its own origin already.
// SPEC-3.38.4
#[cfg(not(target_arch = "wasm32"))]
pub mod desktop_origin;
pub mod dom;
pub mod download;
pub mod http;
pub mod location;
pub mod log;
// Crash overlay: a WASM panic writes `window.__mokosh_last_panic` and
// unhides a static `#panic-overlay` in index.html so a user sees a
// reload card instead of the Dioxus-frozen page the panic leaves
// behind. Native builds rely on the default Rust panic handler and
// this module is a no-op.
pub mod panic_hook;
// The RFC 8252 loopback redirect listener. Native only: it
// exists because a desktop window has no origin for the OP to redirect
// to, which is not a problem a browser has.
// SPEC-3.38.3
#[cfg(not(target_arch = "wasm32"))]
pub mod loopback;
pub mod prefs;
pub mod scroll_sync;
pub mod store;
pub mod timer;
pub mod tz;
pub mod window_close;
