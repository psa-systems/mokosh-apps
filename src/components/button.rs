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

/// `LinkButton` props: `Button`'s styling props plus `Link`'s `to`.
#[derive(Props, Clone, PartialEq)]
pub struct LinkButtonProps {
    /// Navigation target, passed straight through to `Link`.
    #[props(into)]
    to: NavigationTarget,
    /// Button text/children
    children: Element,
    /// Button variant
    #[props(default)]
    variant: ButtonVariant,
    /// Button size
    #[props(default)]
    size: ButtonSize,
    /// Additional CSS classes
    #[props(default)]
    class: String,
}

/// A navigating control styled like `Button`. Renders a single `<a>`
/// (via `Link`), not a `<button>` nested inside one: two interactive
/// elements stacked on each other confuse both the keyboard (which one
/// does Enter activate?) and assistive tech (which one does it announce?).
/// Use this anywhere a `Button { ... }` would otherwise sit directly
/// inside a `Link { ... }` to navigate rather than submit or mutate.
// P2-12
#[component]
pub fn LinkButton(props: LinkButtonProps) -> Element {
    let class = format!(
        "{} {}",
        button_class(props.variant, props.size),
        props.class
    );
    rsx! {
        Link { to: props.to, class: "{class}", {props.children} }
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

    /// `LinkButton` renders a single `<a>` styled via `button_class`, not a
    /// `<button>` nested inside a `Link` (P2-12): two interactive elements
    /// stacked on each other confuse both the keyboard and assistive tech.
    #[test]
    fn link_button_renders_one_link_styled_as_a_button() {
        let src = include_str!("button.rs");
        let body = src
            .split_once("pub fn LinkButton(")
            .expect("LinkButton exists")
            .1
            .split_once("#[cfg(test)]")
            .expect("test module follows LinkButton")
            .0;
        assert!(body.contains("button_class(props.variant, props.size)"));
        assert!(body.contains("Link { to: props.to,"));
        assert!(
            !body.contains("Button {"),
            "must not nest a Button inside the Link"
        );
    }

    /// No page may nest a `Button { ... }` directly inside a `Link { ... }`:
    /// use `LinkButton` instead (P2-12 regression guard).
    #[test]
    fn no_page_nests_a_button_inside_a_link() {
        for entry in std::fs::read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/src/pages"))
            .expect("pages dir exists")
        {
            let entry = entry.expect("dir entry");
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("rs") {
                continue;
            }
            let src = std::fs::read_to_string(&path).expect("page source readable");
            let code = src
                .split("#[cfg(test)]")
                .next()
                .expect("file has content before any test module");
            let mut search_from = 0;
            while let Some(rel) = code[search_from..].find("Link {") {
                let link_start = search_from + rel;
                let after_link = link_start + "Link {".len();
                let window_end = (after_link + 400).min(code.len());
                let window = &code[after_link..window_end];
                assert!(
                    !window.trim_start().starts_with("Button {"),
                    "{}: found a Button nested directly in a Link; use LinkButton instead",
                    path.display()
                );
                search_from = after_link;
            }
        }
    }
}
