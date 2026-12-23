//! Staff-side tenant
//! branding editor at `/settings/branding`.
//!
//! The Company detail page carries a per-Company override editor;
//! THIS page edits the MSP-wide defaults every Company
//! inherits from. Uses the same shared `BrandingEditor` component in
//! its `StaffTenant` plane variant.
//!
//! Load: `GET /api/v1/tenants/current` returns the full tenant DTO;
//! we pluck `branding` out for the editor. Save: `PUT
//! /api/v1/tenants/current` with `{"branding": {...}}` (JSONB merge
//! server-side). Asset uploads go
//! through the new `PUT /api/v1/tenants/current/branding/{asset}`
//! multipart route.
//!
//! Gate: `role.is_admin()`. Non-admin staff renders
//! `ContentUnavailable`. Contacts on this URL never authenticate
//! against `/tenants/current` (staff-only endpoint) and get a 401
//! from the fetch; the SPA's shared error handling surfaces that.

use dioxus::prelude::*;
use serde::Deserialize;

use crate::components::{
    BrandingEditor, BrandingPlane, Card, Checkbox, ContentUnavailable, ErrorBanner,
};
use crate::hooks::branding::{CompanyBranding, TenantBranding};
use crate::Route;

#[derive(Clone, Debug, Deserialize, Default)]
struct TenantSnippet {
    #[serde(default)]
    branding: TenantBranding,
    /// Tier-1 of the portal enablement chain.
    /// `false` here disables portals for the whole MSP;
    /// flipping to `true` unlocks Company-level tier-2 enablement.
    #[serde(default)]
    portal_module_enabled: bool,
}

#[component]
pub fn SettingsBrandingPage() -> Element {
    // Every hook fires BEFORE the not-admin early return.
    // Otherwise the render that takes the exit leaves the component a
    // hook short and the next render panics dioxus-core.
    // SPEC-11.36.2: hooks stay above the admin early return.
    let auth = crate::hooks::auth::use_auth();
    // SPEC-11.36.3: tenant load; SPEC-11.36.4: failure is logged.
    let mut resource = use_resource(|| async {
        let _reachable = crate::hooks::use_server_reachable();
        crate::hooks::fetch::api::get_authed::<TenantSnippet>("/tenants/current")
            .await
            .inspect_err(|e| tracing::error!("tenant branding load failed: {e}"))
            .ok()
    });
    let mut error: Signal<String> = use_signal(String::new);
    let mut saving = use_signal(|| false);
    // Tier-1 toggle-save signals. Hoisted above
    // the not-admin early return with the rest of the hooks.
    let mut toggle_saving = use_signal(|| false);
    let mut toggle_error: Signal<String> = use_signal(String::new);
    let is_admin = auth.read().is_admin();
    // SPEC-11.36.1: admin-only gate.
    if !is_admin {
        return rsx! {
            ContentUnavailable {
                title: "Portal branding".to_string(),
                show_dashboard_link: true,
            }
        };
    }

    let snap = resource.read_unchecked();
    let current: CompanyBranding = match &*snap {
        Some(Some(t)) => t.branding.clone(),
        _ => CompanyBranding::default(),
    };
    let portal_module_enabled = matches!(&*snap, Some(Some(t)) if t.portal_module_enabled);
    let loading = (*snap).is_none();
    // A failed load is `Some(None)`, which used to render the
    // editor seeded with empty defaults and an unchecked portal toggle; a
    // save from there would overwrite the real branding.
    let load_failed = matches!(&*snap, Some(None));

    // Tier-1 toggle. Save posts
    // `{portal_module_enabled: v}` alone so a flip does not disturb
    // any other tenant field; the server merges via the same JSONB
    // pattern the branding save uses. Refetches on success so the
    // toggle re-hydrates from server state (and the toggle-off case
    // that immediately evicts every portal session gets its state
    // reflected authoritatively). `toggle_saving` + `toggle_error`
    // hooks are declared above the not-admin early return; the closure
    // below just captures them.
    // SPEC-11.38.2: body carries only the flag; SPEC-11.38.3: in-flight guard.
    let mut on_toggle_module = move |next: bool| {
        if toggle_saving() {
            return;
        }
        toggle_saving.set(true);
        toggle_error.set(String::new());
        spawn(async move {
            let body = serde_json::json!({ "portal_module_enabled": next });
            match crate::hooks::fetch::api::put_authed_typed::<serde_json::Value, _>(
                "/tenants/current",
                &body,
            )
            .await
            {
                Ok(_) => {
                    // SPEC-11.38.4: toast text names the session-eviction side effect.
                    crate::hooks::toast::push_toast(
                        crate::components::AlertType::Success,
                        if next {
                            "Portal module enabled for this tenant.".to_string()
                        } else {
                            "Portal module disabled. Live portal sessions will end on their next request."
                                .to_string()
                        },
                    );
                    resource.restart();
                }
                Err(e) => {
                    // SPEC-11.38.5
                    toggle_error.set(format!("Save failed: {e}"));
                }
            }
            toggle_saving.set(false);
        });
    };

    // SPEC-11.37.1, SPEC-11.37.2: branding-only body, in-flight guard.
    let on_save = move |block: CompanyBranding| {
        if saving() {
            return;
        }
        saving.set(true);
        error.set(String::new());
        spawn(async move {
            // `PUT /tenants/current` shape mirrors `UpdateTenantRequest`
            // (subset via `serde(default)`). Wire body just needs
            // `branding: <object>`; the JSONB merge on the server
            // treats missing keys as leave-alone and explicit `null`
            // as clear.
            let body = serde_json::json!({ "branding": block });
            match crate::hooks::fetch::api::put_authed_typed::<serde_json::Value, _>(
                "/tenants/current",
                &body,
            )
            .await
            {
                Ok(_) => {
                    // SPEC-11.37.3
                    // Use the shared toast infra so the
                    // "saved" confirmation lands above the fold, not
                    // as inline text below the card that could scroll
                    // off screen.
                    crate::hooks::toast::push_toast(
                        crate::components::AlertType::Success,
                        "Tenant branding saved.".to_string(),
                    );
                    resource.restart();
                }
                Err(e) => {
                    // SPEC-11.37.4
                    error.set(format!("Save failed: {e}"));
                }
            }
            saving.set(false);
        });
    };

    rsx! {
        // SPEC-11.36.6
        div { class: "max-w-5xl mx-auto space-y-6 p-6",
            // The way out. Appearance, the TV view and every other
            // settings leaf carry this; this page did not, so the only exit was
            // browser back.
            crate::pages::settings::SettingsBreadcrumb { current: Route::SettingsBranding {} }
            div {
                h1 { class: "text-2xl font-semibold text-content", "Portal branding" }
                p { class: "text-sm text-muted mt-1",
                    "Set the defaults every client portal in your MSP inherits. A Company can still override any field from its own Branding card on the Company detail page."
                }
            }
            // SPEC-11.36.5: loading text replaces the card and editor.
            if loading {
                p { class: "text-sm text-muted", "Loading branding…" }
            } else if load_failed {
                ErrorBanner { "Could not load the current branding, so it cannot be edited here. Refresh the page to try again." }
            } else {
                // P2-14: the cards below each render an `h3`; without this
                // `h2` the page jumps straight from `h1` to `h3`.
                h2 { class: "sr-only", "Editor" }
                // The tier-1 toggle sits above the
                // branding editor since it gates whether the whole
                // portal surface is reachable at all. Turning off
                // evicts every live portal session (mirrors the
                // tenant-suspend semantic one tier down);
                // the toast message names that side-effect so the
                // operator is not surprised.
                // SPEC-11.38.1
                Card {
                    title: "Portal module".to_string(),
                    subtitle: "The portal module gates whether any client Company under this tenant can offer a portal. Off = the whole surface is unreachable; on = Company Admins can enable the portal for individual Companies from each Company's detail page.".to_string(),
                    div { class: "space-y-2 max-w-2xl",
                        Checkbox {
                            name: "portal_module_enabled",
                            label: "Portals enabled for this tenant",
                            checked: portal_module_enabled,
                            help: "Turning this off signs out every portal user across every Company on their next request.",
                            disabled: toggle_saving(),
                            onchange: move |e: FormEvent| on_toggle_module(e.checked()),
                        }
                        if !toggle_error().is_empty() {
                            p { role: "alert", class: "text-sm text-red-600 dark:text-red-400", "{toggle_error}" }
                        }
                    }
                }
                // SPEC-11.36.7, SPEC-11.37.5
                BrandingEditor {
                    current,
                    tenant_defaults: TenantBranding::default(),
                    plane: BrandingPlane::StaffTenant,
                    disabled: saving(),
                    on_save,
                    on_asset_saved: move |_| {
                        resource.restart();
                        crate::hooks::toast::push_toast(
                            crate::components::AlertType::Success,
                            "Asset saved.".to_string(),
                        );
                    },
                }
                if !error().is_empty() {
                    p { role: "alert", class: "text-sm text-red-600 dark:text-red-400", "{error}" }
                }
            }
        }
    }
}

/// A failed tenant load rendered editable empty branding.
#[cfg(test)]
mod branding_load_tests {
    #[test]
    fn a_failed_load_shows_no_editor() {
        let src = include_str!("settings_branding.rs");
        let head = &src[..src.find("mod branding_load_tests").expect("this module")];
        assert!(head.contains("let load_failed = matches!(&*snap, Some(None));"));
        let failed = head
            .find("} else if load_failed {")
            .expect("the failure branch");
        let editor = head.find("BrandingEditor {").expect("the editor");
        assert!(
            failed < editor,
            "the failure is decided before the editor renders"
        );
    }

    /// P2-14: the loaded branch's cards each render an `h3`, so the page
    /// needs an `h2` between its own `h1` and them or it skips a level.
    #[test]
    fn the_loaded_branch_has_an_h2_before_its_cards() {
        let src = include_str!("settings_branding.rs");
        let head = &src[..src.find("mod branding_load_tests").expect("this module")];
        let h1 = head.find("h1 {").expect("the page h1");
        let h2 = head
            .find("h2 {")
            .expect("an h2 between the h1 and the cards");
        let card = head.find("Card {").expect("the first card");
        assert!(
            h1 < h2 && h2 < card,
            "expected h1 -> h2 -> Card, got h1@{h1} h2@{h2} Card@{card}"
        );
    }
}
