//! mokosh-contact-login prompt 005: contact-plane login page.
//!
//! Mounted at `/portal/{slug}/login` via the `ContactHandleLogin`
//! wrapper (`src/lib.rs`), which forwards here whenever the URL
//! handle does NOT match the 9-digit Company ID shape (i.e. a legacy
//! Crockford slug bookmark). Public (no `AuthGuard`). The slug
//! arrives as a component prop so no `window.location` scraping is
//! needed to route the visitor back on failure. On success the
//! contact-session tokens land in the in-memory + localStorage
//! holders (`hooks::fetch::api::set_contact_*_token`) and the
//! visitor is navigated to `/dashboard`, where the same mokosh
//! workspace routes render but subsequent fetches carry the contact
//! JWT (`typ: "contact"`, minted by the server in prompt 004).
//!
//! Before painting the slug-based form, this
//! page fires `GET /contact/portal/{slug}/resolve-to-portal-id` on
//! mount. On 200 (`{ portal_id: N }`), `nav.replace` the visitor
//! into the Portal-ID-scoped page so live invitation emails
//! transparently migrate. On 404 / any error, the slug form still
//! renders as a fallback so a mid-transition visitor is never
//! stranded (the server's dual-accept path still honours slug
//! logins during the compat window).

use dioxus::prelude::*;
use serde::{Deserialize, Serialize};

use crate::components::{AuthLayout, Button, ButtonVariant, Input};
use crate::Route;

/// Server response shape for
/// `GET /api/v1/contact/portal/{slug}/resolve-to-portal-id`.
/// A 200 with a numeric `portal_id` means the slug maps
/// to a Company that has been assigned a Company ID; 404 means the
/// slug is unknown or has not been backfilled yet.
#[derive(Deserialize, Clone, Debug)]
struct ResolveToPortalIdResp {
    #[serde(default)]
    portal_id: Option<i64>,
}

#[derive(Serialize)]
struct LoginBody {
    slug: String,
    email: String,
    password: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    mfa_code: Option<String>,
}

#[derive(Deserialize, Clone, Debug)]
struct LoginResp {
    #[serde(default)]
    access_token: String,
    #[serde(default)]
    refresh_token: String,
    #[serde(default)]
    mfa_required: bool,
    // Snapshot of the authenticated contact, populated on the full
    // session return. Prompt 006 pulls `caps` off this into the
    // capability hook so the sidebar and row actions gate off the
    // fresh claim without another round-trip.
    #[serde(default)]
    contact: Option<ContactSnippet>,
}

// SPEC-6.2.4: defaults every field on absence so an older server payload still decodes.
#[derive(Deserialize, Clone, Debug, Default)]
struct ContactSnippet {
    #[serde(default)]
    caps: Vec<String>,
    /// Company UUID this session is scoped to.
    /// Optional so an older server that omits the field still
    /// deserialises; the store is left at `None` and pages fall back
    /// to their previous URL-derived path.
    #[serde(default)]
    company_id: Option<uuid::Uuid>,
    /// The UUID of the Contact behind this session. Optional
    /// so an older server that omits the field still deserialises;
    /// the store is left at `None` and ticket-detail ownership gates
    /// fall closed.
    #[serde(default)]
    contact_id: Option<uuid::Uuid>,
}

/// Outcome of fetching the public host hint, split so a 404 (the
/// portal slug does not exist) is distinguishable from a 500 or a
/// network failure (the server knows, but is not answering). Only
/// the first arm renders the "Portal not found" card; the other two
/// fall through to the sign-in form.
#[derive(Debug, Clone)]
enum HostLookup {
    Found(Box<HostHint>),
    NotFound,
    TransportError,
}

/// Public host hint served at `GET /contact/portal/{slug}/host` per
/// prompt 004. Not authenticated; used to paint the branding block
/// and the "portal not available" splash when the owning tenant is
/// not active.
#[derive(Deserialize, Clone, Debug)]
struct HostHint {
    #[serde(default)]
    company_name: String,
    // The "at {tenant_display_name}" heading suffix was dropped
    // here for parity with `portal_id_login.rs`. Field is kept on the
    // wire (accepted + ignored) so a future payload that ships it
    // does not fail deserialise.
    #[serde(default, rename = "tenant_display_name")]
    #[allow(dead_code)]
    _tenant_display_name: String,
    #[serde(default)]
    tenant_status: String,
    /// Merged brand painted
    /// on the legacy slug login page too.
    #[serde(default)]
    effective_branding: crate::hooks::branding::EffectiveBranding,
}

#[component]
pub fn ContactLoginPage(slug: String) -> Element {
    // A link that brought this customer here may name the page it
    // really wanted. Captured on arrival, because signing in replaces the URL
    // several times over and the query string does not survive the hops.
    use_hook(super::next_target::remember_from_query);
    let nav = use_navigator();
    let mut email = use_signal(String::new);
    let mut password = use_signal(String::new);
    let mut mfa_code = use_signal(String::new);
    let mut mfa_needed = use_signal(|| false);
    let mut error = use_signal(String::new);
    let mut saving = use_signal(|| false);

    // Resolve-and-redirect. Fire once on
    // mount; if the server maps this slug to a Company ID, hop the
    // visitor into the Portal-ID-scoped page. Any failure (404,
    // network, or 5xx) falls through to the slug form below - the
    // server's dual-accept login still honours the slug during the
    // compat window, so a mid-transition visitor is never stranded.
    // SPEC-6.6.5: this on-mount redirect and the host-hint fetch below both fire on mount.
    let slug_for_resolve = slug.clone();
    use_effect(move || {
        let slug = slug_for_resolve.clone();
        spawn(async move {
            #[cfg(feature = "web")]
            {
                // SPEC-6.7.7: resolve the legacy slug to a Company ID.
                let path = format!("/contact/portal/{slug}/resolve-to-portal-id");
                if let Ok(resp) =
                    crate::hooks::fetch::api::get_typed::<ResolveToPortalIdResp>(&path).await
                {
                    if let Some(pid) = resp.portal_id {
                        nav.replace(Route::ContactHandleLogin {
                            handle: pid.to_string(),
                        });
                    }
                }
            }
            #[cfg(not(feature = "web"))]
            {
                let _ = slug;
            }
        });
    });

    let slug_for_host = slug.clone();
    let host_resource: Resource<HostLookup> = use_resource(move || {
        let slug = slug_for_host.clone();
        async move {
            #[cfg(feature = "web")]
            {
                // SPEC-6.7.7: fetch the host/branding hint.
                let path = format!("/contact/portal/{slug}/host");
                match crate::hooks::fetch::api::get_typed::<HostHint>(&path).await {
                    Ok(hint) => HostLookup::Found(Box::new(hint)),
                    // Only a 404 means "this portal slug does not exist";
                    // any other failure (500, network, decode) is a
                    // server-side wobble and must NOT render the
                    // "Portal not found" splash. SPEC-6.5.8: log a warning
                    // and keep rendering the sign-in form on failure.
                    Err(crate::hooks::fetch::api::ApiError::Status { code: 404, .. }) => {
                        HostLookup::NotFound
                    }
                    Err(e) => {
                        tracing::warn!("portal host hint load failed for {slug}: {e}");
                        HostLookup::TransportError
                    }
                }
            }
            #[cfg(not(feature = "web"))]
            {
                let _ = slug;
                HostLookup::TransportError
            }
        }
    });

    let host_snap = host_resource.read_unchecked();
    // Paint the merged brand into the global signal on
    // the legacy slug login page too, so a stale-URL visitor still
    // sees the branded shell.
    #[cfg(feature = "web")]
    if let Some(HostLookup::Found(h)) = &*host_snap {
        crate::hooks::branding::set_effective_branding(h.effective_branding.clone());
    }
    let host: Option<Box<HostHint>> = match &*host_snap {
        Some(HostLookup::Found(h)) => Some(h.clone()),
        _ => None,
    };
    let company_name = host
        .as_ref()
        .map(|h| h.company_name.trim().to_string())
        .filter(|s| !s.is_empty());
    let tenant_status = host
        .as_ref()
        .map(|h| h.tenant_status.trim().to_ascii_lowercase())
        .unwrap_or_default();
    let host_loaded = host.is_some();
    // Hide the form entirely when the owning tenant
    // is suspended / terminated. A missing host hint (network / 404)
    // falls through to the form so a bad slug still lets the visitor
    // see a coherent page (submit will 401 or fail closed).
    // SPEC-6.1.12: replace the form with the unavailable-portal notice when not active.
    let tenant_inactive = host_loaded && tenant_status != "active";

    // Drop the "at {tenant_display_name}" suffix here too
    // for parity with the Portal-ID-scoped page.
    // Prefer brand display_name over CRM company_name
    // so the heading matches the wordmark above the card. See the
    // matching note in `portal_id_login.rs` for the rationale.
    let brand = crate::hooks::branding::EFFECTIVE_BRANDING.read();
    let heading_label = brand
        .display_name
        .clone()
        .filter(|s| !s.is_empty())
        .or_else(|| company_name.clone())
        .filter(|s| !s.is_empty());
    let heading = match heading_label {
        Some(cn) => format!("Sign in to {cn}"),
        _ => "Sign in to your portal".to_string(),
    };

    let slug_for_submit = slug.clone();
    // SPEC-6.6.1: ignore a submit while a previous one is still in flight.
    let mut submit = move |_| {
        if saving() {
            return;
        }
        let em = email.read().trim().to_string();
        let pw = password.read().clone();
        if em.is_empty() || pw.is_empty() {
            error.set("Enter your email and password.".to_string());
            return;
        }
        let mfa_raw = mfa_code.read().trim().to_string();
        let mfa = if mfa_raw.is_empty() {
            None
        } else {
            Some(mfa_raw)
        };
        let slug = slug_for_submit.clone();
        saving.set(true);
        error.set(String::new());
        spawn(async move {
            #[cfg(feature = "web")]
            {
                use crate::hooks::fetch::api::ApiError;
                let body = LoginBody {
                    slug: slug.clone(),
                    email: em,
                    password: pw,
                    mfa_code: mfa,
                };
                // SPEC-6.7.7: contact sign-in call.
                match crate::hooks::fetch::api::post_typed::<LoginResp, _>(
                    "/contact/auth/login",
                    &body,
                )
                .await
                {
                    Ok(resp) if resp.mfa_required => {
                        mfa_needed.set(true);
                        error
                            .set("Enter the 6-digit code from your authenticator app.".to_string());
                    }
                    Ok(resp) => {
                        let caps = resp
                            .contact
                            .as_ref()
                            .map(|c| c.caps.clone())
                            .unwrap_or_default();
                        let company_id = resp.contact.as_ref().and_then(|c| c.company_id);
                        let contact_id = resp.contact.as_ref().and_then(|c| c.contact_id);
                        // The two planes are mutually exclusive
                        // within one browser origin. Clear any staff bearer
                        // + its sessionStorage bundle BEFORE we write the
                        // fresh contact session so the tab reads as a
                        // contact from this point on.
                        // SPEC-6.4.1: clear any staff session before installing a contact one.
                        crate::hooks::fetch::api::on_contact_signin_clear_staff_side();
                        crate::hooks::fetch::api::set_contact_access_token(Some(resp.access_token));
                        crate::hooks::fetch::api::set_contact_refresh_token(Some(
                            resp.refresh_token,
                        ));
                        crate::hooks::fetch::api::set_contact_last_slug(&slug);
                        // Hydrate the session's Company scope.
                        crate::hooks::fetch::api::set_contact_company_id(company_id);
                        // Hydrate the session's Contact UUID
                        // so the ticket-detail Edit button can gate on
                        // ownership.
                        crate::hooks::fetch::api::set_contact_id(contact_id);
                        crate::hooks::capabilities::set_contact_capabilities(Some(caps));
                        // The page the link that brought them
                        // named, else the dashboard, which is where this
                        // always went.
                        // SPEC-6.4.10: always navigate through the sanitized next-target.
                        nav.replace(super::next_target::landing());
                    }
                    // SPEC-6.4.7: identical failure text regardless of account existence.
                    Err(ApiError::Status { code: 401, .. }) => {
                        error.set(super::PORTAL_SIGN_IN_FAILED.to_string());
                    }
                    Err(e) => error.set(e.user_message()),
                }
            }
            #[cfg(not(feature = "web"))]
            {
                let _ = slug;
            }
            saving.set(false);
        });
    };

    // `/portal/<bad-slug>/login` resolved as an
    // unbranded generic sign-in form + a submit that would always
    // 401. Detect the "host fetch resolved, no such portal" case
    // (the HostLookup::NotFound variant, distinct from the still-
    // loading None of the Resource wrapper AND from the transport
    // error case) and render a proper "Portal not found" card that
    // steers the visitor to `/portal/login` (step 1 by Company ID).
    // A server-side wobble (500, network, decode) is HostLookup::
    // TransportError and falls through to the sign-in form so a
    // visitor during an outage still sees a coherent page.
    // tenant_inactive still wins if the host DID resolve but the
    // tenant is suspended.
    let host_not_found = matches!(&*host_snap, Some(HostLookup::NotFound));
    // SPEC-6.1.12: email/password/MFA fields, replaced by the unavailable notice when inactive.
    rsx! {
        AuthLayout {
            if host_not_found {
                div { class: "text-center mb-6",
                    h1 { class: "text-2xl font-semibold text-content", "Portal not found" }
                    p { class: "mt-2 text-sm text-content",
                        "This portal link isn't valid. Check the URL your MSP sent you, or use your Company ID instead."
                    }
                    div { class: "mt-4",
                        Link {
                            to: Route::ContactGenericLogin {},
                            class: "text-accent hover:underline text-sm",
                            "Sign in with your Company ID"
                        }
                    }
                }
            } else if tenant_inactive {
                div { class: "text-center mb-6",
                    h1 { class: "text-2xl font-semibold text-content", "This portal is not available" }
                    p { class: "mt-2 text-sm text-content",
                        "Contact your account owner for help."
                    }
                }
            } else {
                div { class: "text-center mb-6",
                    h1 { class: "text-2xl font-semibold text-content", "{heading}" }
                    p { class: "mt-2 text-sm text-content",
                        "Enter your email and password."
                    }
                }
                form {
                    class: "space-y-4",
                    onsubmit: move |evt: Event<FormData>| {
                        evt.prevent_default();
                        submit(());
                    },
                    Input {
                        name: "email",
                        label: "Email",
                        r#type: "email".to_string(),
                        value: email(),
                        required: true,
                        disabled: saving(),
                        oninput: move |e: FormEvent| {
                            error.set(String::new());
                            email.set(e.value());
                        },
                    }
                    Input {
                        name: "password",
                        label: "Password",
                        r#type: "password".to_string(),
                        value: password(),
                        required: true,
                        disabled: saving(),
                        oninput: move |e: FormEvent| {
                            error.set(String::new());
                            password.set(e.value());
                        },
                    }
                    if mfa_needed() {
                        Input {
                            name: "mfa_code",
                            label: "Authentication code",
                            r#type: "text".to_string(),
                            value: mfa_code(),
                            disabled: saving(),
                            oninput: move |e: FormEvent| {
                                error.set(String::new());
                                mfa_code.set(e.value());
                            },
                        }
                    }
                    if !error().is_empty() {
                        p { role: "alert", class: "text-sm text-red-600 dark:text-red-400", "{error}" }
                    }
                    div { class: "pt-2 space-y-2",
                        Button {
                            variant: ButtonVariant::Primary,
                            disabled: saving(),
                            loading: saving(),
                            r#type: "submit".to_string(),
                            class: "w-full".to_string(),
                            "Sign in"
                        }
                        // The MSP owns the client relationship and
                        // therefore owns the reset. This was a button to a
                        // self-service reset page; that page and the route
                        // behind it are gone, so what stands here is the
                        // guidance that replaces them.
                        p { class: "pt-1 text-sm text-muted text-center",
                            {super::PORTAL_FORGOT_PASSWORD_GUIDANCE}
                        }
                    }
                    // Magic-link escape hatch.
                    // Hands the typed email over via the `?email=`
                    // query so the finder can pre-fill without a
                    // re-type.
                    //
                    // An offer rather than a footnote. It used to
                    // be a plain link deliberately kept from competing with
                    // the sign-in button, which is right for a customer who
                    // HAS a password and wrong for the one who never set one,
                    // and the second is who ends up reading it.
                    div { class: "pt-4 mt-2 border-t border-line space-y-2 text-center",
                        p { class: "pt-3 text-sm text-muted", {super::PORTAL_NO_PASSWORD_PROMPT} }
                        {
                            let hop_email = email.read().trim().to_string();
                            rsx! {
                                Link {
                                    to: Route::ContactMagicLinkLogin { email: hop_email },
                                    class: "inline-block text-sm font-medium text-accent hover:underline",
                                    {super::PORTAL_NO_PASSWORD_ACTION}
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod host_lookup_tests {
    use super::HostLookup;

    /// `matches!` mirror of the `host_not_found` check in
    /// `ContactHandleLogin`, made addressable so the tests can hit it
    /// without a Dioxus runtime. A 404 is the only case that renders the
    /// "Portal not found" splash; a transport error on the host hint
    /// keeps the sign-in form visible so a visitor during a server
    /// wobble is not told the portal does not exist.
    fn is_portal_not_found(outcome: Option<&HostLookup>) -> bool {
        matches!(outcome, Some(HostLookup::NotFound))
    }

    #[test]
    fn still_loading_is_not_portal_not_found() {
        assert!(!is_portal_not_found(None));
    }

    #[test]
    fn explicit_404_is_portal_not_found() {
        assert!(is_portal_not_found(Some(&HostLookup::NotFound)));
    }

    #[test]
    fn transport_error_is_not_portal_not_found() {
        assert!(!is_portal_not_found(Some(&HostLookup::TransportError)));
    }
}
