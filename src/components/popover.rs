//! Shared trigger+panel popover surface.
//!
//! Before this, each action menu (the header overflow menu, a contacts row
//! menu, the KB article menu) built its own `.dropdown-panel` trigger/panel
//! pair by hand, so the offset, z-index and padding drifted between call
//! sites and only `UserMenu` carried the full `aria-expanded` /
//! `aria-haspopup` / `role="menu"` triad. `Popover` is the one place that
//! owns the geometry and the ARIA triad; every trigger/panel pair in the app
//! (the three shell menus in `layout.rs` and `tenant_switcher.rs`, and the
//! three action menus) renders through it. Open/close state stays with the
//! caller (some need it to close on route change or after an action), so
//! `Popover` is controlled: it takes `open` plus `ontoggle`/`onclose`.
//!
//! An optional keydown handler on the wrapper `div` lets a
//! menu whose caller uses [`use_dropdown_nav`](crate::hooks::dropdown_nav)
//! can wire Escape + arrow movement without a per-site DOM listener.

use dioxus::prelude::*;

use crate::Route;

/// What kind of panel a [`Popover`] opens. Determines the ARIA role on the
/// panel itself and on the trigger's `aria-haspopup`, so a caller whose
/// children are not actually `menuitem`s (a toolbar collapsed into a
/// disclosure, a list of teams, a filter panel) stops advertising `role=menu`
/// it does not back up. Before this `Popover` applied `role="menu"`
/// unconditionally, which put a screen reader into menu-navigation
/// expectations (arrow-key-only, no form controls) on panels that render
/// plain buttons, links and text.
#[derive(Clone, Copy, PartialEq, Default)]
pub enum PopoverRole {
    /// A true action menu: every child is a [`MenuItem`] / [`MenuItemButton`]
    /// (or carries `role="menuitem"` itself).
    #[default]
    Menu,
    /// A single-select list of options (e.g. "pick a saved view").
    Listbox,
    /// Neither: a disclosure panel of ordinary content (buttons, links,
    /// headings, forms). No menu/listbox role is applied to the panel or
    /// the trigger.
    None,
}

impl PopoverRole {
    fn panel_role(&self) -> Option<&'static str> {
        match self {
            PopoverRole::Menu => Some("menu"),
            PopoverRole::Listbox => Some("listbox"),
            PopoverRole::None => None,
        }
    }

    fn trigger_haspopup(&self) -> Option<&'static str> {
        match self {
            PopoverRole::Menu => Some("menu"),
            PopoverRole::Listbox => Some("listbox"),
            PopoverRole::None => None,
        }
    }
}

/// Props for [`Popover`].
#[derive(Props, Clone, PartialEq)]
pub struct PopoverProps {
    /// Whether the panel is currently shown.
    open: bool,
    /// Accessible name for the trigger button. Emitted as `aria-label` and,
    /// unless `title` overrides it, the hover tooltip too.
    label: String,
    /// Hover/focus tooltip, when it differs from `label` (e.g. a row menu
    /// whose tooltip reads "Actions" but whose accessible name is more
    /// specific, "Row actions").
    #[props(default)]
    title: Option<String>,
    /// What the panel's children actually are. Decides the panel's role and
    /// the trigger's `aria-haspopup`. Every caller sets this explicitly.
    role: PopoverRole,
    /// The trigger button's own visual classes (background, hover, shape).
    /// `Popover` appends only the geometry it owns to the panel, not the
    /// trigger, since every site's button chrome differs.
    trigger_class: String,
    /// Content rendered inside the trigger button (icon, label text, caret).
    trigger: Element,
    /// Content rendered inside the panel.
    children: Element,
    /// Panel width class (e.g. "w-56"). Kept explicit per call site since
    /// panels are sized to their content; everything else about the panel
    /// geometry is shared.
    width: String,
    /// Fired when the trigger is clicked.
    ontoggle: EventHandler<MouseEvent>,
    /// Fired when the backdrop behind an open panel is clicked.
    onclose: EventHandler<MouseEvent>,
    /// Optional keydown handler on the wrapper `div`. A caller
    /// wiring `use_dropdown_nav("...").menu()` passes the hook's
    /// `keydown_menu` here so Escape closes the panel and Up/Down move
    /// the internal highlight without a per-site listener. `None` keeps
    /// the pre-508 behaviour: no keydown listener on the wrapper.
    #[props(default)]
    onkeydown: Option<EventHandler<KeyboardEvent>>,
}

/// The one popover surface: a trigger button plus one shared offset,
/// z-index and padding for the panel itself. The ARIA role on both the
/// trigger (`aria-haspopup`) and the panel follows the caller's [`PopoverRole`]
/// rather than being a fixed `role="menu"`.
#[component]
pub fn Popover(props: PopoverProps) -> Element {
    // SPEC-5.52.2: tooltip falls back to the accessible label.
    let title = props.title.clone().unwrap_or_else(|| props.label.clone());
    let onkeydown = props.onkeydown;
    let panel_role = props.role.panel_role();
    let haspopup = props.role.trigger_haspopup();
    rsx! {
        div {
            class: "relative",
            // SPEC-5.52.3: forwards bubbled keydown only when the caller opted in.
            // Keydown bubbles up from the focused row (or the
            // trigger) to this wrapper, and the caller's `keydown_menu`
            // sees Escape / Up / Down. Emitted only when a caller opts in.
            onkeydown: move |e: KeyboardEvent| {
                if let Some(h) = onkeydown.as_ref() {
                    h.call(e);
                }
            },
            // SPEC-5.52.1: controlled; SPEC-5.52.2: the ARIA triad lives on this trigger.
            button {
                r#type: "button",
                class: "{props.trigger_class}",
                aria_label: "{props.label}",
                title: "{title}",
                aria_haspopup: haspopup,
                aria_expanded: if props.open { "true" } else { "false" },
                onclick: move |e| props.ontoggle.call(e),
                {props.trigger}
            }
            // SPEC-5.52.4: backdrop and panel exist only while open.
            if props.open {
                // Full-viewport click-catcher behind the panel, same z-index
                // pair every call site used before consolidation: closes the
                // panel on any click outside it without a document-level
                // listener that could leak.
                div {
                    class: "fixed inset-0 z-40",
                    onclick: move |e| props.onclose.call(e),
                }
                div {
                    class: "dropdown-panel absolute right-0 mt-2 z-50 p-1 {props.width}",
                    role: panel_role,
                    {props.children}
                }
            }
        }
    }
}

/// An internal-route menu item, for a [`Popover`] whose `role` is
/// [`PopoverRole::Menu`]. Thin wrapper over the router [`Link`] that adds
/// `role="menuitem"` and the menu-row visual recipe shared by every action
/// menu in the app, so a caller does not retype the class list and forget
/// the role (the gap this component exists to close).
#[derive(Props, Clone, PartialEq)]
pub struct MenuItemProps {
    to: Route,
    #[props(default)]
    onclick: EventHandler<MouseEvent>,
    children: Element,
}

#[component]
pub fn MenuItem(props: MenuItemProps) -> Element {
    rsx! {
        Link {
            to: props.to,
            role: "menuitem",
            class: "block w-full text-left rounded-md px-3 py-2 text-sm text-content hover:bg-surface-2",
            onclick: move |e| props.onclick.call(e),
            {props.children}
        }
    }
}

/// A command menu item that runs a handler rather than navigating, for a
/// [`Popover`] whose `role` is [`PopoverRole::Menu`]. Same recipe as
/// [`MenuItem`], over a `button` instead of a `Link`.
#[derive(Props, Clone, PartialEq)]
pub struct MenuItemButtonProps {
    #[props(default)]
    onclick: EventHandler<MouseEvent>,
    #[props(default = false)]
    disabled: bool,
    /// Tooltip, typically explaining why the row is disabled.
    #[props(default)]
    title: Option<String>,
    /// Extra classes appended after the shared recipe (e.g. a destructive
    /// item's red text).
    #[props(default)]
    class: String,
    children: Element,
}

#[component]
pub fn MenuItemButton(props: MenuItemButtonProps) -> Element {
    rsx! {
        button {
            r#type: "button",
            role: "menuitem",
            class: "block w-full text-left rounded-md px-3 py-2 text-sm text-content hover:bg-surface-2 disabled:opacity-50 disabled:cursor-not-allowed {props.class}",
            disabled: props.disabled,
            title: props.title,
            onclick: move |e| props.onclick.call(e),
            {props.children}
        }
    }
}
