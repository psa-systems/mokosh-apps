//! Accessible icon-only button primitive.
//!
//! Icon-only controls (edit / delete / close / nav toggles) render no visible
//! text, so screen-reader and keyboard users have nothing to read and there is
//! no hover tooltip. `IconButton` enforces both: the `label` prop is REQUIRED
//! (no `#[props(default)]`), and it is emitted as BOTH `aria-label` (accessible
//! name) and `title` (hover/focus tooltip). New icon-only sites should adopt
//! this wrapper so an accessible name can never be forgotten.

use dioxus::prelude::*;

/// Props for [`IconButton`].
#[derive(Props, Clone, PartialEq)]
pub struct IconButtonProps {
    /// The icon to render (e.g. `PencilIcon {}`).
    children: Element,
    /// Accessible name. REQUIRED: emitted as both `aria-label` and `title`,
    /// so the control always has a screen-reader name and a hover tooltip.
    label: String,
    /// Additional CSS classes appended after the base styling.
    #[props(default)]
    class: String,
    /// Whether the button is disabled.
    #[props(default = false)]
    disabled: bool,
    /// Button `type` attribute. Defaults to `button` so it never submits a
    /// surrounding form by accident.
    #[props(default = "button".to_string())]
    r#type: String,
    /// Stable selector for browser-automation tests (PMC-111). When set,
    /// emitted as `data-testid="..."` on the rendered `<button>`.
    #[props(default)]
    data_testid: Option<String>,
    /// Click handler.
    #[props(default)]
    onclick: EventHandler<MouseEvent>,
}

/// Reusable icon-only button that always carries an accessible name + tooltip.
#[component]
pub fn IconButton(props: IconButtonProps) -> Element {
    // 44x44 touch target floor (P2-17).
    let base_class = "inline-flex items-center justify-center min-h-11 min-w-11 rounded-md focus:outline-none focus:ring-2 focus:ring-offset-2 focus:ring-accent disabled:opacity-50 disabled:cursor-not-allowed";
    let class = format!("{} {}", base_class, props.class);

    // SPEC-5.25.1, SPEC-5.25.2, SPEC-5.25.3, SPEC-5.25.4, SPEC-5.25.5: label, type, disabled, testid, click.
    rsx! {
        button {
            class: "{class}",
            r#type: "{props.r#type}",
            disabled: props.disabled,
            "aria-label": "{props.label}",
            title: "{props.label}",
            "data-testid": props.data_testid.as_deref(),
            onclick: move |e| props.onclick.call(e),
            {props.children}
        }
    }
}

#[cfg(test)]
mod tests {
    /// Icon-only controls are often rendered small; the hit area must still
    /// floor at 44x44 (P2-17).
    #[test]
    fn icon_button_meets_the_44x44_touch_target_floor() {
        let src = include_str!("icon_button.rs");
        let base_class = src
            .split("let base_class = \"")
            .nth(1)
            .and_then(|rest| rest.split('"').next())
            .expect("IconButton defines base_class as a string literal");
        assert!(base_class.contains("min-h-11"), "got: {base_class}");
        assert!(base_class.contains("min-w-11"), "got: {base_class}");
    }
}
