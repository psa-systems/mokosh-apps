//! Layout components

use dioxus::prelude::*;

use super::global_search::GlobalSearch;
use super::icons::*;
use super::popover::Popover;
use super::tenant_switcher::TenantSwitcher;
use super::theme_picker::ThemePickerButton;
/// The sessionStorage key where `/platform/login` stashes
/// the platform-admin bearer (mirrors
/// `pages::platform_login::PLATFORM_TOKEN_KEY`).
#[cfg(target_arch = "wasm32")]
const PLATFORM_TOKEN_KEY: &str = "mokosh:platform_token";

/// Is the platform-admin bearer present in sessionStorage?
/// Used to gate the Tenants nav item (and any other UI that requires
/// a platform-admin session, distinct from a tenant admin session).
// SPEC-5.43.13, SPEC-5.43.14: non-blank platform token in session storage
fn platform_bearer_present() -> bool {
    #[cfg(target_arch = "wasm32")]
    {
        if let Some(win) = web_sys::window() {
            if let Ok(Some(store)) = win.session_storage() {
                if let Ok(Some(token)) = store.get_item(PLATFORM_TOKEN_KEY) {
                    return !token.trim().is_empty();
                }
            }
        }
    }
    false
}

use crate::modules::theme::SectionColor;
use crate::Route;

// ---------------------------------------------------------------------------
// Persistent application shell.
//
// Previously an `AppLayout` component wrapped each page individually, so
// every SPA navigation re-mounted the whole shell (top bar, sidebar, banners)
// and the screen visibly repainted - the text blanked on the user<->admin
// dashboard switch while the cached SVG icons did not. `AppShell` is that same
// chrome hoisted into a Dioxus `#[layout]`: it renders once, stays mounted
// across navigations, and swaps only the routed subtree through `Outlet`. Pages
// render their body directly and set their title via `use_page_title` instead
// of an `AppLayout { title }` prop.
// ---------------------------------------------------------------------------

/// The current page's title, provided at the App root and set by each page's
/// body via [`use_page_title`]. A newtype so the context lookup cannot collide
/// with any other `String` signal placed at the root.
#[derive(Clone, PartialEq, Default)]
pub struct PageTitle(pub String);

/// Provide the page-title signal at the App root. Mirrors
/// [`crate::hooks::use_sidebar_provider`]; mount once in `App`.
// SPEC-5.41.8
pub fn use_page_title_provider() -> Signal<PageTitle> {
    let state = use_signal(PageTitle::default);
    use_context_provider(|| state);
    state
}

/// Read the current page title inside the persistent [`AppShell`].
pub fn use_current_page_title() -> Signal<PageTitle> {
    use_context::<Signal<PageTitle>>()
}

/// Set the current page's title from a page body. Replaces the old
/// `AppLayout { title: "..." }` prop: the persistent shell reads the same
/// signal for the top bar and `document.title`. Writes only when the value
/// changes so it never loops on the render it runs in; a page that swaps a
/// "Loading…" placeholder for the real record name just calls it again with
/// the new value.
// SPEC-5.41.7
pub fn use_page_title(title: impl Into<String>) {
    let mut sig = use_context::<Signal<PageTitle>>();
    let title = title.into();
    // `peek` so reading the current value here never subscribes this caller
    // to its own write.
    if sig.peek().0 != title {
        sig.set(PageTitle(title));
    }
}

/// The persistent app shell, mounted as a Dioxus `#[layout]` so it
/// survives navigation. Holds the chrome (top bar, sidebar, banners, toast +
/// account-deleted overlays) and renders the routed page through `Outlet`, so
/// navigation swaps only the routed subtree while the chrome stays mounted.
///
/// It deliberately does NOT read the page-title signal: `TopBar` reads it
/// itself, so a page's `use_page_title` write re-renders only the bar, never
/// this shell or the routed page below (which would otherwise loop when a page
/// and its `ContentUnavailable` / `PermissionRequired` branch set the title).
#[component]
// SPEC-5.41.1, SPEC-5.41.6
pub fn AppShell() -> Element {
    // SPEC-5.41.3
    let mut sidebar_open = use_signal(|| false);

    // Staff users signed into their own MSP tenant get
    // the tenant's brand favicon + wordmark on the admin console
    // too, matching contact-plane painting. Fetch `/tenants/current`
    // ONCE per staff session mount and stuff the branding block
    // into `EFFECTIVE_BRANDING`; `use_apply_brand` then paints the
    // favicon + tab title + CSS custom properties from it.
    //
    // Runs only when a staff bearer is held AND no brand has been
    // populated yet (contact-plane paths seed the signal from
    // /contact/auth/me + refresh; the two never race in a real
    // browser session because sign-in makes the planes mutually
    // exclusive per origin).
    #[cfg(feature = "web")]
    // SPEC-5.41.5
    use_effect(|| {
        if crate::hooks::fetch::api::current_access_token().is_none() {
            return;
        }
        // If the signal is already populated (e.g. by a prior tenant
        // switch), skip; the switch handler is responsible for
        // repainting. `peek`, not `read`: a tracked read re-ran
        // this effect on its own write, refetching forever with no display name.
        if crate::hooks::branding::EFFECTIVE_BRANDING
            .peek()
            .display_name
            .is_some()
        {
            return;
        }
        spawn(async move {
            #[derive(serde::Deserialize)]
            struct TenantSnippet {
                #[serde(default)]
                branding: crate::hooks::branding::EffectiveBranding,
            }
            match crate::hooks::fetch::api::get_authed::<TenantSnippet>("/tenants/current").await {
                Ok(t) => crate::hooks::branding::set_effective_branding(t.branding),
                // The shell keeps the default branding, and now
                // says why.
                Err(e) => {
                    tracing::warn!("could not load the tenant branding; using the default: {e}")
                }
            }
        });
    });

    rsx! {
        div { class: "h-screen flex flex-col bg-app overflow-hidden",
            // First focusable element on every authenticated page, so a
            // keyboard user does not have to Tab through the sidebar and
            // top bar (47 presses on New Ticket, P1-17) to reach the page's
            // own content. Hidden until it receives focus.
            a {
                href: "#main-content",
                class: "sr-only focus:not-sr-only focus:absolute focus:top-2 focus:left-2 focus:z-50 focus:rounded-md focus:bg-surface focus:px-4 focus:py-2 focus:text-sm focus:text-content focus:shadow-lg",
                "Skip to content"
            }
            // Topmost row. Renders nothing until a new SPA build
            // is detected, so the healthy path reserves no height.
            super::UpdateAvailableBanner {}
            super::ServerStatusBanner {}
            super::UpdateBanner {}
            TopBar {
                on_menu_click: move |_| sidebar_open.set(true),
            }
            div { class: "flex flex-1 overflow-hidden",
                // SPEC-5.41.4
                if *sidebar_open.read() {
                    div {
                        class: "fixed inset-0 z-40 bg-gray-600/75 lg:hidden", // theme-guard-allow: mobile nav overlay scrim
                        onclick: move |_| sidebar_open.set(false),
                    }
                }
                Sidebar {
                    open: *sidebar_open.read(),
                    onclose: move |_| sidebar_open.set(false),
                }
                // The routed page renders here. Only this subtree swaps on
                // navigation; the chrome above and below stays mounted.
                //
                // `main` supplies the shared padding but no width
                // cap. The `max-w-7xl mx-auto` that used to live here now sits
                // on each route component in `src/lib.rs`, so how wide a page
                // renders is that page's own choice; `KBArticleDetail` is the
                // first to opt out and fill the window.
                // SPEC-5.41.2
                main {
                    id: "main-content",
                    tabindex: "-1",
                    class: "flex-1 overflow-y-auto overscroll-contain py-6 px-4 sm:px-6 lg:px-8 @container",
                    Outlet::<crate::Route> {}
                }
            }
            crate::hooks::toast::ToastRoot {}
            super::AccountDeletedOverlay {}
        }
    }
}

/// Sidebar navigation
#[derive(Props, Clone, PartialEq)]
pub struct SidebarProps {
    open: bool,
    onclose: EventHandler<()>,
}

#[component]
pub fn Sidebar(props: SidebarProps) -> Element {
    let mobile_class = if props.open {
        "translate-x-0"
    } else {
        "-translate-x-full"
    };

    // The mobile drawer is a dialog while open, but (unlike `Modal` and
    // `SideDialog`) it never unmounts: it stays in the DOM, off-canvas,
    // for the slide-in animation. So its focus trap and its focus
    // capture/restore are driven off `props.open` changing rather than
    // off mount/unmount, and the trigger element has to be stashed in a
    // signal here instead of a `use_drop` closure.
    let mut mobile_focus_trigger: Signal<Option<crate::platform::dom::FocusToken>> =
        use_signal(|| None);
    let is_open = props.open;
    use_effect(use_reactive!(|is_open| {
        if is_open {
            mobile_focus_trigger.set(Some(crate::platform::dom::capture_focus()));
            crate::platform::dom::focus_by_id(MOBILE_SIDEBAR_ID);
            crate::platform::dom::trap_focus(MOBILE_SIDEBAR_ID);
        } else if let Some(trigger) = mobile_focus_trigger.write().take() {
            trigger.restore();
        }
    }));

    // Outer-level rail collapse. App-root-owned so the choice
    // survives the per-navigation AppLayout re-mount, exactly like the
    // scroll offset and per-section collapse. Only the desktop rail honors
    // it; the mobile drawer is unchanged.
    // SPEC-5.42.4
    let mut rail_collapsed = crate::hooks::use_sidebar_collapsed();
    let collapsed = rail_collapsed.read().0;
    // Expanded keeps today's lg:w-64; collapsed shrinks to a narrow
    // icon-only strip.
    let desktop_width = if collapsed { "lg:w-16" } else { "lg:w-64" };
    let toggle_title = if collapsed {
        "Expand sidebar"
    } else {
        "Collapse sidebar"
    };

    rsx! {
        // Mobile sidebar drawer (full-height, slides in from left).
        // No brand block - the brand lives in the top bar now. The
        // mobile drawer overlaps the top bar so it gets its own close
        // button at the top.
        //
        // When the drawer is CLOSED, it is still in the DOM
        // and rendered off-canvas via `-translate-x-full` for the slide
        // animation. `lg:hidden` removes it from the accessibility tree
        // at the lg+ breakpoint (CSS `display: none`), but on smaller
        // viewports it is still semantically visible - a screen reader
        // tabs through every link, and the user hears the whole menu a
        // second time after the (visible) desktop sidebar at the
        // breakpoint edge. `aria_hidden` ties the AT-visibility to the
        // `open` state too so the drawer is exposed to AT only while
        // the user has actually opened it. Same pattern Material UI's
        // `Drawer` and HeadlessUI's `Dialog.Panel` use.
        aside {
            id: MOBILE_SIDEBAR_ID,
            class: "fixed inset-y-0 left-0 z-50 w-64 bg-surface-2 border-r border-line transform transition-transform duration-300 ease-in-out flex flex-col lg:hidden {mobile_class}",
            tabindex: "-1",
            // SPEC-5.42.2
            aria_hidden: if props.open { "false" } else { "true" },
            role: if props.open { "dialog" },
            aria_modal: if props.open { "true" },
            aria_label: "Navigation",
            onkeydown: move |e: KeyboardEvent| {
                if props.open && e.key() == Key::Named(NamedKey::Escape) {
                    e.stop_propagation();
                    props.onclose.call(());
                }
            },
            div { class: "flex items-center justify-end h-12 px-2",
                button {
                    class: "p-2 text-subtle hover:text-content",
                    aria_label: "Close navigation",
                    title: "Close navigation",
                    onclick: move |_| props.onclose.call(()),
                    XMarkIcon { size: IconSize::Large }
                }
            }
            // Mobile drawer closes on every navigation (its open state
            // lives in the re-mounting AppLayout), so there is no scroll
            // position worth preserving here.
            // SPEC-5.42.1, SPEC-5.42.3
            SidebarContent { persist_scroll: false, collapsed: false }
        }

        // Desktop sidebar - sits below the top bar in the flex column
        // (no fixed positioning needed). The collapse toggle
        // moved out of an in-sidebar row (which left dead space under the
        // top bar) onto a half-circle handle straddling the right border.
        // The sidebar's scrollbar auto-hides like every other pane
        // (clean at rest, grabbable on approach) instead of being hidden outright.
        // The relative wrapper is NOT clipped so the handle can protrude past
        // the border; the aside inside owns the scroll.
        div { class: "relative hidden lg:flex {desktop_width} shrink-0 lg:flex-col transition-[width] duration-200 ease-in-out",
            aside { class: "flex-1 min-h-0 flex flex-col bg-surface-2 border-r border-line overflow-y-auto overscroll-contain",
                SidebarContent { persist_scroll: true, collapsed }
            }
            // Half-circle collapse handle on the right border. The chevron
            // points the way the click moves the rail: right to expand when
            // collapsed, left (rotate-180) to collapse when open.
            button {
                class: "absolute top-1/2 right-0 -translate-y-1/2 translate-x-full z-30 flex h-10 w-5 items-center justify-center rounded-r-full border border-l-0 border-line bg-surface-2 text-subtle shadow-sm hover:text-content focus:outline-none focus-visible:ring-2 focus-visible:ring-accent",
                aria_label: "{toggle_title}",
                // SPEC-5.42.5
                aria_expanded: if collapsed { "false" } else { "true" },
                title: "{toggle_title}",
                onclick: move |_| {
                    let now = rail_collapsed.read().0;
                    rail_collapsed.set(crate::hooks::SidebarCollapsed(!now));
                },
                svg {
                    class: if collapsed { "w-4 h-4" } else { "w-4 h-4 rotate-180" },
                    xmlns: "http://www.w3.org/2000/svg",
                    fill: "none",
                    view_box: "0 0 24 24",
                    stroke_width: "2",
                    stroke: "currentColor",
                    path {
                        stroke_linecap: "round",
                        stroke_linejoin: "round",
                        d: "m8.25 4.5 7.5 7.5-7.5 7.5",
                    }
                }
            }
        }
    }
}

/// DOM id of the mobile sidebar drawer, used to focus the panel when it
/// opens and to scope the Tab trap to it while it is open.
const MOBILE_SIDEBAR_ID: &str = "mokosh-mobile-sidebar";

/// DOM id of the desktop sidebar's scroll container, used to restore and
/// record its scroll offset across re-mounts. Only the
/// persistent desktop instance carries this id, so `getElementById` is
/// unambiguous even though the mobile drawer renders the same component.
// SPEC-5.42.6
const SIDEBAR_NAV_ID: &str = "mokosh-sidebar-nav";

/// Read the current scroll offset of the sidebar nav from the DOM.
///
/// `async` because the desktop has to ask its webview for the
/// value and wait for the answer. The browser answers from the document
/// it is already in, so nothing suspends there.
async fn read_sidebar_scroll() -> Option<i32> {
    crate::platform::dom::scroll_top_async(SIDEBAR_NAV_ID).await
}

/// Restore a previously recorded scroll offset onto the sidebar nav.
fn restore_sidebar_scroll(top: i32) {
    crate::platform::dom::set_scroll_top(SIDEBAR_NAV_ID, top);
}

/// While mokosh-server is unreachable, the sidebar collapses to
/// just the Dashboard entry - every other destination renders the
/// [`crate::components::ContentUnavailable`] "cannot connect" body during an
/// outage, so offering their links only invites dead-end navigation. The
/// Dashboard is the one coherent place to keep the user, matching the
/// "return to dashboard" affordance on the outage page.
///
/// Returns whether the full section list (everything below the always-present
/// Dashboard link) should render. Factored out as a pure function so the
/// down / recovery transitions are unit-testable without a renderer, mirroring
/// [`crate::hooks::classify_remote`].
// SPEC-5.43.1
pub(crate) fn full_nav_visible(server_reachable: bool) -> bool {
    server_reachable
}

#[component]
fn SidebarContent(persist_scroll: bool, collapsed: bool) -> Element {
    // Reading the reachability flag subscribes this sidebar, so it
    // collapses to Dashboard-only the instant the server goes down and
    // restores every section the instant the recovery poll flips the
    // flag back. `use_server_reachable` is `true` on non-`app` builds.
    let show_full_nav = full_nav_visible(crate::hooks::use_server_reachable());

    // Admin-only nav (audit log, SLA management): rendered only for
    // admin/super_admin users (reactive on sign-in). The pages re-check
    // server-side, so this is a UX affordance, not a security boundary.
    let auth = crate::hooks::use_auth();
    // SPEC-5.43.15: affordance only, the server enforces
    let is_admin = auth
        .read()
        .user
        .as_ref()
        .map(|u| u.role.is_admin())
        .unwrap_or(false);

    // The documentation subdomain, if this deploy configured one.
    // Gates the Documentation nav entry below.
    let cfg = crate::modules::oidc::OidcConfig::for_current_origin();
    // Manager+ (manager/admin/super_admin) see the timesheet approvals queue,
    // matching the server's RequireManager gate on approve/reject.
    let can_manage = auth
        .read()
        .user
        .as_ref()
        .map(|u| u.role.can_manage_users())
        .unwrap_or(false);
    // The Tenants nav opens the
    // platform-admin console. The server gates
    // `POST /api/v1/tenants` (and the other tenant-management
    // endpoints) on `RequirePlatformAdmin` (a `typ="platform"` JWT
    // from /platform/login), NOT on `users.role = 'super_admin'`.
    // Gate the nav item on the presence of the platform bearer in
    // sessionStorage so the item only appears once the operator has
    // signed in on the platform plane.
    let is_platform_admin = platform_bearer_present();
    // Teams nav is org-tenants-only per Q4
    // default. Personal tenants (`kind='personal'`, single owner) hide
    // the item entirely; a personal tenant hitting /admin/teams directly
    // sees a ContentUnavailable page.
    let is_org_tenant = auth.read().is_org_tenant();

    // mokosh-contact-login prompt 006: capability gates for the
    // sidebar. Each `use_capability` returns true unconditionally
    // for a staff or platform-admin session, so the pre-pivot nav
    // shape for those personas is preserved; only a contact
    // session gets a trimmed sidebar based on their `caps` claim.
    // `STAFF_ONLY` is the client-side sentinel for entries no
    // contact ever sees (see `hooks::capabilities`).
    // SPEC-5.43.2
    let show_dashboard = crate::hooks::capabilities::use_any_capability(&[
        "tickets:read",
        "invoices:read",
        "quotes:read",
    ]);

    // SPEC-5.43.3
    let show_time_entries =
        crate::hooks::capabilities::use_capability(crate::hooks::capabilities::STAFF_ONLY);
    let show_timesheets =
        crate::hooks::capabilities::use_capability(crate::hooks::capabilities::STAFF_ONLY);
    // The two timesheet entries follow the tenant's module flag
    // the way the server does (every timesheet route 404s with it off), so
    // a switched-off feature is not listed. Off until the flags are known.
    // SPEC-5.43.6
    let timesheets_on = crate::hooks::modules::use_module_enabled("timesheets");
    let show_projects = crate::hooks::capabilities::use_capability("projects:read");
    let show_companies =
        crate::hooks::capabilities::use_capability(crate::hooks::capabilities::STAFF_ONLY);
    let show_contacts =
        crate::hooks::capabilities::use_capability(crate::hooks::capabilities::STAFF_ONLY);
    let show_calendar =
        crate::hooks::capabilities::use_capability(crate::hooks::capabilities::STAFF_ONLY);
    let show_dispatch =
        crate::hooks::capabilities::use_capability(crate::hooks::capabilities::STAFF_ONLY);
    let show_scheduling_templates =
        crate::hooks::capabilities::use_capability(crate::hooks::capabilities::STAFF_ONLY);
    // Contracts, Quotes and Invoices stay listed for a customer
    // who cannot read them, and lead to a page that says so and offers to ask.
    // Hiding them was the dead end: a customer emailed an invoice who finds no
    // Invoices section at all cannot tell a portal that will not show them
    // something from a portal that is broken, and has nowhere to ask. These
    // three are the areas with that explained state; the rest stay trimmed.
    let portal_contact = crate::hooks::fetch::api::has_contact_session();
    // Tickets joins the three above. The built-in Billing Contact
    // role holds no ticket capability, so hiding the entry left the person
    // who pays a customer's invoices with no visible way to report a problem;
    // the page now explains the gap and offers to ask. Projects and Assets
    // stay trimmed on purpose: most customers never need them, and a locked
    // tab in every customer's sidebar invites requests nobody wants.
    // SPEC-5.43.4
    let show_tickets = crate::hooks::capabilities::use_capability("tickets:read") || portal_contact;
    let show_contracts =
        crate::hooks::capabilities::use_capability("contracts:read") || portal_contact;
    let show_quotes = crate::hooks::capabilities::use_capability("quotes:read") || portal_contact;
    let show_rate_cards =
        crate::hooks::capabilities::use_capability(crate::hooks::capabilities::STAFF_ONLY);
    let show_invoices =
        crate::hooks::capabilities::use_capability("invoices:read") || portal_contact;
    let show_payments =
        crate::hooks::capabilities::use_capability(crate::hooks::capabilities::STAFF_ONLY);
    // SPEC-5.43.5
    let show_assets = crate::hooks::capabilities::use_capability("assets:read");
    let show_kb = crate::hooks::capabilities::use_capability("kb:read");
    let show_reports =
        crate::hooks::capabilities::use_capability(crate::hooks::capabilities::STAFF_ONLY);
    // Contact-plane sidebar entry for the portal branding
    // editor. `use_capability` staff-bypasses to true, but staff have
    // their own edit surface (Settings > Portal Branding for the
    // tenant defaults, Company detail > Portal branding for a
    // specific Company) and hitting the contact-only endpoint would
    // fail closed for them, so combine the cap check with a
    // has-contact-session guard so this entry only surfaces for a
    // portal admin.
    // SPEC-5.43.7
    let branding_link_visible = {
        #[cfg(feature = "web")]
        {
            crate::hooks::fetch::api::has_contact_session()
                && crate::hooks::capabilities::use_capability("settings:manage_company_branding")
        }
        #[cfg(not(feature = "web"))]
        {
            false
        }
    };
    // Contact sessions only, whatever they hold. See the entry.
    // SPEC-5.43.8
    let payment_methods_link_visible = {
        #[cfg(feature = "web")]
        {
            crate::hooks::fetch::api::has_contact_session()
        }
        #[cfg(not(feature = "web"))]
        {
            false
        }
    };
    // A contact holding `approvals:decide` gets a
    // Service Desk entry to the queue of approvals addressed to it. The
    // same contact-session AND cap shape as the branding link: staff
    // reach the queue through the top-bar badge and their navigation
    // does not change.
    // SPEC-5.43.9
    let contact_approvals_visible = {
        #[cfg(feature = "web")]
        {
            crate::hooks::fetch::api::has_contact_session()
                && crate::hooks::capabilities::use_capability("approvals:decide")
        }
        #[cfg(not(feature = "web"))]
        {
            false
        }
    };
    // Any Service Desk / Projects / CRM / Operations section header
    // vanishes when every item under it is gated out for a contact.
    // Precomputed so the `if` right around the `NavSection` renders
    // no header for a contact whose caps are empty for that group.
    // SPEC-5.43.11
    let show_service_desk_section = show_tickets
        || show_time_entries
        || show_timesheets
        || can_manage
        || contact_approvals_visible;
    let show_projects_section = show_projects;
    let show_crm_section = show_companies || show_contacts;
    let show_operations_section = show_calendar || show_dispatch || show_scheduling_templates;
    let show_billing_section =
        show_contracts || show_quotes || show_rate_cards || show_invoices || show_payments;
    let show_assets_section = show_assets;
    let show_knowledge_section = show_kb;
    let show_analytics_section = show_reports;

    // The Credit Notes entry matches the server's finance gate
    // (super_admin / admin / finance). Its Invoices and Payments siblings are
    // not gated today and render a locked state on the page instead; aligning
    // them is filed separately.
    // SPEC-5.43.12
    let has_finance = auth
        .read()
        .user
        .as_ref()
        .map(|u| u.role.can_manage_billing())
        .unwrap_or(false);

    // App-root-owned scroll offset that survives the
    // AppLayout re-mount on each navigation. Only the persistent desktop
    // sidebar (`persist_scroll`) reads/writes it; the mobile drawer
    // closes on nav so it has nothing to preserve.
    let mut sidebar_scroll = crate::hooks::use_sidebar_scroll();
    // Carry the id only on the persistent instance so the two SidebarContent
    // mounts (mobile + desktop) never share a DOM id.
    // SPEC-5.42.6
    let nav_id = if persist_scroll { SIDEBAR_NAV_ID } else { "" };

    rsx! {
        div { class: "flex flex-col flex-1 min-h-0",
            // The nav itself is the scroll container (flex-1 + min-h-0 +
            // overflow-y-auto) so the nav list scrolls when it is taller
            // than the sidebar - notably in the mobile drawer, whose
            // `aside` has no overflow of its own, where the lower groups
            // (Analytics / Admin) were otherwise unreachable. The footer
            // below stays pinned.
            nav {
                id: nav_id,
                // Collapsed: tighter horizontal padding so icons center in the
                // narrow strip; expanded keeps the original px-2.
                // Collapsed: flex column that keeps today's tight gap-0.5 as the
                // floor and uses justify-between to spread the icons across any
                // spare height. When the rail overflows, space-between degrades to
                // flex-start (no top clipping) so it just scrolls at the minimum
                // density. Expanded keeps the original block + space-y-1.
                class: if collapsed { "flex-1 min-h-0 overflow-y-auto overscroll-contain flex flex-col justify-between gap-0.5 px-1 pt-1 pb-2" } else { "flex-1 min-h-0 overflow-y-auto overscroll-contain px-2 pt-1 pb-4 space-y-1" },
                // On mount of the persistent desktop sidebar, jump straight
                // to the offset recorded before the last navigation so the
                // re-mount is invisible. `peek` so reading it here never
                // subscribes this component to its own scroll writes.
                // SPEC-5.42.7
                onmounted: move |_| {
                    if persist_scroll {
                        let top = sidebar_scroll.peek().0;
                        if top != 0 {
                            restore_sidebar_scroll(top);
                        }
                    }
                },
                // Record every scroll so the next re-mount can restore it.
                // SPEC-5.42.7
                onscroll: move |_| async move {
                    if persist_scroll {
                        if let Some(top) = read_sidebar_scroll().await {
                            sidebar_scroll.set(crate::hooks::SidebarScroll(top));
                        }
                    }
                },
                if show_dashboard {
                    NavItem { to: Route::Dashboard {}, icon: rsx!(HomeIcon {}), label: "Dashboard", collapsed }
                }
                // Direct sidebar entry for the contact-plane
                // portal branding editor. Rendered ABOVE the
                // `show_full_nav` gate so it stays reachable during
                // a network wobble, and OUTSIDE the admin-only Admin
                // section (contacts never see that block). The
                // `branding_link_visible` predicate combines the
                // `settings:manage_company_branding` capability with
                // `has_contact_session()` so staff (whose
                // `use_capability` staff-bypasses to true) do NOT
                // see the entry - they have their own Settings >
                // Portal Branding tile for tenant defaults + the
                // Company detail card for per-Company overrides.
                if branding_link_visible {
                    NavItem { to: Route::ContactPortalBranding {}, icon: rsx!(PhotoIcon {}), label: "Portal Branding", collapsed }
                }
                // Nothing linked to Payment Methods, so
                // a customer reached it only by typing its URL - including
                // one who holds the capability the page was built for. Shown
                // to every contact session, not only to a holder: a hidden
                // entry is a dead end, and the page answers a contact without
                // the capability with the explained state and Ask for access.
                // Staff never see it, for the reason the branding
                // entry above states.
                if payment_methods_link_visible {
                    NavItem { to: Route::ContactPaymentMethods {}, icon: rsx!(WalletIcon {}), label: "Payment Methods", collapsed }
                }

                // Surface the docs subdomain in the main menu, not
                // buried under Applications. External link (new tab), shown
                // only when a docs base is configured.
                // SPEC-5.43.10
                if cfg.has_docs() {
                    DocsNavItem { href: cfg.docs_url(""), collapsed }
                }

            // Every section below is hidden while the server is
            // unreachable, leaving Dashboard as the only navigable
            // destination. The links return the instant the recovery poll
            // marks the server reachable again.
            // SPEC-5.43.1
            if show_full_nav {

            if show_service_desk_section {
                // SPEC-5.44.1, SPEC-5.44.2: section order and items
                NavSection { title: "Service Desk", rail_collapsed: collapsed, color: SectionColor::Blue,
                    if show_tickets {
                        NavItem { to: Route::TicketList {}, icon: rsx!(TicketIcon {}), label: "Tickets", collapsed }
                    }
                    if show_time_entries {
                        NavItem { to: Route::TimeEntryList {}, icon: rsx!(ClockIcon {}), label: "Time Entries", collapsed }
                    }
                    if show_timesheets && timesheets_on {
                        NavItem { to: Route::Timesheets {}, icon: rsx!(TableCellsIcon {}), label: "Timesheets", collapsed }
                    }
                    if can_manage && timesheets_on {
                        NavItem { to: Route::TimesheetApprovals {}, icon: rsx!(DocumentCheckIcon {}), label: "Timesheet Approvals", collapsed }
                    }
                    if contact_approvals_visible {
                        NavItem { to: Route::Approvals {}, icon: rsx!(ChecklistIcon {}), label: "My Approvals", collapsed }
                    }
                }
            }

            if show_projects_section {
                NavSection { title: "Projects", rail_collapsed: collapsed, color: SectionColor::Indigo,
                    if show_projects {
                        NavItem { to: Route::ProjectList {}, icon: rsx!(FolderIcon {}), label: "Projects", collapsed }
                    }
                }
            }

            if show_crm_section {
                NavSection { title: "CRM", rail_collapsed: collapsed, color: SectionColor::Cyan,
                    if show_companies {
                        NavItem { to: Route::CompanyList {}, icon: rsx!(BuildingIcon {}), label: "Companies", collapsed }
                    }
                    if show_contacts {
                        NavItem { to: Route::ContactList {}, icon: rsx!(UsersIcon {}), label: "Contacts", collapsed }
                    }
                }
            }

            if show_operations_section {
                NavSection { title: "Operations", rail_collapsed: collapsed, color: SectionColor::Emerald,
                    if show_calendar {
                        NavItem { to: Route::Calendar {}, icon: rsx!(CalendarIcon {}), label: "Calendar", collapsed }
                    }
                    if show_dispatch {
                        NavItem { to: Route::DispatchBoard {}, icon: rsx!(TruckIcon {}), label: "Dispatch", collapsed }
                    }
                    if show_scheduling_templates {
                        NavItem { to: Route::SchedulingTemplates {}, icon: rsx!(SwatchIcon {}), label: "Scheduling Templates", collapsed }
                    }
                }
            }

            if show_billing_section {
                NavSection { title: "Contracts & Billing", rail_collapsed: collapsed, color: SectionColor::Amber,
                    if show_contracts {
                        NavItem { to: Route::ContractList {}, icon: rsx!(ScaleIcon {}), label: "Contracts", collapsed }
                    }
                    if show_quotes {
                        NavItem { to: Route::QuoteList {}, icon: rsx!(DocumentIcon {}), label: "Quotes", collapsed }
                    }
                    if show_rate_cards {
                        NavItem { to: Route::RateCardList {}, icon: rsx!(TagIcon {}), label: "Rate Cards", collapsed }
                    }
                    if show_invoices {
                        NavItem { to: Route::InvoiceList {}, icon: rsx!(CurrencyIcon {}), label: "Invoices", collapsed }
                    }
                    if show_payments {
                        NavItem { to: Route::PaymentList {}, icon: rsx!(CreditCardIcon {}), label: "Payments", collapsed }
                    }
                    // Credit Notes + Statements are
                    // both finance-only reads, so gate them on the same
                    // has_finance check the server enforces (super_admin /
                    // admin / finance). Merged from origin/main; the
                    // surrounding cap-driven `show_*` structure is the
                    // contact-login-side layout.
                    if has_finance {
                        // Payables, beside receivables and behind
                        // the same finance gate the server enforces on
                        // `/bills`.
                        NavItem { to: Route::BillList {}, icon: rsx!(BanknotesIcon {}), label: "Bills", collapsed }
                        // Claims sit beside bills because both are
                        // money going out, and behind the same finance gate the
                        // server enforces on `/expenses`.
                        NavItem { to: Route::ExpenseList {}, icon: rsx!(ReceiptPercentIcon {}), label: "Expense Claims", collapsed }
                        NavItem { to: Route::CreditNoteList {}, icon: rsx!(ReceiptRefundIcon {}), label: "Credit Notes", collapsed }
                        NavItem { to: Route::Statement {}, icon: rsx!(DocumentTextIcon {}), label: "Statements", collapsed }
                    }
                }
            }

            if show_assets_section {
                NavSection { title: "Assets", rail_collapsed: collapsed, color: SectionColor::Teal,
                    if show_assets {
                        NavItem { to: Route::AssetList {}, icon: rsx!(ServerIcon {}), label: "Assets", collapsed }
                    }
                }
            }

            if show_knowledge_section {
                NavSection { title: "Knowledge", rail_collapsed: collapsed, color: SectionColor::Fuchsia,
                    if show_kb {
                        NavItem { to: Route::KBHome {}, icon: rsx!(BookIcon {}), label: "Knowledge Base", collapsed }
                    }
                }
            }

            if show_analytics_section {
                NavSection { title: "Analytics", rail_collapsed: collapsed, color: SectionColor::Rose,
                    if show_reports {
                        NavItem { to: Route::Reports {}, icon: rsx!(ChartIcon {}), label: "Reports", collapsed }
                    }
                }
            }

            // The platform super-admin has its
            // OWN nav section (Tenants) that renders whenever a
            // mokosh-contact-login: the "Platform" sidebar section
            // retired. Its sole child was `TenantsNavItem`, which the
            // Clients-tab retirement earlier in this branch had
            // already stubbed to a no-op (`rsx!{}`), leaving an empty
            // "PLATFORM" section header rendering for a platform-
            // admin visitor. The tenant management surface itself is
            // gone with the Clients-tab retirement; a platform admin
            // uses the Admin section widening on the block below
            // (`is_admin || is_platform_admin`) to reach Teams /
            // Invitations / Audit Log / Request Forms / SLA /
            // Settings, which is the whole persona-scoped surface
            // they still own.

            // Tenant-scoped admin surface (Teams, Invitations, Audit
            // Log, Request Forms, SLA, Settings). Renders when
            // EITHER the signed-in `users` row carries an admin-ish
            // role OR the caller holds a platform bearer.
            //
            // Originally the mokosh super-admin was a
            // `users.role='super_admin'` row and these items were
            // part of their nav; later the persona moved into
            // `platform_admins` and the super-admin's tenant users
            // row was deleted by migration 133, which hid the whole
            // section for a pure platform admin. Adding the
            // platform-admin gate here restores that visibility so
            // the operator sees the full super-admin surface they
            // had before the split.
            //
            // Individual items behind here still call tenant-scoped
            // endpoints that authenticate against the tenant
            // `AuthContext`, not the platform bearer. A pure platform
            // admin who does not also hold a tenant admin users row
            // will see the items but may hit an "auth required"
            // screen after navigating. Teaching each admin route to
            // accept a platform bearer (mirroring the
            // `TenantOrPlatformCaller` pattern already on the 5
            // dual-check tenant handlers) is tracked separately.
            // SPEC-5.43.13
            if is_admin || is_platform_admin {
                NavSection { title: "Admin", rail_collapsed: collapsed, color: SectionColor::Violet,
                    // Unified Members nav. Was `TeamsNavItem` pointing
                    // at `/admin/teams`; the Teams route is now a
                    // redirect stub and the full roster + sharing +
                    // teams surface lives at `/settings/members`. Org
                    // tenants only.
                    // SPEC-5.43.13, SPEC-5.44.3
                    MembersNavItem { visible: is_org_tenant, collapsed }
                    NavItem { to: Route::Invitations {}, icon: rsx!(MailIcon {}), label: "Invitations", collapsed }
                    // "Logs" groups every log-flavoured destination
                    // under one dropdown so the section reads at a glance and
                    // a future error-logs page lands next to Audit Log rather
                    // than a second flat item. Audit Log is the only child
                    // for now.
                    // SPEC-5.44.3
                    NavSubcategory {
                        title: "Logs".to_string(),
                        icon: rsx!(ClipboardDocumentListIcon {}),
                        rail_collapsed: collapsed,
                        NavItem { to: Route::AuditLog {}, icon: rsx!(ClipboardDocumentListIcon {}), label: "Audit Log", collapsed }
                    }
                    NavItem { to: Route::FormsBuilder {}, icon: rsx!(InboxArrowDownIcon {}), label: "Request Forms", collapsed }
                    NavItem { to: Route::SlaManagement {}, icon: rsx!(ShieldCheckIcon {}), label: "SLA Management", collapsed }
                    // Single entry into the centralized Settings hub.
                    NavItem { to: Route::SettingsHome {}, icon: rsx!(CogIcon {}), label: "Settings", collapsed }
                }
            }

            // The platform admin's own account page (password +
            // MFA on the `platform_admins` credential, distinct from the
            // Admin section above which is tenant-scoped). Gated solely on
            // holding a platform bearer, independent of `is_admin`, since a
            // pure platform admin with no tenant `users` row still owns this
            // account.
            // SPEC-5.43.14
            if is_platform_admin {
                NavSection { title: "Platform", rail_collapsed: collapsed, color: SectionColor::Sky,
                    NavItem { to: Route::PlatformAccount {}, icon: rsx!(UserCircleIcon {}), label: "Platform Account", collapsed }
                }
            }

            }

            }
            // Hide the build-info line in the narrow collapsed strip: it
            // wraps illegibly at lg:w-16. It returns when the rail expands.
            if !collapsed {
                // SPEC-5.42.8
                VersionFooter {}
            }
        }
    }
}

/// Compact version indicator in the layout footer. Shows the release version
/// alone and links through to System Status, which carries the full
/// build metadata - commit hash and build date for both the client and the API.
/// David's call on the 2026-07-31 standup: the version number is the part useful
/// to a general user (and the fastest way to confirm which build someone is on),
/// while the build detail belongs on the status page, its agreed single home -
/// so it is moved there rather than duplicated into a footer tooltip.
///
/// also carries a Documentation link when `cfg.has_docs()` is
/// true, so a docs subdomain configured on the deployment reaches every
/// authenticated page from the footer as well as the sidebar's
/// `DocsNavItem`. Both surfaces read the same predicate, so an unset
/// docs URL hides both - which is what an operator on a deploy with no
/// docs site should see, rather than a dead link.
#[component]
fn VersionFooter() -> Element {
    use crate::utils::version::VERSION;
    let cfg = crate::modules::oidc::OidcConfig::for_current_origin();
    // SPEC-5.49.7
    let docs_href = cfg.has_docs().then(|| cfg.docs_url(""));
    rsx! {
        p {
            class: "px-3 py-2 text-xs text-muted text-center space-x-3",
            Link {
                to: Route::SystemStatus {},
                class: "hover:text-content transition-colors",
                title: "View system status and build details",
                // SPEC-5.49.6
                "v{VERSION}"
            }
            if let Some(href) = docs_href {
                span { class: "text-line", aria_hidden: "true", "·" }
                a {
                    href: "{href}",
                    target: "_blank",
                    rel: "noopener noreferrer",
                    class: "hover:text-content transition-colors",
                    title: "Open the documentation",
                    "Documentation"
                }
            }
        }
    }
}

/// The accent hue for the category a [`NavItem`] sits in.
/// Provided by the enclosing [`NavSection`] and consumed by [`NavItem`] to
/// tint its icon, so a whole category reads as one color family (Google
/// Cloud console style) applied as an accent - the icon and the section
/// header - rather than flooding the row. A newtype so it never collides
/// with any other `SectionColor` placed in context.
#[derive(Clone, Copy, PartialEq)]
struct NavCategoryColor(SectionColor);

/// Collapsible navigation section. Header is a clickable button with a
/// chevron that toggles the children's visibility. Open/closed state is
/// keyed by section title and lives in App-root context, so it persists
/// across SPA route changes (each navigation re-mounts AppLayout, but
/// the context signal sits at App level).
#[derive(Props, Clone, PartialEq)]
struct NavSectionProps {
    title: String,
    /// This category's accent hue. Colors the section header and
    /// is handed down to each child [`NavItem`] via context to tint its
    /// icon.
    // SPEC-5.44.4
    color: SectionColor,
    /// When the WHOLE rail is collapsed to the icon-only strip,
    /// the section header (title + per-section chevron) is hidden and the
    /// child icons render directly, since there is no room for the title and
    /// the per-section toggle is unreachable in the narrow strip. Defaults
    /// to false so the mobile drawer and expanded desktop rail keep the
    /// existing two-level header.
    #[props(default)]
    rail_collapsed: bool,
    children: Element,
}

#[component]
fn NavSection(props: NavSectionProps) -> Element {
    let mut state = crate::hooks::use_sidebar_state();
    // Hand this category's hue down to every child NavItem so its
    // icon is tinted with the category color. Provided unconditionally (a
    // hook) before any early return, so the collapsed-rail branch below
    // still colors its icons.
    use_context_provider(|| NavCategoryColor(props.color));
    let title = props.title.clone();
    // SPEC-5.42.9
    let collapsed = crate::hooks::is_section_collapsed(&state.read(), &title);

    // Outer rail collapsed: drop the section header entirely and show the
    // child icons. The inner per-section collapse state is preserved (we
    // never touch it here) so re-expanding the rail restores each section's
    // prior open/closed state.
    // SPEC-5.42.8, SPEC-5.42.9
    if props.rail_collapsed {
        // `display: contents` so this section's icons become
        // direct flex children of the nav. That lets the nav's
        // justify-between distribute every icon with one consistent gap
        // instead of spacing the section groups apart.
        return rsx! {
            div { class: "contents",
                {props.children}
            }
        };
    }

    let toggle_title = title.clone();
    // SPEC-5.42.10
    let toggle = move |_| {
        let mut s = state.write();
        let new_value = !s.collapsed.get(&toggle_title).copied().unwrap_or(false);
        s.collapsed.insert(toggle_title.clone(), new_value);
    };

    // Tint the header label with the category hue (accent), with a
    // lighter dark-mode shade. Hover still lifts to the primary content color
    // so the toggle affordance stays obvious.
    // SPEC-5.44.4
    let header_color = props.color.heading_class();

    rsx! {
        div { class: "pt-4",
            button {
                class: "w-full flex items-center justify-between px-3 py-1 text-xs font-semibold {header_color} uppercase tracking-wider hover:text-content focus:outline-none",
                // SPEC-5.42.10
                aria_expanded: if collapsed { "false" } else { "true" },
                onclick: toggle,
                span { "{props.title}" }
                // Chevron: pointing down when expanded, right when
                // collapsed. Keeps the affordance unambiguous.
                if collapsed {
                    ChevronRightIcon { size: IconSize::Small, class: "text-muted".to_string() }
                } else {
                    ChevronDownIcon { size: IconSize::Small, class: "text-muted".to_string() }
                }
            }
            if !collapsed {
                div { class: "mt-1 space-y-1",
                    {props.children}
                }
            }
        }
    }
}

/// Navigation item
#[derive(Props, Clone, PartialEq)]
struct NavItemProps {
    to: Route,
    // SPEC-5.44.6: guarded by a source-scan test
    icon: Element,
    label: String,
    /// Render as an icon-only link (label hidden, label moved to
    /// the `title` tooltip) when the whole rail is collapsed. Defaults to
    /// false so the mobile drawer and expanded desktop rail show full labels.
    #[props(default)]
    collapsed: bool,
}

/// Map a route to the nav list it lives under, so a detail page keeps its
/// parent section highlighted. Routes without a list parent map to
/// themselves, preserving exact-match highlighting for top-level pages.
// SPEC-5.44.8
fn section_route(route: &Route) -> Route {
    match route {
        Route::TicketDetail { .. } => Route::TicketList {},
        Route::ProjectDetail { .. } => Route::ProjectList {},
        Route::CompanyDetail { .. } => Route::CompanyList {},
        Route::ContactDetail { .. } => Route::ContactList {},
        Route::ContractDetail { .. } => Route::ContractList {},
        // Quote detail / editor keep the Quotes item highlighted.
        Route::QuoteDetail { .. } => Route::QuoteList {},
        Route::QuoteEdit { .. } => Route::QuoteList {},
        Route::QuoteNew { .. } => Route::QuoteList {},
        Route::RateCardDetail { .. } => Route::RateCardList {},
        // `/rate-cards/new` renders the list page with the create modal open,
        // so it stays under the Rate Cards section.
        Route::RateCardNew { .. } => Route::RateCardList {},
        Route::InvoiceDetail { .. } => Route::InvoiceList {},
        Route::CreditNoteDetail { .. } => Route::CreditNoteList {},
        Route::AssetDetail { .. } => Route::AssetList {},
        Route::KBArticleDetail { .. } => Route::KBHome {},
        Route::ReportDetail { .. } => Route::Reports {},
        other => other.clone(),
    }
}

#[component]
fn NavItem(props: NavItemProps) -> Element {
    // Highlight the item whose `to` matches the current route, treating a
    // detail page as its parent list so e.g. RateCardDetail keeps
    // "Rate Cards" highlighted.
    let current_route: Route = use_route();
    // SPEC-5.44.7
    let is_active = section_route(&current_route) == props.to;

    // Tint the icon with the enclosing category's accent hue
    // (provided by NavSection). Items rendered outside any NavSection
    // (Dashboard) have no NavCategoryColor in context, so they fall back to
    // the neutral subtle icon that lifts to the content color on hover.
    // SPEC-5.44.5
    let icon_color = try_use_context::<NavCategoryColor>()
        .map(|c| c.0.heading_class())
        .unwrap_or("text-subtle group-hover:text-content");

    // Collapsed rail: icon-only link, centered in the narrow strip, with the
    // label exposed as a `title` tooltip for discoverability (AC4). The link
    // stays a working router `Link` so navigation works from the strip.
    // SPEC-5.44.9
    if props.collapsed {
        let class = if is_active {
            "group flex items-center justify-center px-2 py-1 rounded-md bg-surface text-content border-l-2 border-accent"
        } else {
            "group flex items-center justify-center px-2 py-1 rounded-md text-muted hover:bg-surface hover:text-content"
        };
        return rsx! {
            Link {
                to: props.to,
                class: "{class}",
                title: "{props.label}",
                aria_label: "{props.label}",
                span { class: "{icon_color}",
                    {props.icon}
                }
            }
        };
    }

    let class = if is_active {
        "group flex items-center px-3 py-2 text-sm font-medium rounded-md bg-surface text-content border-l-2 border-accent"
    } else {
        "group flex items-center px-3 py-2 text-sm font-medium rounded-md text-muted hover:bg-surface hover:text-content"
    };

    rsx! {
        Link {
            // SPEC-5.44.10
            to: props.to,
            class: "{class}",
            span { class: "mr-3 {icon_color}",
                {props.icon}
            }
            "{props.label}"
        }
    }
}

/// nested collapsible dropdown category inside a [`NavSection`].
///
/// A second collapse level: click "Logs" to reveal audit logs (and later,
/// error logs) rather than adding indented always-visible sub-items, which
/// Vas rejected as looking inconsistent. The dropdown reads and writes the
/// same `use_sidebar_state()` map [`NavSection`] uses, prefixing its key
/// with `subcategory:` so a top-level section and a nested subcategory
/// cannot collide over the same title, and so a future rename of one does
/// not silently unhide the other.
///
/// Skips rendering entirely when the enclosing rail is collapsed (the
/// icon-only strip has no room for a title + chevron, and the child
/// icons are already rendered directly by NavSection's `display: contents`
/// branch), which means every child NavItem must be discoverable ALSO
/// through its own icon in the collapsed rail. Today Audit Log is the
/// only child, so the collapsed rail keeps it visible.
#[derive(Props, Clone, PartialEq)]
struct NavSubcategoryProps {
    /// Section label (e.g. "Logs"). Also the state key, prefixed with
    /// `subcategory:` before it hits the sidebar state map.
    title: String,
    /// The section icon, rendered at the left of the header row.
    icon: Element,
    /// Skip rendering when the whole rail is collapsed.
    /// The child NavItems still render directly through NavSection's
    /// `display: contents` branch, so their own icon-only strips stay
    /// reachable in the narrow rail.
    #[props(default)]
    rail_collapsed: bool,
    children: Element,
}

#[component]
fn NavSubcategory(props: NavSubcategoryProps) -> Element {
    let mut state = crate::hooks::use_sidebar_state();
    // Prefix the state key so a section and a nested subcategory sharing a
    // title cannot collide (unlikely today, but the map is shared).
    // SPEC-5.42.11
    let state_key = format!("subcategory:{}", props.title);
    // Default OPEN, mirroring NavSection: a first-time visitor sees every
    // navigable destination without having to hunt for it.
    let collapsed = state
        .read()
        .collapsed
        .get(&state_key)
        .copied()
        .unwrap_or(false);

    // Rail collapsed: the parent NavSection already switched to
    // `display: contents`, so the child NavItems below are being rendered
    // as direct flex children of the nav; do the same here so the
    // grouping is invisible in the collapsed strip.
    if props.rail_collapsed {
        return rsx! {
            div { class: "contents",
                {props.children}
            }
        };
    }

    let icon_color = try_use_context::<NavCategoryColor>()
        .map(|c| c.0.heading_class())
        .unwrap_or("text-subtle");
    let toggle_key = state_key.clone();
    let toggle = move |_| {
        let mut s = state.write();
        let new_value = !s.collapsed.get(&toggle_key).copied().unwrap_or(false);
        s.collapsed.insert(toggle_key.clone(), new_value);
    };

    rsx! {
        div { class: "flex flex-col",
            button {
                r#type: "button",
                class: "group flex items-center px-3 py-2 text-sm font-medium rounded-md text-muted hover:bg-surface hover:text-content w-full",
                // SPEC-5.42.11
                aria_expanded: if collapsed { "false" } else { "true" },
                onclick: toggle,
                span { class: "mr-3 {icon_color}",
                    {props.icon}
                }
                span { class: "flex-1 text-left", "{props.title}" }
                if collapsed {
                    ChevronRightIcon { size: IconSize::Small, class: "text-muted".to_string() }
                } else {
                    ChevronDownIcon { size: IconSize::Small, class: "text-muted".to_string() }
                }
            }
            if !collapsed {
                // children indent one level so the nesting reads
                // at a glance. The indent lives here rather than on each
                // child NavItem so the pattern stays "one subcategory,
                // one indent" and a caller cannot forget it.
                div { class: "ml-4 mt-1 space-y-1",
                    {props.children}
                }
            }
        }
    }
}

// mokosh-contact-login: the `TenantsNavItem` (and its
// `TenantsNavItemProps`) retired alongside the "Platform" sidebar
// section above. It was already a no-op after the Clients-tab
// retirement (prompt 001) and had no live callers on this branch.

/// The unified Members nav item. Was `TeamsNavItem`
/// pointing at `/admin/teams`; the Teams route is now a redirect stub
/// (phase 2) and the full roster + sharing + invitations surface lives
/// at `/settings/members`. Cfg-gated on `multi-tenant` so a
/// `single-tenant` build does not need to know `Route::MembersPage`
/// exists (the retired `TenantsNavItem` used the same pattern before it
/// went away with the Platform section).
#[derive(Props, Clone, PartialEq)]
struct MembersNavItemProps {
    visible: bool,
    collapsed: bool,
}

#[cfg(feature = "multi-tenant")]
#[component]
fn MembersNavItem(props: MembersNavItemProps) -> Element {
    // SPEC-5.43.13
    let MembersNavItemProps { visible, collapsed } = props;
    if !visible {
        return rsx! {};
    }
    rsx! {
        NavItem { to: Route::MembersPage { tab: "people".to_string() }, icon: rsx!(UserGroupIcon {}), label: "Members", collapsed }
    }
}

#[cfg(not(feature = "multi-tenant"))]
#[component]
fn MembersNavItem(props: MembersNavItemProps) -> Element {
    let _ = props;
    rsx! {}
}

/// The sidebar's Documentation entry. `NavItem` is an internal
/// router `Link`; this is its visual twin for an off-site link (the docs
/// subdomain), so it opens in a new tab and carries no active state.
#[component]
// SPEC-5.43.10
fn DocsNavItem(href: String, collapsed: bool) -> Element {
    let icon_color = "text-subtle group-hover:text-content";
    if collapsed {
        return rsx! {
            a {
                href: "{href}",
                target: "_blank",
                rel: "noopener noreferrer",
                class: "group flex items-center justify-center px-2 py-1 rounded-md text-muted hover:bg-surface hover:text-content",
                title: "Documentation",
                aria_label: "Documentation",
                span { class: "{icon_color}", InformationIcon {} }
            }
        };
    }
    rsx! {
        a {
            href: "{href}",
            target: "_blank",
            rel: "noopener noreferrer",
            class: "group flex items-center px-3 py-2 text-sm font-medium rounded-md text-muted hover:bg-surface hover:text-content",
            span { class: "mr-3 {icon_color}", InformationIcon {} }
            "Documentation"
        }
    }
}

/// Persistent top bar.
///
/// Brand sits on the left, occupying the same column-width as the
/// sidebar below (lg:w-64) so the visual L of brand + sidebar feels
/// continuous. Page title middle, search + notifications + user menu
/// right. Single h-16 strip across the full viewport width.
#[derive(Props, Clone, PartialEq)]
pub struct TopBarProps {
    on_menu_click: EventHandler<()>,
}

#[component]
pub fn TopBar(props: TopBarProps) -> Element {
    // The global search calls `/api/v1/search`, which is
    // staff-only on the server (it indexes tickets, contacts and
    // companies, CRM entities a contact must not enumerate), so a
    // contact session never sees the box; every keystroke would be a
    // 401. Same `STAFF_ONLY` sentinel as the CRM and reports nav.
    // SPEC-5.45.5, SPEC-5.45.6
    let show_search =
        crate::hooks::capabilities::use_capability(crate::hooks::capabilities::STAFF_ONLY);
    let auth = crate::hooks::use_auth();
    // SPEC-5.45.2
    let active_org = auth.read().active_org_name().map(str::to_string);
    // The page title lives in a shared signal each page sets via
    // use_page_title. Reading it HERE (in TopBar, a child of AppShell) rather
    // than in AppShell means a title change re-renders only the top bar, not
    // the Outlet/page - so a page and its ContentUnavailable / PermissionRequired
    // branch can both call use_page_title without fighting into a render loop.
    // SPEC-5.45.3
    let title = use_current_page_title().read().0.clone();
    // The deployment's brand, from runtime config, so an
    // operator renames the tab and the wordmark without a rebuild.
    let brand = crate::branding::product_name();
    let logo = crate::branding::logo_src();
    // Keep document.title in sync. The loading placeholder
    // ("Loading…", U+2026) reads as "no title yet" so the tab shows a clean
    // brand name until the real title arrives. The
    // ASCII spelling was dropped; scripts/check-ellipsis-glyph.sh keeps it gone.
    #[cfg(feature = "app")]
    {
        // SPEC-5.45.4
        let t = title.trim();
        let next = if t.is_empty() || t == "Loading…" {
            brand.clone()
        } else {
            format!("{} | {}", t, brand)
        };
        // `platform::dom` sets `document.title` in the browser
        // and the OS window title on the desktop, so the operator's brand
        // name reaches the window frame too.
        crate::platform::dom::set_title(&next);
    }
    rsx! {
        // SPEC-5.45.1
        header { class: "h-16 flex items-center bg-surface-2 border-b border-line shrink-0 z-20",
            // Brand block - same width as the sidebar below it.
            // Includes the mobile hamburger so the brand area also opens
            // the drawer on small screens.
            div { class: "flex items-center h-full lg:w-64 px-4 lg:px-6",
                button {
                    class: "lg:hidden p-2 mr-2 rounded-md text-subtle hover:text-content hover:bg-surface-2",
                    // SPEC-5.45.1
                    aria_label: "Open navigation",
                    title: "Open navigation",
                    onclick: move |_| props.on_menu_click.call(()),
                    MenuIcon { size: IconSize::Large }
                }
                Link {
                    to: Route::Dashboard {},
                    class: "flex items-center gap-2 min-w-0",
                    img {
                        src: "{logo}",
                        alt: "{brand}",
                        class: "h-8 w-8 shrink-0",
                    }
                    div { class: "flex flex-col leading-tight min-w-0",
                        span { class: "text-base font-bold text-content truncate",
                            "{brand}"
                        }
                        // Active-org indicator. Hidden until auth resolves an
                        // active tenant - we don't show a "no org" state in
                        // the brand slot to avoid a confusing flash on load.
                        if let Some(name) = active_org.as_deref() {
                            span { class: "text-xs text-subtle truncate", "{name}" }
                        }
                    }
                }
            }

            // Page title. The global search moved out to the
            // action cluster (it now collapses to an icon), freeing this
            // slot so the title can center across the bar.
            div { class: "flex-1 px-4 sm:px-6 lg:px-8 min-w-0 flex items-center justify-center",
                div { class: "text-xl font-semibold text-content truncate",
                    "{title}"
                }
            }

            // Right side actions
            // SPEC-5.45.7: a child with nothing to show returns an empty rsx, never a placeholder
            div { class: "flex items-center px-4 sm:px-6 lg:px-8 space-x-4",
                // Global search, collapsed to a magnifier icon
                // that expands the text entry leftward. Sits to the left of
                // the theme picker. Staff only.
                if show_search {
                    GlobalSearch {}
                }

                // Theme + accent picker, opens a centered modal.
                ThemePickerButton {}

                // Notifications bell + inbox dropdown, wired to the
                // server `notifications` module.
                NotificationBell {}

                // Pending-approvals chip. Polls
                // `/approvals/pending` and renders a count badge that
                // links to the standalone /approvals queue.
                ApprovalsBadge {}

                // Tenant switcher.
                // Dropdown listing every membership the identity holds
                // + a "Create new team" action.
                //
                // Behind the organizations flag, off by default. The
                // feature is unbuilt and its charging model unresolved, and the
                // trigger rendered only for two or more memberships while the
                // create action sat in the user menu, so the control appeared,
                // vanished on switching and came back on a hard refresh. Gating
                // the component rather than its trigger also unmounts the
                // create-team modal it hosts.
                // SPEC-5.45.5
                if crate::modules::feature_flags::organizations_enabled() {
                    TenantSwitcher {}
                }

                // User menu (P3-26 avatar dropdown)
                UserMenu {}
            }
        }
    }
}

/// How many rows the user menu renders: four, plus "Create new team" when
/// the organizations flag is on.
fn user_menu_rows(organizations_enabled: bool) -> usize {
    if organizations_enabled {
        5
    } else {
        4
    }
}

/// Avatar-button + dropdown for the top-bar user menu. P3-26 from the
/// audit: previously the avatar was a plain button with no dropdown,
/// leaving users hunting for Logout / Profile.
#[component]
fn UserMenu() -> Element {
    // Shared keyboard contract via use_dropdown_nav in menu
    // mode - Escape closes, Up/Down move the internal highlight, Tab and
    // Enter fall through to the browser.
    let mut nav = crate::hooks::dropdown_nav::use_dropdown_nav("user-menu").menu();
    // SPEC-5.46.3
    // The rows rendered below: Profile, Account Settings, System Status,
    // Create new team (only with the organizations flag), Logout.
    // This was a constant 5, so with the flag off (the default)
    // the highlight could move onto a fifth row that does not exist.
    let user_menu_rows = user_menu_rows(crate::modules::feature_flags::organizations_enabled());
    // Dismiss the dropdown on navigation. UserMenu lives in the
    // persistent AppShell, so a route change re-renders the routed
    // subtree WITHOUT re-mounting this component; without this the menu would
    // stay open across screens. `use_reactive!` re-runs the effect whenever the
    // current route changes, and only then.
    let route: Route = use_route();
    // SPEC-5.46.1: close on every route change
    use_effect(use_reactive!(|route| {
        // `route` is the reactive dependency: every navigation changes it
        // and re-fires this effect to close the menu.
        let _ = &route;
        // Untracked: `is_open()` here re-fired this on open and shut the menu.
        if nav.is_open_untracked() {
            nav.close();
        }
    }));
    // No `mut auth` binding here on purpose. `use_auth` is the read-only
    // hook; logout deliberately does NOT mutate the auth signal (see the
    // ordering comment on the `logout` closure below).
    let cfg = crate::modules::oidc::OidcConfig::for_current_origin();
    // Two distinct entries:
    //   - "Profile" -> mokosh's own `/profile` page, edits the
    //     tenant-scoped user row (name, title, phone, mobile,
    //     timezone). Internal route, uses `Link`.
    //   - "Account Settings" -> bunyip-web's `/settings`, edits the
    //     cross-app identity (email, password, MFA, sessions,
    //     billing). External origin, uses `<a>` so the browser
    //     actually navigates instead of resolving the URL against
    //     this SPA's Route enum.
    let hub_account_settings = cfg.hub_url("/settings");
    // The "Apps" launcher link to the bunyip hub dashboard is
    // hidden for now (multi-app switching isn't a flow we want to surface
    // yet). Restore by reinstating this binding and the `a` block below.
    // let hub_dashboard = cfg.hub_url("/dashboard");

    // The whole sign-out sequence (revoke the mokosh session,
    // revoke the OP refresh-token family, clear local storage, redirect off
    // this origin) lives in `modules::auth::sign_out`, shared with the portal
    // menu and the account-deleted overlay. It runs on a task so the closure
    // stays sync; every step is awaited before it navigates away.
    // SPEC-5.46.5, SPEC-5.46.8
    let logout = move |_| {
        nav.close();
        // A contact-plane session goes through its own
        // logout endpoint + destination. Route BEFORE touching the
        // staff/OIDC path so the two never cross: a staff session's
        // localStorage should not leak into the contact bounce and
        // vice versa.
        #[cfg(feature = "web")]
        if crate::hooks::fetch::api::has_contact_session() {
            let refresh = crate::hooks::fetch::api::current_contact_refresh_token();
            if let Some(rt) = refresh {
                // Fire-and-forget: server revokes the contact_sessions
                // row. Failure leaves the row live until natural TTL,
                // but the local clear below still signs the user out
                // client-side.
                spawn(async move {
                    // SPEC-5.46.6
                    let body = serde_json::json!({ "refresh_token": rt });
                    // A failed revoke leaves the session row live
                    // until its TTL; that is now on record.
                    if let Err(e) = crate::hooks::fetch::api::post_typed_no_content(
                        "/contact/auth/logout",
                        &body,
                    )
                    .await
                    {
                        tracing::warn!("contact logout could not revoke the session server-side; it expires on its TTL: {e}");
                    }
                });
            }
            // Route back to a contact-flavoured login page. Prefer the
            // 9-digit portal_id (prompt 011 primary URL) when we
            // captured it on the way in; fall back to the legacy slug
            // shape from prompt 005 for a mid-transition returning
            // visitor; last resort is the generic three-field entry
            // page (prompt 011 secondary URL) which the visitor can
            // sign into by re-typing all three fields. Read these hints
            // before clearing the session below: clear_contact_session()
            // invalidates the storage they read from.
            // SPEC-5.46.6, SPEC-5.46.7
            let dest = if let Some(pid) = crate::hooks::fetch::api::current_contact_last_portal_id()
            {
                format!("/portal/{pid}/login")
            } else if let Some(slug) = crate::hooks::fetch::api::current_contact_last_slug() {
                format!("/portal/{slug}/login")
            } else {
                "/portal/login".to_string()
            };
            crate::hooks::fetch::api::clear_contact_session();
            #[cfg(target_arch = "wasm32")]
            if let Some(win) = web_sys::window() {
                let _ = win.location().replace(&dest);
            }
            #[cfg(not(target_arch = "wasm32"))]
            let _ = dest;
            return;
        }
        // Staff sign-out: the whole sequence lives in
        // `modules::auth::sign_out::sign_out` (revoke mokosh session,
        // revoke OP refresh-token family, clear local storage, redirect
        // off origin). Runs on a task so the closure stays
        // sync.
        spawn(async move {
            // SPEC-5.46.5
            crate::modules::auth::sign_out::sign_out().await;
        });
    };

    rsx! {
        // Match the sibling top-bar icons (theme picker /
        // notification bell, same surface tokens) so the profile
        // control highlights on hover and carries a tooltip. IconButton
        // was considered but its `rounded-md` + blue focus-ring base would
        // visually diverge from the `rounded-full` top-bar icons this is
        // meant to sit beside, so matching the sibling convention wins.
        Popover {
            open: nav.is_open(),
            // SPEC-5.46.1
            label: "User menu",
            role: super::PopoverRole::Menu,
            trigger_class: "p-2 rounded-full text-subtle hover:text-content hover:bg-surface-2 focus:outline-none focus-visible:ring-2 focus-visible:ring-accent",
            trigger: rsx! {
                // No color class on the icon: it inherits `currentColor` from
                // the button (`text-subtle`, `hover:text-content`) so it
                // brightens on hover like the sibling top-bar icons. Pinning
                // `text-subtle` here would override the button's hover color and
                // leave the icon looking dead on hover.
                UserCircleIcon { size: IconSize::Large }
            },
            width: "w-52",
            ontoggle: move |_| {
                if nav.is_open() {
                    nav.close();
                } else {
                    nav.open();
                }
            },
            onclose: move |_| nav.close(),
            onkeydown: move |e: KeyboardEvent| {
                nav.keydown_menu(&e, user_menu_rows);
            },
            {
                rsx! {
                    // Profile is a mokosh-side route, served by this
                    // SPA. Use the router `Link` so the SPA does an
                    // internal transition instead of a full reload.
                    super::MenuItem {
                        // SPEC-5.46.2
                        to: Route::Profile {},
                        onclick: move |_| nav.close(),
                        "Profile"
                    }
                    // Account Settings lives on the bunyip hub;
                    // cross-origin top-level <a> so the browser
                    // navigates instead of resolving against this
                    // SPA's Route enum.
                    a {
                        role: "menuitem",
                        class: "block w-full text-left rounded-md px-3 py-2 text-sm text-content hover:bg-surface-2",
                        href: "{hub_account_settings}",
                        "Account Settings"
                    }
                    // "Apps" launcher link removed (hidden for
                    // now); see the commented `hub_dashboard` binding above.
                    // System Status is a mokosh-side route (build
                    // versions + live API/dependency health), so route
                    // internally with `Link`.
                    super::MenuItem {
                        to: Route::SystemStatus {},
                        onclick: move |_| nav.close(),
                        "System Status"
                    }
                    // Create-org lives here too so a
                    // single-membership identity (switcher trigger
                    // hidden) can still start a new org from the top
                    // bar. Same global signal the switcher dropdown
                    // uses; the modal itself is mounted inside
                    // TenantSwitcher and reacts to the signal.
                    //
                    // Gated on the same flag as the switcher, and it
                    // has to be. The modal this opens lives inside
                    // `TenantSwitcher`, so with the switcher gone the signal
                    // would set and nothing would render; and a create action
                    // that works while the switcher is hidden leaves the
                    // operator holding a team they cannot reach.
                    // SPEC-5.46.2
                    if crate::modules::feature_flags::organizations_enabled() {
                        div { class: "border-t border-line my-1", role: "separator" }
                        super::MenuItemButton {
                            onclick: move |_| {
                                // SPEC-5.46.4
                                *crate::components::tenant_switcher::SHOW_CREATE_ORG.write() = true;
                                nav.close();
                            },
                            "Create new team"
                        }
                    }
                    div { class: "border-t border-line my-1", role: "separator" }
                    super::MenuItemButton {
                        class: "text-red-600 dark:text-red-400".to_string(),
                        onclick: logout,
                        "Logout"
                    }
                }
            }
        }
    }
}

/// One in-app inbox item from `GET /api/v1/notifications`.
///
/// Mirrors the server `NotificationInboxItemResponse`, decoding only
/// the fields the dropdown renders. The server already filters to the
/// `in_app` channel and orders newest-first, so the client just shows
/// the list as received.
#[derive(Clone, Debug, PartialEq, serde::Deserialize)]
struct NotificationItem {
    id: uuid::Uuid,
    #[serde(default)]
    subject: Option<String>,
    #[serde(default)]
    body: String,
    #[serde(default)]
    read_at: Option<chrono::DateTime<chrono::Utc>>,
    created_at: chrono::DateTime<chrono::Utc>,
    /// The deep link the server has stamped on every row since
    /// migration 150 (`ticket`, `quote`, `kb_articles`, ...), which the bell
    /// ignored: a click only marked the row read. Both default so a row from
    /// an event with no single entity (the auth mails) decodes as before.
    #[serde(default)]
    entity_type: Option<String>,
    #[serde(default)]
    entity_id: Option<uuid::Uuid>,
}

/// Where a notification about this kind of entity takes the
/// reader. Both the singular the ticket and quote events stamp and the
/// table-name plural the KB event stamps, so a new server event that picks
/// either spelling lands. `None` is a row with nowhere to go, which keeps
/// today's mark-read-only behaviour.
// SPEC-5.47.9, SPEC-5.47.10
fn notification_route(entity_type: &str, entity_id: uuid::Uuid) -> Option<Route> {
    let id = entity_id.to_string();
    match entity_type {
        "ticket" | "tickets" => Some(Route::TicketDetail { id }),
        "quote" | "quotes" => Some(Route::QuoteDetail { id }),
        "invoice" | "invoices" => Some(Route::InvoiceDetail { id }),
        "kb_article" | "kb_articles" => Some(Route::KBArticleDetail { id }),
        _ => None,
    }
}

/// Envelope for the paginated inbox response (`{ data, meta }`); the
/// bell only needs the `data` array.
#[derive(Clone, Debug, serde::Deserialize)]
struct NotificationPage {
    #[serde(default)]
    data: Vec<NotificationItem>,
}

/// Render a UTC instant in the viewer's local timezone, honouring the
/// per-user `date_format_string` preference when set.
///
/// Thin wrapper around [`crate::utils::datetime::format_user_datetime`]:
/// pulls the active user's format pref off the AuthContext, then
/// delegates. The instant is rendered in the user's profile timezone;
/// users without a format preference get a locale
/// rendering still pinned to that timezone.
// SPEC-5.47.6
fn format_local_datetime(
    dt: chrono::DateTime<chrono::Utc>,
    pref: Option<&str>,
    tz: chrono_tz::Tz,
) -> String {
    crate::utils::datetime::fmt_user_dt_in(dt, pref, tz, None)
}

/// Top-bar notification bell with an inbox dropdown.
///
/// Fetches the in-app inbox on mount (and after each mark-read) so the
/// red unread dot reflects real state instead of the old hard-coded
/// stub. Clicking an unread item POSTs `.../{id}/read` and refetches.
#[component]
fn NotificationBell() -> Element {
    // Shared keyboard contract via use_dropdown_nav in menu
    // mode - Escape closes, Up/Down move the internal highlight.
    let mut nav = crate::hooks::dropdown_nav::use_dropdown_nav("notification-bell").menu();
    // `use_resource` runs on mount and whenever `.restart()` is called
    // (after marking an item read). A failed fetch degrades to an empty
    // inbox rather than surfacing an error in the top bar.
    // SPEC-5.47.1
    let mut inbox = use_resource(|| async {
        // Subscribe to the active-tenant generation so the inbox
        // refetches when the user switches org (notifications are
        // tenant-scoped), matching the dashboard/list pages.
        let _gen = crate::hooks::fetch::active_tenant_generation();
        // An empty bell is what a failed read looks like too, so both
        // outcomes say which one they are.
        crate::hooks::fetch::api::get_authed::<NotificationPage>("/notifications")
            .await
            .inspect(|page| {
                if page.data.is_empty() {
                    tracing::info!("notification load succeeded and the inbox is empty");
                }
            })
            .inspect_err(|e| {
                // SPEC-5.47.2
                tracing::error!("notification load failed, the bell will read empty: {e}")
            })
            .ok()
            .map(|page| page.data)
            .unwrap_or_default()
    });

    let items = inbox.read_unchecked().clone().unwrap_or_default();
    // SPEC-5.47.3
    let unread = items.iter().filter(|i| i.read_at.is_none()).count();
    let row_count = items.len();
    // Resolve once for the whole dropdown, not once per row.
    let tz = crate::utils::datetime::user_timezone();
    let pref = crate::utils::datetime::user_format_pref();

    rsx! {
        Popover {
            open: nav.is_open(),
            label: "Notifications",
            // A feed of notification rows, not a command menu.
            role: super::PopoverRole::None,
            trigger_class: "p-2 rounded-full text-subtle hover:text-content hover:bg-surface-2 relative",
            trigger: rsx! {
                BellIcon {}
                // Red dot only when something is actually unread.
                // The dot's meaning must not rely on color alone, so it carries
                // an sr-only textual equivalent that names the unread count.
                if unread > 0 {
                    span { class: "absolute top-1 right-1 block h-2 w-2 rounded-full bg-red-400",
                        span { class: "sr-only", "{unread} unread notifications" }
                    }
                }
            },
            // SPEC-5.47.4
            width: "w-80 max-h-96 overflow-y-auto",
            ontoggle: move |_| {
                if nav.is_open() {
                    nav.close();
                } else {
                    nav.open();
                }
            },
            onclose: move |_| nav.close(),
            onkeydown: move |e: KeyboardEvent| {
                // SPEC-5.47.11
                nav.keydown_menu(&e, row_count);
            },
            div { class: "px-4 py-2 border-b border-line text-sm font-semibold text-content",
                "Notifications"
            }
            // SPEC-5.47.4
            if items.is_empty() {
                div { class: "px-4 py-6 text-sm text-muted text-center",
                    "No notifications yet"
                }
            } else {
                // SPEC-5.47.5
                for item in items.iter().cloned() {
                    NotificationRow {
                        item,
                        tz,
                        pref: pref.clone(),
                        on_read: move |_| inbox.restart(),
                        // A row that navigates closes the panel
                        // behind it; the page it lands on is the point.
                        on_navigate: move |_| nav.close(),
                    }
                }
            }
        }
    }
}

/// Top-bar pending-approvals chip. Polls `/approvals/pending/count`
/// on mount + on every active-org switch (cheap on the server thanks to
/// the partial indexes on `(approver_user_id) WHERE state =
/// 'pending'` etc.). The badge collapses to nothing when there is no
/// pending decision so the chrome stays clean for non-approvers.
///
/// hits the count-only endpoint, so a badge
/// that only ever renders a number does not deserialize and clone the
/// full pending-approvals list on every layout render.
#[component]
// SPEC-5.48.1, SPEC-5.48.2, SPEC-5.48.3, SPEC-5.48.4, SPEC-5.48.5
fn ApprovalsBadge() -> Element {
    // The server's contact arm requires `approvals:decide`, so
    // a contact without it must not fire a 403 on every mount; staff
    // bypass the cap as everywhere.
    let can_decide = crate::hooks::capabilities::use_capability("approvals:decide");
    let inbox = use_resource(move || async move {
        let _gen = crate::hooks::fetch::active_tenant_generation();
        if !can_decide {
            return 0i64;
        }
        // The badge collapses to nothing on an empty queue AND on a failed
        // read, so the log is the only thing that separates them.
        // Contact-first bearer, so the chip counts a contact's
        // own queue on the contact plane.
        // `{ "count": N }`, not the row set, so an idle badge
        // pays for a scalar rather than a serialised Vec of full approval
        // rows on every page's layout render.
        crate::hooks::fetch::api::get_authed_any::<ApprovalsCount>("/approvals/pending/count")
            .await
            .inspect(|payload| {
                if payload.count == 0 {
                    tracing::info!("pending approval count succeeded and the queue is empty");
                }
            })
            .inspect_err(|e| {
                tracing::error!("pending approval count failed, the badge will stay hidden: {e}")
            })
            .map(|payload| payload.count)
            .unwrap_or(0)
    });
    let count = inbox.read_unchecked().unwrap_or(0);
    if count <= 0 {
        // NOTHING, not an empty `span`. The action cluster is a
        // `space-x-4` flex row, so an empty element is still a child and still
        // takes its gap: on the common zero-count case that was a 1rem block of
        // dead space immediately right of the notification bell, present on every
        // page and every reload, with nothing in it to explain itself.
        return rsx! {};
    }
    rsx! {
        Link {
            to: Route::Approvals {},
            class: "inline-flex items-center gap-1 px-2.5 py-1 rounded-full text-xs font-medium bg-yellow-100 text-yellow-800 dark:bg-yellow-900/40 dark:text-yellow-200 hover:opacity-90",
            aria_label: "{count} pending approvals",
            title: "Pending approvals",
            "Approvals "
            span { class: "font-bold", "{count}" }
        }
    }
}

/// Shape of `GET /approvals/pending/count`. Kept beside its one caller instead of
/// living in a shared module: it is the badge's private wire type, and
/// a second reader is a rename waiting to happen.
#[derive(Clone, serde::Deserialize)]
struct ApprovalsCount {
    count: i64,
}

/// A single inbox row. Unread rows are tinted and, on click, POST a
/// mark-read then ask the parent to refetch via `on_read`.
///
/// A row that names an entity the app has a page for also
/// navigates there on click (and says so with an "Open" hint), after the
/// mark-read has been sent; a row with nowhere to go keeps the old
/// behaviour. Still a `<button>`, so the keyboard reaches it as before.
#[component]
fn NotificationRow(
    item: NotificationItem,
    tz: chrono_tz::Tz,
    pref: Option<String>,
    on_read: EventHandler<()>,
    on_navigate: EventHandler<()>,
) -> Element {
    let navigator = use_navigator();
    let is_unread = item.read_at.is_none();
    let id = item.id;
    let subject = item.subject.clone().unwrap_or_default();
    let when = format_local_datetime(item.created_at, pref.as_deref(), tz);
    let when_iso = item.created_at.to_rfc3339();
    let unread_bg = if is_unread {
        "bg-accent-50 dark:bg-accent-900/40"
    } else {
        ""
    };
    // SPEC-5.47.10
    let target = item
        .entity_type
        .as_deref()
        .zip(item.entity_id)
        .and_then(|(kind, id)| notification_route(kind, id));
    let has_target = target.is_some();

    rsx! {
        button {
            r#type: "button",
            class: "block w-full text-left px-4 py-3 border-b border-line hover:bg-surface-2 {unread_bg}",
            onclick: move |_| {
                // SPEC-5.47.7, SPEC-5.47.8: only an unread row posts mark-read
                if is_unread {
                    spawn(async move {
                        if let Err(err) = crate::hooks::fetch::api::post_authed_no_content(
                                &format!("/notifications/{id}/read"),
                            )
                            .await
                        {
                            // SPEC-5.47.7
                            tracing::warn!("failed to mark notification {id} read: {err}");
                        }
                        on_read.call(());
                    });
                }
                // SPEC-5.47.9
                if let Some(target) = target.clone() {
                    on_navigate.call(());
                    navigator.push(target);
                }
            },
            // SPEC-5.47.5
            if !subject.is_empty() {
                div { class: "text-sm font-medium text-content", "{subject}" }
            }
            div { class: "text-sm text-muted", "{item.body}" }
            div { class: "mt-1 flex items-center justify-between text-xs text-subtle",
                time { datetime: "{when_iso}", "{when}" }
                if has_target {
                    span { class: "text-accent",
                        "Open "
                        span { aria_hidden: "true", "\u{203a}" }
                    }
                }
            }
        }
    }
}

// mokosh-contact-login: PortalLayout + PortalUserMenu retired with the
// customer-portal /portal/* route family (prompt 001). Contact-plane
// pages under `src/pages/contact_portal/` use their own layout.

/// Auth layout (login, signup, password reset)
#[derive(Props, Clone, PartialEq)]
pub struct AuthLayoutProps {
    /// Card width class. The public request form renders a whole
    /// form here and needs the wider card; every other auth page keeps the
    /// default. Applied to the wordmark, the card and the footer together so
    /// the three stay aligned.
    #[props(default = "sm:max-w-md".to_string())]
    // SPEC-5.49.3
    max_w: String,
    children: Element,
}

#[component]
pub fn AuthLayout(props: AuthLayoutProps) -> Element {
    // mokosh-branding prompt 005: paint the logo +
    // wordmark from `EFFECTIVE_BRANDING`. Falls back to the coded
    // default when both tenant + Company sides are `None` (pre-brand
    // instance, unauthenticated pages that have not yet fetched a
    // `/host` snippet). Colors + background picture come with the
    // full CSS-custom-property pipeline in a follow-up commit.
    let width = format!("sm:mx-auto sm:w-full {}", props.max_w);
    let brand = crate::hooks::branding::EFFECTIVE_BRANDING.read();
    // SPEC-5.49.1
    let wordmark = brand
        .display_name
        .clone()
        .filter(|s| !s.is_empty())
        .or_else(|| brand.company_name.clone().filter(|s| !s.is_empty()))
        .unwrap_or_else(crate::branding::product_name);
    // SPEC-5.49.2
    let logo_url = brand
        .logo_url
        .clone()
        .filter(|s| !s.is_empty())
        // Version the URL so a fresh upload evicts the
        // 1h-cached bytes on the very next render, not an hour later.
        // And make it absolute. The stored value is a path from
        // the API origin, and this page is served from the SPA origin, so
        // rendering it directly asked msp.example.com for a file that lives
        // on api.msp.example.com.
        .map(|u| crate::hooks::branding::absolute_versioned_asset_url(&u, &brand));
    let support_email = brand.support_email.clone().filter(|s| !s.is_empty());
    let support_phone = brand.support_phone.clone().filter(|s| !s.is_empty());
    let support_contact = brand.support_contact_name.clone().filter(|s| !s.is_empty());
    rsx! {
        div { class: "min-h-screen flex flex-col justify-center py-12 sm:px-6 lg:px-8 bg-app",
            div { class: "{width}",
                // Logo
                div { class: "flex flex-col items-center gap-3",
                    if let Some(url) = logo_url.clone() {
                        img {
                            src: "{url}",
                            alt: "{wordmark}",
                            class: "h-16 w-16 object-contain",
                        }
                    } else {
                        // Recurrence guard: route the fallback through
                        // the branding helper so an operator swapping in their
                        // own asset via `MOKOSH_BRAND_LOGO_URL` reaches this
                        // site too, and the built-in `asset!()` reference
                        // stays single-sourced inside `branding.rs`. See the
                        // `every_render_site_reads_the_helper` test.
                        img {
                            src: "{crate::branding::logo_src()}",
                            alt: "{wordmark}",
                            class: "h-16 w-16",
                        }
                    }
                    span { class: "text-3xl font-bold text-accent",
                        "{wordmark}"
                    }
                }
            }

            div { class: "mt-8 {width}",
                div { class: "bg-surface py-8 px-4 shadow sm:rounded-lg sm:px-10",
                    {props.children}
                }
            }

            // Support-contact block. Renders under the
            // form on every login / set-password / reset-password
            // page so the visitor knows who to call when the flow
            // dead-ends.
            // SPEC-5.49.5
            if support_email.is_some() || support_phone.is_some() {
                div { class: "mt-6 {width} text-center text-xs text-muted space-y-1",
                    // SPEC-5.49.4
                    if let Some(name) = support_contact.clone() {
                        p { "Need help? Contact {name}." }
                    } else {
                        p { "Need help? Contact your support team." }
                    }
                    if let Some(email) = support_email {
                        a { href: "mailto:{email}", class: "text-accent hover:underline", "{email}" }
                    }
                    if let Some(phone) = support_phone {
                        // tel: link so the phone is
                        // tappable on mobile. `tel:` accepts most
                        // free-form phone strings and strips the
                        // formatting characters itself.
                        div {
                            a {
                                href: "tel:{phone}",
                                class: "text-accent hover:underline",
                                "{phone}"
                            }
                        }
                    }
                }
            }

            div { class: "mt-6 {width}",
                VersionFooter {}
            }
        }
    }
}

/// Page header with title and actions
#[derive(Props, Clone, PartialEq)]
pub struct PageHeaderProps {
    title: String,
    /// Render this in place of the heading text.
    ///
    /// The ticket detail page edits its title where the title is, which is what
    /// the reference in the report does and what makes an in-page edit read as
    /// editing the thing rather than editing a copy of it. A slot rather than an
    /// "editing" flag: this component keeps knowing nothing about edit state,
    /// and the breadcrumbs, actions and responsive layout stay shared instead of
    /// being reimplemented by a page that wants one different element.
    ///
    /// `title` is still required and still what the tab and any caller-side
    /// label read, so a page cannot become nameless by passing a slot.
    #[props(default)]
    title_slot: Option<Element>,
    #[props(default)]
    subtitle: String,
    actions: Option<Element>,
    breadcrumbs: Option<Element>,
}

#[component]
// SPEC-5.50.1
pub fn PageHeader(props: PageHeaderProps) -> Element {
    rsx! {
        div { class: "mb-6",
            // SPEC-5.50.3
            if let Some(ref breadcrumbs) = props.breadcrumbs {
                div { class: "mb-2",
                    {breadcrumbs}
                }
            }
            div { class: "flex flex-wrap items-start justify-between gap-4",
                // `flex-auto` sizes the title to its text, so the actions wrap
                // below before it truncates; `min-w-0` caps it at the row.
                div { class: "min-w-0 flex-auto",
                    // `leading-7` (28px) was paired with `sm:text-3xl`
                    // (30px font) plus `sm:truncate` (overflow:hidden),
                    // which clipped the descenders of g/j/p/q/y on every
                    // page title at sm and up. Bump line-height to
                    // `leading-9` (36px) at the same breakpoint as the
                    // larger font so descenders sit inside the line box.
                    // SPEC-5.50.2
                    if let Some(slot) = props.title_slot.clone() {
                        {slot}
                    } else {
                        h1 { class: "text-2xl font-bold leading-7 text-content sm:truncate sm:text-3xl sm:leading-9 sm:tracking-tight",
                            "{props.title}"
                        }
                    }
                    if !props.subtitle.is_empty() {
                        p { class: "mt-1 text-sm text-muted",
                            "{props.subtitle}"
                        }
                    }
                }
                if let Some(ref actions) = props.actions {
                    // Wraps below the title on a tight row instead of overflowing.
                    div { class: "flex min-w-0 max-w-full flex-wrap items-start gap-3",
                        {actions}
                    }
                }
            }
        }
    }
}

/// Breadcrumb navigation
#[derive(Clone, PartialEq)]
pub struct BreadcrumbItem {
    pub label: String,
    pub route: Option<Route>,
}

#[derive(Props, Clone, PartialEq)]
pub struct BreadcrumbsProps {
    items: Vec<BreadcrumbItem>,
}

/// The `<List> > <record>` trail a detail page carries.
///
/// Every detail page builds the same two crumbs: the list it came from, then
/// the record itself. The record is the page you are already on, so its crumb
/// is inert (`route: None`) and renders as plain text rather than a link.
///
/// Kept as a plain function, not a component, so a page's trail can be
/// asserted in a unit test without standing up a router.
// SPEC-5.50.5
pub fn detail_breadcrumbs(list_label: &str, list_route: Route, title: &str) -> Vec<BreadcrumbItem> {
    vec![
        BreadcrumbItem {
            label: list_label.to_string(),
            route: Some(list_route),
        },
        BreadcrumbItem {
            label: title.to_string(),
            route: None,
        },
    ]
}

#[component]
// SPEC-5.50.4
pub fn Breadcrumbs(props: BreadcrumbsProps) -> Element {
    rsx! {
        nav { class: "flex", aria_label: "Breadcrumb",
            ol { class: "flex items-center space-x-2",
                for (i, item) in props.items.iter().enumerate() {
                    li { class: "flex items-center",
                        if i > 0 {
                            ChevronRightIcon { size: IconSize::Small, class: "text-subtle mx-2".to_string() }
                        }
                        // The last crumb is the page the user is already on.
                        // aria-current=page on the last crumb.
                        if let Some(route) = &item.route {
                            Link {
                                to: route.clone(),
                                class: "text-sm font-medium text-muted hover:text-content",
                                aria_current: if i == props.items.len() - 1 { "page" },
                                "{item.label}"
                            }
                        } else {
                            span {
                                class: "text-sm font-medium text-content",
                                aria_current: if i == props.items.len() - 1 { "page" },
                                "{item.label}"
                            }
                        }
                    }
                }
            }
        }
    }
}

/// Empty state component
#[derive(Props, Clone, PartialEq)]
pub struct EmptyStateProps {
    title: String,
    #[props(default)]
    description: String,
    icon: Option<Element>,
    actions: Option<Element>,
}

#[component]
// SPEC-5.50.6
pub fn EmptyState(props: EmptyStateProps) -> Element {
    rsx! {
        div { class: "text-center py-12",
            if let Some(ref icon) = props.icon {
                div { class: "mx-auto h-12 w-12 text-subtle",
                    {icon}
                }
            }
            h3 { class: "mt-2 text-sm font-semibold text-content",
                "{props.title}"
            }
            if !props.description.is_empty() {
                p { class: "mt-1 text-sm text-muted",
                    "{props.description}"
                }
            }
            if let Some(ref actions) = props.actions {
                div { class: "mt-6",
                    {actions}
                }
            }
        }
    }
}

/// The user menu's row count follows what it renders, and the
/// shell's silent failures are logged.
#[cfg(test)]
mod user_menu_and_failure_trace_tests {
    use super::user_menu_rows;

    #[test]
    fn the_row_count_matches_the_rendered_rows() {
        assert_eq!(
            user_menu_rows(false),
            4,
            "Profile, Account Settings, System Status, Logout"
        );
        assert_eq!(user_menu_rows(true), 5, "plus Create new team");
    }

    #[test]
    fn the_contact_revoke_and_the_branding_load_say_when_they_fail() {
        let src = include_str!("layout.rs");
        let code = &src[..src.find("mod user_menu_and_failure_trace_tests").unwrap()];
        assert!(!code.contains("const USER_MENU_ROWS"));
        assert!(code.contains("contact logout could not revoke the session server-side"));
        assert!(code.contains("could not load the tenant branding; using the default: {e}"));
        let flat = code.split_whitespace().collect::<Vec<_>>().join(" ");
        assert!(!flat.contains(
            "let _ = crate::hooks::fetch::api::post_typed_no_content( \"/contact/auth/logout\""
        ));
    }
}

#[cfg(test)]
mod page_header_tests {
    const SRC: &str = include_str!("layout.rs");

    fn code_only() -> String {
        let end = SRC
            .find("mod page_header_tests")
            .expect("this module is part of this file");
        SRC[..end].split_whitespace().collect::<Vec<_>>().join(" ")
    }

    /// The slot replaces the heading TEXT and nothing else.
    ///
    /// A page that edits its title in place needs a different element where the
    /// `h2` is; it does not need its own breadcrumbs, its own actions or its own
    /// responsive layout, and reimplementing those to change one element is how
    /// a header stops matching every other page's.
    #[test]
    fn the_title_slot_replaces_only_the_heading() {
        let code = code_only();
        assert!(
            code.contains("if let Some(slot) = props.title_slot.clone() { {slot} } else {"),
            "the slot stands in for the heading"
        );
        assert!(
            // Built via format! so this line does not itself become a
            // second heading-tag match in the file: the tag must appear
            // exactly once, inside PageHeader.
            code.contains(&format!("h{one} {{ class: \"text-2xl font-bold", one = 1)),
            "and the plain heading is still what a page without one gets"
        );
    }

    /// A fixed basis (`basis-64`) truncated "Invoice INV-000001"
    /// beside its actions; the title must size to its text so actions wrap first.
    #[test]
    fn the_title_sizes_to_its_text_before_actions_share_the_row() {
        let code = code_only();
        assert!(
            code.contains("div { class: \"min-w-0 flex-auto\","),
            "the title container is content-sized and shrinkable"
        );
        assert!(
            !code.contains("basis-64"),
            "no fixed basis that truncates titles wider than it"
        );
    }

    /// `title` stays required, so a page cannot become nameless by passing a
    /// slot: the tab title and any caller-side label still read it.
    #[test]
    fn a_page_with_a_slot_still_has_a_title() {
        let code = code_only();
        let props = code
            .find("pub struct PageHeaderProps {")
            .expect("the props struct");
        let window = &code[props..code.len().min(props + 900)];
        assert!(
            window.contains("title: String,"),
            "title is not optional: {window}"
        );
        assert!(
            window.contains("title_slot: Option<Element>"),
            "and the slot is: {window}"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::{detail_breadcrumbs, full_nav_visible};
    use crate::modules::theme::SectionColor;
    use crate::Route;

    /// AC1: every sidebar row must render a distinct icon. Before
    /// this change six rows shared `DocumentIcon`, two shared `UsersIcon`,
    /// and two shared `CurrencyIcon`, so the rail read as blocks of identical
    /// glyphs. This walks the icons that now occupy those formerly-colliding
    /// families and asserts they are all distinct, keyed on the SVG path each
    /// icon actually renders (the exported `*_PATH` consts, so the guard can
    /// never drift from the rendered glyph). If a reassignment is ever
    /// reverted to a shared icon, this fails.
    /// The shared detail trail is `<List> > <record>`, the first crumb
    /// navigates back to the list, and the record's own crumb is inert.
    #[test]
    fn detail_trail_leads_back_to_its_list() {
        let crumbs = detail_breadcrumbs("Tickets", Route::TicketList {}, "TCK-1001");
        let labels: Vec<&str> = crumbs.iter().map(|c| c.label.as_str()).collect();
        assert_eq!(labels, vec!["Tickets", "TCK-1001"]);
        assert_eq!(crumbs[0].route, Some(Route::TicketList {}));
        assert_eq!(crumbs[1].route, None);
    }

    /// The last crumb is the page the reader is already on, so it must
    /// announce as such: without `aria-current=page`, a screen reader
    /// reads the trail as a flat list of links with no indication of
    /// which one is "here". Scans `Breadcrumbs`'s own source rather than
    /// rendering it, since `Link` needs a mounted `Router`.
    #[test]
    fn last_breadcrumb_carries_aria_current_page() {
        let body = LAYOUT_SRC
            .split_once("pub fn Breadcrumbs(")
            .expect("Breadcrumbs exists")
            .1
            .split_once("fn EmptyState")
            .expect("EmptyState follows Breadcrumbs")
            .0;
        let hits = body
            .matches(r#"aria_current: if i == props.items.len() - 1 { "page" }"#)
            .count();
        assert_eq!(
            hits, 2,
            "both the linked and inert crumb branches must set aria-current=page on the last item"
        );
    }

    /// The sidebar source, scanned rather than mirrored. See
    /// [`every_sidebar_row_has_its_own_icon`].
    const LAYOUT_SRC: &str = include_str!("layout.rs");

    /// A keyboard user landing on any authenticated page must be able to
    /// skip the sidebar and top bar in one Tab press rather than walking
    /// every nav row first (P1-17: 47 presses to reach the first field on
    /// New Ticket). Scans `AppShell`'s own source so the link's target and
    /// the `main` it jumps to cannot drift apart.
    #[test]
    fn app_shell_has_a_skip_link_to_main_content() {
        let shell = LAYOUT_SRC
            .split_once("pub fn AppShell()")
            .expect("AppShell exists")
            .1
            .split_once("fn TopBar")
            .expect("TopBar follows AppShell")
            .0;
        assert!(
            shell.contains(r##"href: "#main-content""##),
            "AppShell must render a skip link targeting #main-content"
        );
        assert!(
            shell.contains(r#"id: "main-content""#),
            "the routed outlet's `main` must carry id=main-content for the skip link to reach"
        );
    }

    /// The mobile drawer never unmounts, so it must announce itself as a
    /// dialog only while actually open, trap Tab inside itself, and give
    /// focus back to whatever opened it on close. Scans `Sidebar`'s own
    /// source rather than rendering it, since the drawer's focus effects
    /// need a mounted document.
    #[test]
    fn mobile_sidebar_is_a_dialog_only_while_open_and_traps_focus() {
        let body = LAYOUT_SRC
            .split_once("pub fn Sidebar(")
            .expect("Sidebar exists")
            .1
            .split_once("fn SidebarContent")
            .expect("SidebarContent follows Sidebar")
            .0;
        assert!(
            body.contains(r#"role: if props.open { "dialog" },"#),
            "the drawer must only claim role=dialog while open"
        );
        assert!(
            body.contains(r#"aria_modal: if props.open { "true" },"#),
            "the drawer must only claim aria-modal while open"
        );
        assert!(
            body.contains(r#"aria_label: "Navigation","#),
            "the drawer must expose an accessible name for assistive tech"
        );
        assert!(
            body.contains("e.key() == Key::Named(NamedKey::Escape)")
                && body.contains("props.onclose.call(())"),
            "Escape must close the drawer"
        );
        assert!(
            body.contains("crate::platform::dom::capture_focus()")
                && body.contains("crate::platform::dom::trap_focus(MOBILE_SIDEBAR_ID)"),
            "opening the drawer must capture the trigger and trap focus inside it"
        );
        assert!(
            body.contains("trigger.restore()"),
            "closing the drawer must restore focus to whatever opened it"
        );
    }

    /// AC1: every sidebar row renders a distinct icon.
    ///
    /// This used to be a hand-written list of ten (label, path) pairs. It
    /// passed while the sidebar shipped Audit Log and Request Forms on the same
    /// clipboard glyph, because Request Forms was never added to the list: a
    /// guard that only checks what someone remembered to enrol is a guard for
    /// the rows that were never going to break.
    ///
    /// Scanning `SidebarContent`'s own source covers every row, including the
    /// next one added, and needs no maintenance.
    #[test]
    fn every_sidebar_row_has_its_own_icon() {
        let mut rows: Vec<(String, String)> = Vec::new();
        for line in LAYOUT_SRC.lines() {
            let line = line.trim();
            if !line.starts_with("NavItem {") {
                continue;
            }
            let Some((icon, rest)) = line
                .split_once("icon: rsx!(")
                .and_then(|(_, r)| r.split_once(' '))
            else {
                panic!("a NavItem without an `icon: rsx!(...)`: {line}");
            };
            let label = rest
                .split_once("label: \"")
                .and_then(|(_, r)| r.split_once('"'))
                .map(|(l, _)| l.to_string())
                .unwrap_or_else(|| panic!("a NavItem without a string label: {line}"));
            rows.push((icon.to_string(), label));
        }

        // If the parse ever stops matching (formatting change, multi-line
        // NavItem), this fails loudly instead of passing on an empty set.
        assert!(
            rows.len() >= 15,
            "only found {} sidebar rows; the scan is no longer matching the source",
            rows.len()
        );

        for (i, (icon_a, label_a)) in rows.iter().enumerate() {
            for (icon_b, label_b) in &rows[i + 1..] {
                assert_ne!(
                    icon_a, icon_b,
                    "sidebar rows {label_a} and {label_b} both render {icon_a}"
                );
            }
        }
    }

    /// AC2/AC4: each top-level category is themed with a distinct
    /// accent hue, and every hue carries both a light and a dark-mode class
    /// so the rail is legible in either base mode. The (category, color)
    /// pairs mirror the `NavSection { color: ... }` assignments in
    /// `SidebarContent`; keep them in sync.
    #[test]
    fn category_colors_are_distinct_and_dual_mode() {
        let categories = [
            ("Service Desk", SectionColor::Blue),
            ("Projects", SectionColor::Indigo),
            ("CRM", SectionColor::Cyan),
            ("Operations", SectionColor::Emerald),
            ("Contracts & Billing", SectionColor::Amber),
            ("Assets", SectionColor::Teal),
            ("Knowledge", SectionColor::Fuchsia),
            ("Analytics", SectionColor::Rose),
            ("Admin", SectionColor::Violet),
            ("Platform", SectionColor::Sky),
        ];
        for (i, (cat_a, color_a)) in categories.iter().enumerate() {
            // Both base modes are themed: a light-mode tint plus a `dark:`
            // override.
            let cls = color_a.heading_class();
            assert!(
                !cls.starts_with("dark:") && cls.contains("dark:text-"),
                "category {cat_a} is missing a light or dark tint: {cls}"
            );
            // Distinct hue per category.
            for (cat_b, color_b) in &categories[i + 1..] {
                assert_ne!(
                    color_a.heading_class(),
                    color_b.heading_class(),
                    "categories {cat_a} and {cat_b} share a color"
                );
            }
        }
    }

    /// The global search box is rendered only behind the
    /// `STAFF_ONLY` gate. `use_capability` reads session state the test
    /// runtime has none of, so this pins the shape in the source: the
    /// one `GlobalSearch {}` render site sits inside an `if` on a flag
    /// bound to `STAFF_ONLY`. Dropping the `if`, or binding the flag to
    /// a contact capability, fails here.
    #[test]
    fn global_search_renders_only_behind_the_staff_gate() {
        // Scan only the components, not this module, which quotes the
        // needles as literals.
        let src = include_str!("layout.rs")
            .split_once("mod tests {")
            .map(|(before, _)| before)
            .expect("the tests module header is in this file");
        let sites: Vec<usize> = src
            .match_indices("GlobalSearch {}")
            .map(|(i, _)| i)
            .collect();
        assert_eq!(sites.len(), 1, "one render site for the search box");
        let before = &src[..sites[0]];
        let gate = before
            .rfind("if show_search {")
            .expect("GlobalSearch {} must sit inside `if show_search {`");
        assert!(
            sites[0] - gate < 200,
            "the `if show_search` guard is not the block that wraps GlobalSearch"
        );
        let binding = "let show_search =\n        crate::hooks::capabilities::use_capability(crate::hooks::capabilities::STAFF_ONLY);";
        assert!(
            src.contains(binding),
            "show_search must be bound to use_capability(STAFF_ONLY)"
        );
    }

    /// The approvals chip and the contact's sidebar entry both
    /// gate on `approvals:decide`, and the chip reads on whichever bearer
    /// the session holds. Pinned in the source for the same reason the
    /// search gate is.
    #[test]
    fn the_approvals_chip_and_contact_entry_gate_on_the_decide_cap() {
        let src = include_str!("layout.rs")
            .split_once("mod tests {")
            .map(|(before, _)| before)
            .expect("the tests module header is in this file");
        let badge = src
            .find("fn ApprovalsBadge()")
            .expect("the badge component");
        let body = &src[badge..badge + 1200];
        assert!(
            body.contains("use_capability(\"approvals:decide\")"),
            "the badge must gate on approvals:decide"
        );
        assert!(
            body.contains("get_authed_any::<ApprovalsCount>(\"/approvals/pending/count\")"),
            "the badge must read the count-only endpoint through get_authed_any"
        );
        assert!(
            !src.contains("get_authed::<Vec<serde_json::Value>>(\"/approvals/pending\")"),
            "no staff-only read of the queue may remain"
        );
        assert!(
            !body.contains("\"/approvals/pending\""),
            "the badge must not fetch the full pending list"
        );
        let entry = src
            .find("label: \"My Approvals\"")
            .expect("the contact's My Approvals entry");
        let gate = src[..entry]
            .rfind("if contact_approvals_visible {")
            .expect("the entry sits inside `if contact_approvals_visible {`");
        assert!(
            entry - gate < 200,
            "the gate is not the block that wraps the entry"
        );
        assert!(
            src.contains("has_contact_session()\n                && crate::hooks::capabilities::use_capability(\"approvals:decide\")"),
            "contact_approvals_visible must require a contact session AND the cap"
        );
    }

    #[test]
    fn sidebar_down_then_recovery_transition() {
        // Cover the server-down and recovery transitions.
        // 1. Healthy: the full navigation renders.
        assert!(
            full_nav_visible(true),
            "reachable server must show the full sidebar"
        );
        // 2. Server goes down: every section below Dashboard is hidden, so
        //    Dashboard is the only navigable destination.
        assert!(
            !full_nav_visible(false),
            "unreachable server must collapse the sidebar to Dashboard-only"
        );
        // 3. Recovery poll marks the server reachable again: the full
        //    navigation is restored (UI returns to normal).
        assert!(
            full_nav_visible(true),
            "recovered server must restore the full sidebar"
        );
    }
}

/// The page-title plumbing that replaced the per-page `AppLayout`
/// title prop. A page now sets its title with `use_page_title`; the shared
/// `PageTitle` signal (provided at the App root, read by `TopBar` inside the
/// persistent `AppShell`) must carry that value to the reader. This renders a
/// page plus a `TopBar`-style reader under one provider and asserts the reader
/// observes the page's title.
///
/// The complementary "the shell does not re-mount across navigation" property
/// is a structural guarantee of the `#[layout(AppShell)]` router construct (a
/// Dioxus `#[layout]` is a single scope the router keeps mounted across its
/// child routes), not an emergent behaviour of this module, so it is enforced
/// by the route wiring in `lib.rs` rather than asserted here.
#[cfg(test)]
mod page_title_tests {
    use super::{use_current_page_title, use_page_title, use_page_title_provider};
    use dioxus::prelude::*;
    use std::sync::Mutex;

    // What the reader component last observed, captured out of the render so
    // the test can assert on it.
    static OBSERVED: Mutex<String> = Mutex::new(String::new());

    #[component]
    fn Page() -> Element {
        // Stand-in for an authenticated page: sets its title, renders a body.
        use_page_title("Tickets");
        rsx! { "page body" }
    }

    #[component]
    fn Reader() -> Element {
        // Stand-in for TopBar: reads the shared title signal and records it.
        let title = use_current_page_title().read().0.clone();
        *OBSERVED.lock().unwrap() = title;
        rsx! {}
    }

    #[component]
    fn Harness() -> Element {
        use_page_title_provider();
        rsx! {
            Page {}
            Reader {}
        }
    }

    #[test]
    fn use_page_title_reaches_the_shared_signal() {
        *OBSERVED.lock().unwrap() = String::new();
        let mut dom = VirtualDom::new(Harness);
        dom.rebuild_in_place();
        assert_eq!(
            *OBSERVED.lock().unwrap(),
            "Tickets",
            "a page's use_page_title must reach the shared PageTitle signal that TopBar reads"
        );
    }
}

/// The sidebar records its scroll offset on both hosts.
///
/// A source scan: the offset comes out of a live document (or, on the
/// desktop, out of a webview), and a host test renders to a string. What is
/// pinned is that the record awaits the platform read instead of taking a
/// synchronous answer, which is what the desktop could not give and why the
/// nav jumped back to the top on every click there.
#[cfg(test)]
mod sidebar_scroll_tests {
    const SRC: &str = include_str!("layout.rs");

    fn code_only() -> String {
        let end = SRC
            .find("mod sidebar_scroll_tests")
            .expect("this module is part of this file");
        SRC[..end].split_whitespace().collect::<Vec<_>>().join(" ")
    }

    #[test]
    fn the_scroll_offset_is_recorded_from_an_awaited_read() {
        let code = code_only();
        assert!(
            code.contains("async fn read_sidebar_scroll() -> Option<i32>"),
            "the read is async, because one host has to ask its webview"
        );
        assert!(
            code.contains("if let Some(top) = read_sidebar_scroll().await {"),
            "and the scroll handler awaits it"
        );
    }
}

/// The bell's rows go somewhere.
#[cfg(test)]
mod notification_link_tests {
    use super::notification_route;
    use crate::Route;

    #[test]
    fn every_stamped_entity_kind_has_a_page_and_nothing_else_does() {
        let id = uuid::Uuid::new_v4();
        let s = id.to_string();
        assert_eq!(
            notification_route("ticket", id),
            Some(Route::TicketDetail { id: s.clone() })
        );
        assert_eq!(
            notification_route("tickets", id),
            Some(Route::TicketDetail { id: s.clone() })
        );
        assert_eq!(
            notification_route("quote", id),
            Some(Route::QuoteDetail { id: s.clone() })
        );
        assert_eq!(
            notification_route("invoice", id),
            Some(Route::InvoiceDetail { id: s.clone() })
        );
        assert_eq!(
            notification_route("kb_articles", id),
            Some(Route::KBArticleDetail { id: s.clone() })
        );
        assert_eq!(notification_route("auth", id), None);
        assert_eq!(notification_route("", id), None);
    }

    /// The row decodes the deep link, navigates on click after the mark-read
    /// is sent, closes the panel, and stays a button.
    #[test]
    fn a_linked_row_navigates_and_closes_the_panel() {
        let src = include_str!("layout.rs");
        let head = &src[..src
            .find("mod notification_link_tests")
            .expect("this module")];
        assert!(head.contains("    entity_type: Option<String>,\n    #[serde(default)]\n    entity_id: Option<uuid::Uuid>,"));
        let row = &head[head.find("fn NotificationRow(").expect("the row")..];
        assert!(row.contains("if let Some(target) = target.clone() {\n                    on_navigate.call(());\n                    navigator.push(target);"));
        assert!(row.contains("r#type: \"button\","), "still a button");
        assert!(
            // The panel is now driven by `use_dropdown_nav`
            // in menu mode, so a navigated row closes it via nav.close()
            // instead of a private `open` signal.
            head.contains("on_navigate: move |_| nav.close(),"),
            "the panel closes"
        );
    }
}

/// The timesheet entries follow the module flag.
#[cfg(test)]
mod module_gated_nav_tests {
    #[test]
    fn the_two_timesheet_entries_render_only_while_the_module_is_on() {
        let src = include_str!("layout.rs");
        let head = &src[..src.find("mod module_gated_nav_tests").expect("this module")];
        assert!(head.contains(
            "let timesheets_on = crate::hooks::modules::use_module_enabled(\"timesheets\");"
        ));
        assert!(head.contains("if show_timesheets && timesheets_on {"));
        assert!(head.contains("if can_manage && timesheets_on {"));
        assert!(
            head.contains("NavItem { to: Route::TimeEntryList {}, icon: rsx!(ClockIcon {}), label: \"Time Entries\", collapsed }"),
            "Time Entries is untouched: it is the time_tracking module, not timesheets"
        );
    }
}

/// the footer Documentation link is gated on `cfg.has_docs()`,
/// matching the sidebar `DocsNavItem` and every `ContextualHelpLink`. Both
/// halves of the ticket's ACs (configured -> non-empty target rendered;
/// unconfigured -> nothing rendered) reduce to that source shape:
/// `has_docs()` is unit-tested in `modules::oidc::config`, so this test
/// pins the FOOTER's dependency on it. Reading the source keeps the test
/// off the Dioxus runtime (rendering `VersionFooter` requires one).
#[cfg(test)]
mod action_cluster_tests {
    /// Nothing in the top bar's action cluster renders an empty element.
    ///
    /// The cluster is a `space-x-4` flex row, so a child that renders nothing
    /// visible still takes its 1rem gap. `ApprovalsBadge` returned `rsx! { span {}
    /// }` on the zero-count case, which is the common case, and that was the block
    /// of dead space beside the notification bell: present on every page, surviving
    /// a hard reload, with nothing in it to explain itself.
    ///
    /// Asserted as "no placeholder element in this file" rather than by rendering,
    /// because the empty-span shape is the mistake and it is visible in the source.
    #[test]
    fn no_action_renders_an_empty_placeholder() {
        let src = include_str!("layout.rs");
        let body = src
            .split("#[cfg(test)]")
            .next()
            .expect("the component source precedes the tests");
        for placeholder in ["rsx! { span {} }", "rsx! { div {} }"] {
            assert!(
                !body.contains(placeholder),
                "{placeholder} still takes a `space-x-4` gap: return `rsx! {{}}` instead"
            );
        }
    }

    /// The switcher's slot is reserved before its width is known, so the profile
    /// icon does not slide sideways when memberships arrive. Read from the
    /// switcher's own file: the fixed width and the `memberships_loaded` read have
    /// to travel together, since either alone leaves the shift in place.
    #[test]
    fn the_switcher_reserves_its_width_while_memberships_load() {
        let src = include_str!("tenant_switcher.rs");
        assert!(
            src.contains("memberships_loaded"),
            "the switcher cannot reserve space without knowing the list is still loading"
        );
        assert!(
            src.contains("w-[8.5rem] sm:w-[11.5rem]"),
            "the reserved slot is gone, so the trigger's arrival will push the profile icon again"
        );
    }

    /// The caret beside the profile icon is gone, and it does not come
    /// back as a second hand-drawn path. This app owns `ChevronDownIcon`; the
    /// switcher carried its own inline `svg` with a copied `d` attribute.
    #[test]
    fn the_switcher_draws_no_chevron_of_its_own() {
        let src = include_str!("tenant_switcher.rs");
        let body = src
            .split("#[cfg(test)]")
            .next()
            .unwrap_or(src)
            .lines()
            .filter(|line| !line.trim_start().starts_with("//"))
            .collect::<Vec<_>>()
            .join("\n");
        assert!(
            !body.contains("view_box"),
            "the switcher is drawing an icon by hand again"
        );
    }
}

#[cfg(test)]
mod nested_screen_breadcrumb_tests {
    /// Every nested screen renders breadcrumbs.
    ///
    /// "Nested" means a route that takes a parameter and sits inside the signed-in
    /// app: a screen you arrive at FROM somewhere, where the way back has to be on
    /// the page. Edit Contact was the reported trap - the only exit was scrolling
    /// to the bottom of the form and pressing Cancel, which reads as "discard"
    /// rather than "go back" - and the audit found eight more in the same state,
    /// every edit screen among them.
    ///
    /// The list is the routes, not the pages somebody remembered, so a new
    /// parameterised screen has to be added here and given a trail. Excluded on
    /// purpose: the token-bearing public pages (password set, invite accept,
    /// request form, the contact-portal entry points), which are single screens
    /// outside the app shell with nothing to be nested under, list screens whose
    /// only parameters are filters, and `NotFound`.
    const NESTED_SCREENS: [(&str, &str); 21] = [
        ("SavedDashboardView", "dashboards_view.rs"),
        ("TicketDetail", "tickets.rs"),
        ("ProjectDetail", "projects.rs"),
        ("ProjectTasks", "projects.rs"),
        ("CompanyDetail", "contacts.rs"),
        ("CompanyEdit", "contacts.rs"),
        ("CompanyRoleEdit", "company_role_edit.rs"),
        ("ContactDetail", "contacts.rs"),
        ("ContactEdit", "contacts.rs"),
        ("QuoteDetail", "quotes.rs"),
        ("QuoteEdit", "quotes.rs"),
        ("ContractDetail", "contracts.rs"),
        ("ContractEdit", "contracts.rs"),
        ("RateCardDetail", "contracts.rs"),
        ("InvoiceDetail", "billing.rs"),
        ("CreditNoteDetail", "credit_notes.rs"),
        ("AssetDetail", "assets.rs"),
        ("KBArticleDetail", "knowledge_base.rs"),
        ("KBArticleEdit", "knowledge_base.rs"),
        ("ReportDetail", "reports.rs"),
        ("ContactRoleEdit", "settings_contact_roles.rs"),
    ];

    /// The page sources this guard reads. `include_str!` needs a literal, so the
    /// files are listed rather than globbed; a nested screen in a file that is not
    /// here fails below rather than passing unchecked.
    const PAGE_SOURCES: [(&str, &str); 13] = [
        (
            "dashboards_view.rs",
            include_str!("../pages/dashboards_view.rs"),
        ),
        ("tickets.rs", include_str!("../pages/tickets.rs")),
        ("projects.rs", include_str!("../pages/projects.rs")),
        ("contacts.rs", include_str!("../pages/contacts.rs")),
        (
            "company_role_edit.rs",
            include_str!("../pages/company_role_edit.rs"),
        ),
        ("quotes.rs", include_str!("../pages/quotes.rs")),
        ("contracts.rs", include_str!("../pages/contracts.rs")),
        ("billing.rs", include_str!("../pages/billing.rs")),
        ("credit_notes.rs", include_str!("../pages/credit_notes.rs")),
        ("assets.rs", include_str!("../pages/assets.rs")),
        (
            "knowledge_base.rs",
            include_str!("../pages/knowledge_base.rs"),
        ),
        ("reports.rs", include_str!("../pages/reports.rs")),
        (
            "settings_contact_roles.rs",
            include_str!("../pages/settings_contact_roles.rs"),
        ),
    ];

    /// One page component's body: from its `pub fn` to the next one, which is how
    /// these files are laid out (one component after another at the top level).
    fn body_of<'a>(source: &'a str, component: &str) -> Option<&'a str> {
        let start = [
            format!("\npub fn {component}Page("),
            format!("\npub fn {component}("),
            format!("\nfn {component}Editor("),
        ]
        .iter()
        .find_map(|needle| source.find(needle.as_str()))?;
        let rest = &source[start + 1..];
        let end = rest.find("\npub fn ").unwrap_or(rest.len());
        Some(&rest[..end])
    }

    #[test]
    fn every_nested_screen_renders_breadcrumbs() {
        let mut missing = Vec::new();
        for (component, file) in NESTED_SCREENS {
            let source = PAGE_SOURCES
                .iter()
                .find(|(name, _)| *name == file)
                .map(|(_, src)| *src)
                .unwrap_or_else(|| {
                    panic!("{file} is not in PAGE_SOURCES, so {component} is unchecked")
                });
            // Two of them share a body with their "new" sibling
            // (`QuoteEditor`, `settings_contact_roles`'s editor), which is fine:
            // one body serving both still has to carry a trail.
            let body = body_of(source, component)
                .unwrap_or_else(|| panic!("{component} was not found in {file}"));
            if !body.contains("Breadcrumbs") {
                missing.push(format!("{component} ({file})"));
            }
        }
        assert!(
            missing.is_empty(),
            "these nested screens render no breadcrumbs, so the only way out is browser back: {}",
            missing.join(", ")
        );
    }
}

#[cfg(test)]
mod docs_footer_link_tests {
    #[test]
    fn the_footer_gates_the_docs_link_on_has_docs() {
        let src = include_str!("layout.rs");
        // The whole VersionFooter body is here; the two invariants:
        //   1. Reads `cfg.has_docs()` before rendering the link.
        //   2. When rendered, the link's `href` is `cfg.docs_url("")`
        //      (an absolute URL derived from the configured base).
        let start = src
            .find("fn VersionFooter()")
            .expect("VersionFooter is defined here");
        let body = &src[start..];
        let end = body.find("\n}\n").expect("body is closed");
        let body = &body[..end];
        assert!(
            body.contains("cfg.has_docs()"),
            "the footer link renders only when has_docs() is true"
        );
        assert!(
            body.contains("cfg.docs_url(\"\")"),
            "the link points at the configured docs base URL"
        );
        assert!(
            body.contains("target: \"_blank\""),
            "the docs link opens in a new tab, matching the sidebar Documentation nav"
        );
        assert!(
            body.contains("rel: \"noopener noreferrer\""),
            "external link carries noopener + noreferrer"
        );
    }

    /// Unconfigured means both surfaces (sidebar `DocsNavItem` and the
    /// footer link added here) render nothing. The one shared predicate
    /// is `cfg.has_docs()`; asserting both call sites read it keeps them
    /// impossible to drift.
    #[test]
    fn both_docs_surfaces_read_the_same_predicate() {
        let src = include_str!("layout.rs");
        // Sidebar entry: `if cfg.has_docs() { DocsNavItem { ... } }`.
        assert!(
            src.contains("if cfg.has_docs() {\n                    DocsNavItem "),
            "the sidebar DocsNavItem gate stays on cfg.has_docs()"
        );
        // Footer entry: same predicate, wrapped in `.then(|| ...)`.
        assert!(
            src.contains("cfg.has_docs().then(|| cfg.docs_url(\"\"))"),
            "the footer link gate reads the same cfg.has_docs()"
        );
    }
}
