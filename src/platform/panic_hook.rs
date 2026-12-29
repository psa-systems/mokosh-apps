//! Crash overlay the user actually sees.
//!
//! Dioxus's render loop can go silent on a panic and leave the page
//! looking alive while every click and keypress is ignored; the panic
//! message is only visible in DevTools Console. This hook writes the
//! panic to `window.__mokosh_last_panic` and reveals a static overlay
//! declared in `index.html`, both outside the Dioxus tree, so the user
//! gets a reload card instead of a frozen page.
//!
//! Composition with `console_error_panic_hook`: install that first so
//! the existing readable `console.error` behaviour is preserved, then
//! take the installed hook and wrap it so the DOM write runs after
//! the console line, in the same synchronous panicking callstack.
//!
//! Native builds inherit the default Rust panic handler, which writes
//! a backtrace to stderr; the overlay is a fix for the browser's
//! silent-freeze symptom and has no analogue there.

#[cfg(target_arch = "wasm32")]
pub fn install() {
    use wasm_bindgen::{JsCast, JsValue};

    console_error_panic_hook::set_once();

    let prior = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        prior(info);

        let Some(window) = web_sys::window() else {
            return;
        };
        let Some(document) = window.document() else {
            return;
        };

        let message = info.to_string();
        let location = info
            .location()
            .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()))
            .unwrap_or_default();
        let url = window.location().href().unwrap_or_default();
        let time = js_sys::Date::new_0()
            .to_iso_string()
            .as_string()
            .unwrap_or_default();

        let text = format!("{message}\n\nAt: {location}\nURL: {url}\nUTC: {time}");

        let payload = js_sys::Object::new();
        let _ = js_sys::Reflect::set(
            &payload,
            &JsValue::from_str("message"),
            &JsValue::from_str(&message),
        );
        let _ = js_sys::Reflect::set(
            &payload,
            &JsValue::from_str("location"),
            &JsValue::from_str(&location),
        );
        let _ = js_sys::Reflect::set(
            &payload,
            &JsValue::from_str("url"),
            &JsValue::from_str(&url),
        );
        let _ = js_sys::Reflect::set(
            &payload,
            &JsValue::from_str("time"),
            &JsValue::from_str(&time),
        );
        let _ = js_sys::Reflect::set(
            &payload,
            &JsValue::from_str("text"),
            &JsValue::from_str(&text),
        );
        let _ = js_sys::Reflect::set(
            window.as_ref(),
            &JsValue::from_str("__mokosh_last_panic"),
            &payload,
        );

        if let Some(details) = document.get_element_by_id("panic-overlay-text") {
            details.set_text_content(Some(&text));
        }
        if let Some(overlay) = document.get_element_by_id("panic-overlay") {
            let _ = overlay.remove_attribute("hidden");
            // The inline style ships as `display:none` so a missing
            // or late stylesheet cannot leave the overlay painting
            // over the start page. Flip it to flex here so the panic
            // frame is the one that actually reveals the card.
            if let Ok(html) = overlay.dyn_into::<web_sys::HtmlElement>() {
                let _ = html.style().set_property("display", "flex");
            }
        }
    }));
}

#[cfg(not(target_arch = "wasm32"))]
pub fn install() {}
