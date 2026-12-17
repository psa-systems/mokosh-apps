//! Button components

use dioxus::prelude::*;

/// Button variant types
#[derive(Clone, Copy, PartialEq, Default)]
pub enum ButtonVariant {
    #[default]
    Primary,
    Secondary,
    Danger,
    Ghost,
    Link,
}

// SPEC-5.9.1
impl ButtonVariant {
    fn class(&self) -> &'static str {
        match self {
            ButtonVariant::Primary => "bg-accent text-on-accent hover:opacity-90 focus:ring-accent",
            ButtonVariant::Secondary => {
                "bg-surface-2 text-content border border-line hover:opacity-90 focus:ring-line-strong"
            }
            ButtonVariant::Danger => "bg-red-600 text-white hover:bg-red-700 focus:ring-red-500",
            ButtonVariant::Ghost => "bg-transparent text-content hover:bg-surface-2",
            ButtonVariant::Link => "bg-transparent text-accent hover:opacity-90",
        }
    }
}

/// Button size
#[derive(Clone, Copy, PartialEq, Default)]
pub enum ButtonSize {
    Small,
    #[default]
    Medium,
    Large,
}

// SPEC-5.9.1
impl ButtonSize {
    fn class(&self) -> &'static str {
        match self {
            ButtonSize::Small => "px-2.5 py-1.5 text-xs",
            // 44x44 touch target floor (P2-17).
            ButtonSize::Medium => "px-4 py-2 text-sm min-h-11 min-w-11",
            ButtonSize::Large => "px-6 py-3 text-base",
        }
    }
}

/// Button component props
#[derive(Props, Clone, PartialEq)]
pub struct ButtonProps {
    /// Button text/children
    children: Element,
    /// Button variant
    #[props(default)]
    variant: ButtonVariant,
    /// Button size
    #[props(default)]
    size: ButtonSize,
    /// Whether button is disabled
    #[props(default = false)]
    disabled: bool,
    /// Whether button shows loading state
    #[props(default = false)]
    loading: bool,
    /// Additional CSS classes
    #[props(default)]
    class: String,
    /// Button type attribute
    // SPEC-5.9.3
    #[props(default = "button".to_string())]
    r#type: String,
    /// Click handler
    #[props(default)]
    onclick: EventHandler<MouseEvent>,
    /// Stable selector for browser-automation tests (PMC-111). When
    /// set, emitted as `data-testid="..."` on the rendered <button>.
    #[props(default)]
    data_testid: Option<String>,
    /// Optional native tooltip text, emitted as the `title` attribute.
    /// Used to explain why a disabled control is not actionable.
    #[props(default)]
    title: Option<String>,
    /// Optional accessible label, emitted as `aria-label`. For buttons whose
    /// visible text is decorative (e.g. a bare "×"), so assistive tech
    /// announces a meaningful name.
    #[props(default)]
    aria_label: Option<String>,
}

/// The full class recipe for a variant and size. Public so a link that leaves
/// the app (a plain `a`) can look like a `Button` without re-typing the recipe.
// SPEC-5.9.2
pub fn button_class(variant: ButtonVariant, size: ButtonSize) -> String {
    let base_class = "inline-flex items-center justify-center font-medium rounded-md focus:outline-none focus:ring-2 focus:ring-offset-2 transition-colors disabled:opacity-50 disabled:cursor-not-allowed";
    format!("{} {} {}", base_class, variant.class(), size.class())
}

/// Reusable button component
#[component]
pub fn Button(props: ButtonProps) -> Element {
    let class = format!(
        "{} {}",
        button_class(props.variant, props.size),
        props.class
    );

    // SPEC-5.9.4
    let is_disabled = props.disabled || props.loading;

    rsx! {
        button {
            class: "{class}",
            r#type: "{props.r#type}",
            disabled: is_disabled,
            // Mirror the native disabled state into aria-disabled so assistive
            // tech announces the control as unavailable, paired with the `title`
            // reason for why.
            "aria-disabled": is_disabled.then_some("true"),
            // SPEC-5.9.6
            title: props.title.as_deref(),
            "aria-label": props.aria_label.as_deref(),
            "data-testid": props.data_testid.as_deref(),
            // SPEC-5.9.7
            onclick: move |e| props.onclick.call(e),
            // SPEC-5.9.5
            if props.loading {
                span { class: "mr-2",
                    Spinner {}
                }
            }
            {props.children}
        }
    }
}

/// Small loading spinner
#[component]
// SPEC-5.9.8
pub fn Spinner() -> Element {
    rsx! {
        svg {
            class: "animate-spin h-4 w-4",
            xmlns: "http://www.w3.org/2000/svg",
            fill: "none",
            view_box: "0 0 24 24",
            circle {
                class: "opacity-25",
                cx: "12",
                cy: "12",
                r: "10",
                stroke: "currentColor",
                stroke_width: "4",
            }
            path {
                class: "opacity-75",
                fill: "currentColor",
                d: "M4 12a8 8 0 018-8V0C5.373 0 0 5.373 0 12h4zm2 5.291A7.962 7.962 0 014 12H0c0 3.042 1.135 5.824 3 7.938l3-2.647z",
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The default (Medium) size floors every button at 44x44 (P2-17), since
    /// size is the only prop most call sites set.
    #[test]
    fn medium_button_meets_the_44x44_touch_target_floor() {
        let class = button_class(ButtonVariant::Primary, ButtonSize::Medium);
        assert!(class.contains("min-h-11"), "got: {class}");
        assert!(class.contains("min-w-11"), "got: {class}");
    }
}
