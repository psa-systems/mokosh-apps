//! URL-serialised filter state.
//!
//! Each consumer page calls [`use_url_filter_state`] with the signal
//! holding a filter value and the query-param key that represents it.
//! The hook does two things:
//!
//! 1. On mount, seed the signal from the URL's query param, so a user
//!    arriving via a shared link or a browser back lands on the same
//!    filtered view the sender did.
//! 2. On every write to the signal, mirror the value into the URL via
//!    `history.replaceState`. `replaceState` (not `pushState`) because
//!    typing into a search box should not grow the browser history by
//!    one entry per keystroke; the page's own debounce decides when
//!    the URL changes.
//!
//! The default value (empty string, in practice) is omitted from the
//! URL: a list page on its default view is reached via a bare path, not
//! `?q=&status=`.
//!
//! Scope. Piece 1 of the stage-9 URL-state roll-out. This hook covers
//! the string case the Tickets list uses for `q`. A later piece
//! generalises to multi-value filters and the `sort` / `dir` enum
//! cases. The `view` param collision with the saved-view selection is
//! deferred to that later piece; a human needs to decide whether the
//! saved-view name is also URL-serialised or stays local.

use dioxus::prelude::*;

/// Install a two-way binding between `signal` and the URL's `key` query
/// parameter. Pass `default` as the value that is omitted from the URL
/// (typically `""`).
///
/// Call this ONCE per (signal, key) pair, at the top of the list page's
/// component. The seed-from-URL only fires on the first render; later
/// renders only write.
pub fn use_url_filter_state(mut signal: Signal<String>, key: &'static str, default: &'static str) {
    // Seed from the URL on the first render, before any user input
    // reaches the signal. `set_query_param` writes through
    // `URLSearchParams.set`, which percent/plus-encodes reserved
    // characters, so the raw value `current_query_param` returns is the
    // encoded form. Route through `QueryString::parse` so spaces, `+`,
    // `&` and `%` round-trip back to the literal the user typed.
    let seeded = use_signal(|| false);
    {
        let mut seeded = seeded;
        if !*seeded.read() {
            let decoded = crate::platform::location::current_query()
                .and_then(|q| crate::utils::url::QueryString::parse(&q).get(key))
                .filter(|v| !v.is_empty());
            if let Some(v) = decoded {
                if v != default && signal.read().as_str() != v {
                    signal.set(v);
                }
            }
            seeded.set(true);
        }
    }

    // Mirror the signal to the URL. `use_effect` re-runs whenever the
    // signal it reads changes, so each debounced write of the Tickets
    // search box becomes one `replaceState`, not one per keystroke.
    use_effect(move || {
        let value = signal.read().clone();
        set_query_param(key, &value, default);
    });
}

/// `history.replaceState` the current URL with `key=value` added, or
/// with `key` removed when `value` equals `default`. No-op on the
/// desktop host where `web_sys` is not available.
#[cfg(all(feature = "web", target_arch = "wasm32"))]
fn set_query_param(key: &str, value: &str, default: &str) {
    let Some(window) = web_sys::window() else {
        return;
    };
    let Ok(href) = window.location().href() else {
        return;
    };
    let Ok(url) = web_sys::Url::new(&href) else {
        return;
    };
    let search = url.search_params();
    if value == default {
        search.delete(key);
    } else {
        search.set(key, value);
    }
    // `Url::href` serialises back with the new search params. Preserve
    // path + hash; only the query changes.
    let next = url.href();
    if next == href {
        return;
    }
    let history = match window.history() {
        Ok(h) => h,
        Err(_) => return,
    };
    let _ = history.replace_state_with_url(&wasm_bindgen::JsValue::NULL, "", Some(&next));
}

#[cfg(not(all(feature = "web", target_arch = "wasm32")))]
fn set_query_param(_key: &str, _value: &str, _default: &str) {
    // Desktop host: the webview does not carry a shareable URL, so
    // filter state is already session-local. No-op.
}

/// Pure helper: compute the next URL by overlaying `key=value` on the
/// `base` URL's query string. Factored out so the omit-on-default
/// behaviour can be tested without a browser.
///
/// `base` is a full URL (scheme included). Returns the rebuilt URL.
pub fn overlay_param(base: &str, key: &str, value: &str, default: &str) -> String {
    let (prefix, query, fragment) = split_url(base);
    let mut pairs: Vec<(String, String)> = Vec::new();
    for pair in query.split('&').filter(|p| !p.is_empty()) {
        let mut parts = pair.splitn(2, '=');
        let k = parts.next().unwrap_or("").to_string();
        let v = parts.next().unwrap_or("").to_string();
        if k != key {
            pairs.push((k, v));
        }
    }
    if value != default {
        pairs.push((
            key.to_string(),
            crate::utils::url::urlencoding_minimal(value),
        ));
    }
    let new_query = pairs
        .into_iter()
        .map(|(k, v)| if v.is_empty() { k } else { format!("{k}={v}") })
        .collect::<Vec<_>>()
        .join("&");
    let mut out = String::from(prefix);
    if !new_query.is_empty() {
        out.push('?');
        out.push_str(&new_query);
    }
    if !fragment.is_empty() {
        out.push('#');
        out.push_str(fragment);
    }
    out
}

fn split_url(base: &str) -> (&str, &str, &str) {
    let (before_fragment, fragment) = match base.find('#') {
        Some(i) => (&base[..i], &base[i + 1..]),
        None => (base, ""),
    };
    let (prefix, query) = match before_fragment.find('?') {
        Some(i) => (&before_fragment[..i], &before_fragment[i + 1..]),
        None => (before_fragment, ""),
    };
    (prefix, query, fragment)
}

#[cfg(test)]
mod tests {
    use super::overlay_param;
    use crate::utils::url::QueryString;

    #[test]
    fn a_new_param_is_appended() {
        assert_eq!(
            overlay_param("https://x.example/tickets", "q", "acme", ""),
            "https://x.example/tickets?q=acme"
        );
    }

    #[test]
    fn an_existing_param_is_replaced_in_place() {
        assert_eq!(
            overlay_param(
                "https://x.example/tickets?q=old&status=open",
                "q",
                "new",
                ""
            ),
            "https://x.example/tickets?status=open&q=new"
        );
    }

    #[test]
    fn the_default_value_is_dropped_so_the_url_stays_bare() {
        assert_eq!(
            overlay_param("https://x.example/tickets?q=acme", "q", "", ""),
            "https://x.example/tickets"
        );
    }

    #[test]
    fn the_fragment_is_preserved() {
        assert_eq!(
            overlay_param("https://x.example/tickets?q=a#top", "q", "b", ""),
            "https://x.example/tickets?q=b#top"
        );
    }

    #[test]
    fn a_param_removal_rebuilds_the_remaining_set_cleanly() {
        let out = overlay_param(
            "https://x.example/tickets?q=a&status=open&dir=asc",
            "q",
            "",
            "",
        );
        assert_eq!(out, "https://x.example/tickets?status=open&dir=asc");
    }

    #[test]
    fn a_special_character_in_the_value_gets_percent_encoded() {
        assert_eq!(
            overlay_param("https://x.example/tickets", "q", "acme & co", ""),
            "https://x.example/tickets?q=acme%20%26%20co"
        );
    }

    /// A value containing a space, `+`, `&` and `%` written through
    /// `overlay_param` (the write path) and read back through
    /// `QueryString::parse`+`.get` (the seed path used by
    /// `use_url_filter_state`) comes back identical to what the caller
    /// typed. The previous seed path called `current_query_param`,
    /// which returns the raw percent-encoded string, so the signal
    /// re-hydrated to the literal `"network+issue"` instead of
    /// `"network issue"`.
    #[test]
    fn a_filter_value_round_trips_through_write_and_seed_unchanged() {
        for original in [
            "network issue",
            "a+b",
            "x & y",
            "100% done",
            "mix a+b & c%d",
        ] {
            let url = overlay_param("https://x.example/tickets", "q", original, "");
            let query = url.split_once('?').map(|(_, q)| q).unwrap_or("");
            let decoded = QueryString::parse(query).get("q").unwrap_or_default();
            assert_eq!(decoded, original, "round-trip failed for {original:?}");
        }
    }
}
