//! Profile page (mokosh-side).
//!
//! Three sections, layered from "identity owned by Bunyip" through
//! "tenant-scoped fields on the mokosh user row" to "local-only UI
//! preferences":
//!
//! 1. **Bunyip identity strip.** Full name, email, and role, sourced
//!    from `AuthContext` (which the SPA hydrates from the OIDC
//!    id_token + a periodic `/v1/auth/me` refresh against bunyip).
//!    Read-only here; editing requires the "Account settings" button
//!    that bounces over to bunyip-web's `/settings`.
//!
//! 2. **Personal info.** Title, mobile, timezone, and date/time
//!    format. Lives on mokosh-server's `users` row, edited via
//!    `GET` + `PUT /api/v1/auth/me`. mokosh-server's
//!    `update_current_user` handler already strips role / status from
//!    the inbound request, so the form does not need to defend
//!    against escalation.
//!
//! 3. **Preferences.** Time format, first day of week, and duration
//!    format. Persisted to `localStorage` via `utils::prefs`; no server
//!    round-trip. Applies immediately. Theme and accent live in
//!    Settings > Appearance, linked from the card header.
//!
//! The cards sit in one `max-w-5xl` column gapped with `space-y-6`, and
//! each takes its heading from `Card`'s `title` / `subtitle`.

use dioxus::prelude::*;
use serde::{Deserialize, Serialize};

use crate::components::{
    button_class, use_page_title, ArrowTopRightOnSquareIcon, Badge, BadgeVariant, BannerTone,
    Button, ButtonSize, ButtonVariant, Card, ErrorBanner, IconSize, Input, Modal, ModalSize,
    PageHeader, Select, SelectOption, StatusBanner,
};
use crate::utils::datetime::{format_user_datetime, preset_label, token_warnings, PRESET_FORMATS};
use crate::utils::prefs;
use crate::Route;

/// Subset of mokosh-server's `UserResponse` the profile screen reads.
/// Mirrors the shape returned by `GET /api/v1/auth/me`; fields not
/// rendered here are dropped at deserialise time.
#[derive(Clone, Debug, PartialEq, Deserialize)]
struct MeResponse {
    #[serde(default)]
    mobile: Option<String>,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    timezone: String,
    /// Per-user date/time format string. None means "use the
    /// browser locale" (the legacy rendering behaviour).
    #[serde(default)]
    date_format_string: Option<String>,
    /// Whether mokosh-server's own TOTP second factor is
    /// enrolled. Was decoded and discarded; now feeds [`MfaCard`].
    #[serde(default)]
    mfa_enabled: bool,
}

/// Subset of mokosh-server's `ContactMe` the contact-facing
/// profile screen reads. Mirrors the shape returned by
/// `GET /api/v1/contact/auth/me`. Fields not rendered here are dropped
/// at deserialise time.
#[derive(Clone, Debug, PartialEq, Deserialize)]
struct ContactMeResponse {
    #[serde(default)]
    first_name: String,
    #[serde(default)]
    last_name: String,
    /// Display-only for contacts; staff CRM owns the identity, so this
    /// is rendered but the form has no submit path for it.
    #[serde(default)]
    email: String,
    #[serde(default)]
    phone: Option<String>,
    #[serde(default)]
    mobile: Option<String>,
    #[serde(default)]
    timezone: String,
    #[serde(default)]
    company_name: Option<String>,
}

/// Body for `PUT /api/v1/contact/auth/me`. Omits `email` (staff owns
/// contact identity per prompt 013a). Every field is optional so a
/// partial edit sends only the touched fields.
#[derive(Clone, Debug, Default, Serialize)]
struct UpdateContactMeRequest {
    #[serde(skip_serializing_if = "Option::is_none")]
    first_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    last_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    phone: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    mobile: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    timezone: Option<String>,
}

/// Body sent on `PUT /api/v1/auth/me`. Matches mokosh-server's
/// `UpdateUserRequest`; fields not editable from this screen are
/// omitted so the server's existing validation rejects any attempt to
/// change them. Empty optionals are sent as `None` (no-op on the
/// server) rather than empty strings.
///
/// `first_name`, `last_name` and `phone` are
/// deliberately absent from the wire even though the form still binds them
/// to input signals for display. Bunyip is the identity source of truth for
/// the names + phone; mokosh keeps them as a read-only cache refreshed on
/// every login via `upsert_user_from_oidc`. Sending them here was worse than
/// not asking: the user typed a new name, hit Save, saw a "Saved" toast, and
/// the request reached no column. The input fields stay visible so the user
/// can see the current bunyip-sourced values; the wire strips them so the
/// request stops pretending to persist edits it never persisted. Nothing
/// here may send a field the server does not accept.
// SPEC-6.4.19: omit first_name/last_name/phone; include mobile.
#[derive(Clone, Debug, Serialize)]
struct UpdateMeRequest {
    mobile: Option<String>,
    title: Option<String>,
    timezone: Option<String>,
    /// Send the picked preset back as a non-empty string, or
    /// `None` to clear the pref and fall back to the browser locale.
    date_format_string: Option<String>,
}

// ── MFA enrolment ───────────────────────────────────────────────────────────
//
// mokosh-server mounts `POST /me/mfa/setup`, `/me/mfa/enable`,
// `/me/mfa/disable` (`mokosh-server/src/modules/auth/routes.rs:115-117`)
// against its own identity plane, independent of the Bunyip hub. This is the
// standalone-mode path: gated on `!has_issuer()` at the call site in
// `StaffProfilePage`, mirroring the account-settings hub-link gate. Each wire
// shape below is a local mirror rather than `mokosh_types::auth`'s type
// directly: the server's `MfaSetupResponse` / `MfaEnableResponse` derive only
// `Serialize` and its `MfaEnableRequest` / `MfaDisableRequest` derive only
// `Deserialize` (each derives the direction it needs on the server, not the
// direction a client needs), so this page cannot bind them as-is. Same
// pattern as `MeResponse` / `UpdateMeRequest` above; the guard functions in
// the shared-DTO contract module below pin every field against the real type.

/// `POST /me/mfa/setup` response: a freshly generated TOTP secret plus its
/// `otpauth://` provisioning URI. `mfa_enabled` stays false until confirmed
/// via [`MfaEnableRequest`].
#[derive(Clone, Debug, Deserialize)]
struct MfaSetupResponse {
    secret: String,
    provisioning_uri: String,
}

/// Body for `POST /me/mfa/enable`: the 6-8 digit TOTP code proving
/// possession of the secret from [`MfaSetupResponse`].
#[derive(Clone, Debug, Serialize)]
struct MfaEnableRequest {
    code: String,
}

/// `POST /me/mfa/enable` response: 10 single-use recovery codes, shown
/// exactly once. The server persists only their hashes.
#[derive(Clone, Debug, Deserialize)]
struct MfaEnableResponse {
    recovery_codes: Vec<String>,
}

/// Body for `POST /me/mfa/disable`: the current password, re-checked
/// server-side so a stolen session cannot weaken the account silently.
#[derive(Clone, Debug, Serialize)]
struct MfaDisableRequest {
    password: String,
}

fn optional_field(s: &str) -> Option<String> {
    let trimmed = s.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

// ── Timezone dropdown ───────────────────────────────────────────────────────
//
// A curated, alphabetised list of IANA tz names covering the regions
// mokosh customers actually serve. NOT exhaustive (the IANA database
// has ~600 zones); the goal is a usable picker, not a full atlas.
// `Etc/UTC` stays at the top because it is the schema default and
// what JIT-provisioned rows arrive with. If the user's stored
// timezone is not in this list, the form prepends it as a "(current)"
// entry so saving does not silently overwrite an unknown choice.
const COMMON_TIMEZONES: &[(&str, &str)] = &[
    ("Etc/UTC", "UTC (Coordinated Universal Time)"),
    // Americas
    ("America/Anchorage", "America/Anchorage (Alaska)"),
    ("America/Chicago", "America/Chicago (Central US)"),
    ("America/Denver", "America/Denver (Mountain US)"),
    ("America/Halifax", "America/Halifax (Atlantic Canada)"),
    ("America/Los_Angeles", "America/Los Angeles (Pacific US)"),
    ("America/Mexico_City", "America/Mexico City"),
    ("America/New_York", "America/New York (Eastern US)"),
    ("America/Phoenix", "America/Phoenix (Arizona, no DST)"),
    ("America/Sao_Paulo", "America/Sao Paulo"),
    ("America/Toronto", "America/Toronto"),
    ("America/Vancouver", "America/Vancouver"),
    ("Pacific/Honolulu", "Pacific/Honolulu (Hawaii)"),
    // Europe
    ("Europe/Amsterdam", "Europe/Amsterdam"),
    ("Europe/Berlin", "Europe/Berlin"),
    ("Europe/Dublin", "Europe/Dublin"),
    ("Europe/Helsinki", "Europe/Helsinki"),
    ("Europe/Lisbon", "Europe/Lisbon"),
    ("Europe/London", "Europe/London"),
    ("Europe/Madrid", "Europe/Madrid"),
    ("Europe/Paris", "Europe/Paris"),
    ("Europe/Rome", "Europe/Rome"),
    ("Europe/Stockholm", "Europe/Stockholm"),
    ("Europe/Warsaw", "Europe/Warsaw"),
    ("Europe/Zurich", "Europe/Zurich"),
    // Africa / Middle East
    ("Africa/Cairo", "Africa/Cairo"),
    ("Africa/Johannesburg", "Africa/Johannesburg"),
    ("Asia/Dubai", "Asia/Dubai"),
    ("Asia/Jerusalem", "Asia/Jerusalem"),
    ("Asia/Riyadh", "Asia/Riyadh"),
    // Asia
    ("Asia/Hong_Kong", "Asia/Hong Kong"),
    ("Asia/Karachi", "Asia/Karachi"),
    ("Asia/Kolkata", "Asia/Kolkata (India)"),
    ("Asia/Seoul", "Asia/Seoul"),
    ("Asia/Shanghai", "Asia/Shanghai"),
    ("Asia/Singapore", "Asia/Singapore"),
    ("Asia/Tokyo", "Asia/Tokyo"),
    // Australia / Pacific
    ("Australia/Brisbane", "Australia/Brisbane (no DST)"),
    ("Australia/Melbourne", "Australia/Melbourne"),
    ("Australia/Perth", "Australia/Perth"),
    ("Australia/Sydney", "Australia/Sydney"),
    ("Pacific/Auckland", "Pacific/Auckland"),
];

/// Build the option list, prepending the currently-stored value if it
/// isn't already in `COMMON_TIMEZONES` (so a user with an exotic zone
/// can keep it without us silently changing it on save).
fn timezone_options(current: &str) -> Vec<SelectOption> {
    let mut opts: Vec<SelectOption> = COMMON_TIMEZONES
        .iter()
        .map(|(v, l)| SelectOption::new(*v, *l))
        .collect();
    let known = COMMON_TIMEZONES.iter().any(|(v, _)| *v == current);
    if !known && !current.is_empty() {
        opts.insert(
            0,
            SelectOption::new(current, format!("{current} (current)")),
        );
    }
    opts
}

// ── Preference keys ─────────────────────────────────────────────────────────
//
// String prefs use `utils::prefs::get_str/set_str`. Keep the keys
// stable across releases; renaming would silently reset every user.

const PREF_TIME_FORMAT: &str = "mokosh_time_format";
const PREF_FIRST_DAY: &str = "mokosh_first_day_of_week";

/// A contact-plane session sees a different profile body
/// (fetches `/contact/auth/me`, PUTs the same route, email is
/// read-only). Staff sessions fall through to the workspace body.
/// The dispatch happens BEFORE any hook fires (this component owns
/// none) so the hooks-before-return guard stays green: the
/// two bodies live in their own components and each runs its own
/// hooks unconditionally.
#[component]
pub fn ProfilePage() -> Element {
    #[cfg(feature = "web")]
    if crate::hooks::fetch::api::has_contact_session()
        && crate::hooks::fetch::api::current_access_token().is_none()
    {
        return rsx! { ContactProfilePage {} };
    }
    rsx! { StaffProfilePage {} }
}

#[component]
fn StaffProfilePage() -> Element {
    use_page_title("Profile");
    // Keep the actual `/auth/me` failure mode on the resource
    // (status + server message) instead of collapsing every fault into a
    // bare `None`. The banner below surfaces the real reason so the user
    // can hand a concrete fault back without DevTools digging, and so a
    // future regression is observable from the page itself.
    let mut me_resource = use_resource(|| async {
        let _gen = crate::hooks::fetch::active_tenant_generation();
        // Subscribe to reachability so the profile auto-refetches
        // the instant the server comes back (paired with the recovery poll).
        let _reachable = crate::hooks::use_server_reachable();
        #[cfg(feature = "app")]
        {
            // SPEC-6.7.14: load the profile.
            crate::hooks::fetch::api::get_authed_typed::<MeResponse>("/auth/me").await
        }
        #[cfg(not(feature = "app"))]
        {
            Err::<MeResponse, crate::hooks::fetch::api::ApiError>(
                crate::hooks::fetch::api::ApiError::Network("non-app build".into()),
            )
        }
    });

    let snap = me_resource.read_unchecked();

    // /auth/me is this page's PRIMARY resource (the fetched entity
    // the personal-info form edits). A failed load while the server is flagged
    // down is an outage, not a real profile error - render the honest
    // unavailable state (which keeps the nav + banner) instead of the inline
    // "Could not load your profile" error card below. A fetch that fails while
    // the server is still reachable (a 4xx) keeps the error banner
    // with its concrete detail. This early return sits AFTER the only hook in
    // this body (`me_resource`) so hook order is preserved.
    let fetch_failed = matches!(&*snap, Some(Err(_)));
    let reachable = crate::hooks::use_server_reachable();
    if fetch_failed && !reachable {
        return rsx! {
            crate::components::ContentUnavailable { title: "Profile".to_string() }
        };
    }

    rsx! {
        PageHeader {
            title: "Profile",
            subtitle: "Identity, personal info, and your local preferences.",
        }

        // Same focused width as Settings, with the
        // cards gapped instead of stacked edge to edge.
        div { class: "{PROFILE_BODY_CLASS}",
            // Identity strip is rendered unconditionally: it reads
            // from AuthContext (already loaded by the time this page
            // mounts) so it does not block on the mokosh `/auth/me`
            // round-trip.
            IdentityStrip {}

            match &*snap {
                None => rsx! {
                    crate::components::DetailSkeleton {}
                },
                Some(Err(err)) => {
                    let detail = err.to_string();
                    let toast = err.user_message();
                    rsx! {
                        Card {
                            div { class: "py-12 text-center",
                                p { class: "text-sm text-red-600 dark:text-red-400",
                                    "Could not load your profile: {toast}"
                                }
                                p { class: "mt-2 text-xs text-muted",
                                    "Detail: {detail}"
                                }
                            }
                        }
                    }
                }
                Some(Ok(me)) => rsx! {
                    PersonalInfoForm { initial: me.clone() }
                    // mokosh-server's own `/me/mfa/*` routes are the
                    // standalone-mode account-management path; a hub deployment
                    // stays authoritative for MFA (mirrors the profile-hub-link
                    // gate for the links above).
                    // SPEC-6.4.20: MFA is gated on no OIDC issuer configured.
                    if !crate::modules::oidc::OidcConfig::for_current_origin().has_issuer() {
                        MfaCard {
                            mfa_enabled: me.mfa_enabled,
                            onchange: move |_| me_resource.restart(),
                        }
                    }
                },
            }

            PreferencesCard {}

            // Unconditional, unlike MfaCard above. `/auth/logout-all`
            // revokes this SPA's own session table, which exists in every
            // deployment mode, so there is no hub-delegates-this branch here.
            SignOutEverywhereCard {}
        }
    }
}

/// Profile body below `PageHeader`, for staff and contacts alike.
const PROFILE_BODY_CLASS: &str = "mx-auto w-full max-w-5xl space-y-6";

/// What the account-settings corner of the identity strip shows.
/// `has_issuer` mirrors `OidcConfig::has_issuer()`: when true this is a
/// bunyip-fronted deployment and the corner links out to the hub's
/// `/settings` page, where password, 2FA, sessions, and billing are actually
/// editable. When false this is standalone: mokosh-server's own `/me/*`
/// surface (`/me/password`, `/me/sessions`, `/me/mfa/*`, `/me/api-keys`) is
/// unconsumed by this SPA, so rather than link at a Bunyip hub that does not
/// exist in this deployment, the corner says plainly that this page does not
/// manage those yet, with no link.
struct AccountSettingsPanel {
    /// `Some(url)` renders the Bunyip hub link; `None` renders the note alone.
    link_url: Option<String>,
    note: &'static str,
}

fn account_settings_panel(has_issuer: bool, hub_settings_url: &str) -> AccountSettingsPanel {
    if has_issuer {
        AccountSettingsPanel {
            link_url: Some(hub_settings_url.to_string()),
            note: "Name, email, password, 2FA, sessions, and billing are owned by Bunyip. Change them there.",
        }
    } else {
        AccountSettingsPanel {
            link_url: None,
            note:
                "Password, two-factor, sessions, and API keys aren't manageable from this page yet.",
        }
    }
}

/// Top-of-page strip. Pulls the user's identity (name, email, role)
/// from `AuthContext` rather than from the mokosh `/auth/me` payload:
/// `AuthContext` is hydrated from the OIDC id_token at sign-in and
/// then refreshed against bunyip's `/v1/auth/me`, so Bunyip stays
/// authoritative for who the user is. Links over to the Bunyip
/// Account Settings page where these fields are actually editable,
/// gated on `has_issuer()`: standalone deployments have
/// no Bunyip hub to send anyone to, so they get a linkless note
/// instead of a dead link.
///
/// Confirmed: mokosh-server's full settings surface
/// (`src/modules/settings/routes.rs`) is intentionally hub-only and is
/// not consumed by this SPA; profile editing redirects to the Bunyip hub
/// rather than rendering an in-app settings UI.
#[component]
fn IdentityStrip() -> Element {
    let auth = crate::hooks::use_auth();
    let cfg = crate::modules::oidc::OidcConfig::for_current_origin();
    let account_settings_url = cfg.hub_url("/settings");
    let settings_panel = account_settings_panel(cfg.has_issuer(), &account_settings_url);

    let auth_read = auth.read();
    let (full_name, initials, email, role) = match auth_read.user.as_ref() {
        Some(u) => (
            u.full_name(),
            u.initials(),
            u.email.clone(),
            role_display_name(u.role),
        ),
        None => ("Unknown".to_string(), "?".to_string(), String::new(), ""),
    };
    let brand = crate::branding::product_name();
    // The role is this app's, not the Bunyip hub's; the tooltip
    // says so now that the badge carries no "<brand> Role" label.
    let role_tooltip = role_badge_tooltip(&brand);

    rsx! {
        Card {
            div { class: "flex flex-wrap items-center gap-4",
                // Initials disc. The avatar URL pipeline lands as a
                // follow-up; until then we render initials in a
                // gradient pill so the strip is not visually flat.
                div { class: "flex h-16 w-16 shrink-0 items-center justify-center rounded-full bg-gradient-to-br from-blue-500 to-indigo-600 text-white text-xl font-semibold",
                    "{initials}"
                }
                div { class: "flex-1 min-w-0",
                    p { class: "text-xl font-semibold text-content truncate",
                        "{full_name}"
                    }
                    if !email.is_empty() {
                        p { class: "text-sm text-muted truncate",
                            "{email}"
                        }
                    }
                    if !role.is_empty() {
                        span { class: "mt-2 inline-flex", title: "{role_tooltip}",
                            Badge { variant: BadgeVariant::Blue, "{role}" }
                        }
                    }
                }
                div { class: "flex flex-col items-start gap-2 sm:items-end",
                    if let Some(url) = settings_panel.link_url.clone() {
                        a {
                            href: "{url}",
                            class: button_class(ButtonVariant::Secondary, ButtonSize::Medium),
                            "Account settings"
                            ArrowTopRightOnSquareIcon {
                                size: IconSize::Small,
                                class: "ml-2".to_string(),
                            }
                        }
                    }
                    p { class: "max-w-xs text-xs text-muted sm:text-right",
                        "{settings_panel.note}"
                    }
                }
            }
        }
    }
}

/// Role badge's text, e.g. "Owner" rather than the wire's
/// `admin`. `admin` is relabelled "Owner" everywhere a user sees it;
/// the server identifier stays `admin` so RBAC and migrations are unchanged.
/// Exhaustive, so a new role fails the build instead of rendering blank.
fn role_display_name(role: crate::modules::auth::UserRole) -> &'static str {
    use crate::modules::auth::UserRole;
    match role {
        UserRole::SuperAdmin => "Super admin",
        UserRole::Admin => "Owner",
        UserRole::Manager => "Manager",
        UserRole::Technician => "Technician",
        UserRole::Dispatcher => "Dispatcher",
        UserRole::Sales => "Sales",
        UserRole::Finance => "Finance",
        // The server's view-only tier, new in the
        // mokosh-types pin. Labelled here so the build stays exhaustive; the
        // rest of the read-only client work is tracked separately.
        UserRole::ReadOnly => "Read only",
    }
}

/// Role badge's tooltip, naming this app by its brand.
fn role_badge_tooltip(brand: &str) -> String {
    format!("Your role in {brand}. Your Bunyip hub role is managed separately.")
}

#[derive(Props, Clone, PartialEq)]
struct PersonalInfoFormProps {
    initial: MeResponse,
}

/// Editable mokosh-side fields. Same shape PR #82 shipped; first /
/// last name remain editable because mokosh's `users` row carries
/// them per tenant (a user may go by "Sam" in one PSA tenant and
/// "Samantha" in another), but the identity strip above shows
/// Bunyip's canonical name so the difference is visible at a glance.
#[component]
fn PersonalInfoForm(props: PersonalInfoFormProps) -> Element {
    let mut mobile = use_signal(|| props.initial.mobile.clone().unwrap_or_default());
    let mut title = use_signal(|| props.initial.title.clone().unwrap_or_default());
    // Default the timezone signal to the saved value; when the saved
    // value is the JIT placeholder ("UTC" or "Etc/UTC"), seed with the
    // browser's detected zone so the form arrives pre-populated with
    // a sensible local choice. The user can change it before saving.
    let initial_tz = props.initial.timezone.clone();
    // Form and renderer agree via one shared resolver.
    // `effective_timezone` falls back to the browser zone for a saved
    // placeholder (empty, "UTC", "Etc/UTC") or an unparseable value;
    // `.name()` gives the IANA string the Select wants.
    let mut timezone = use_signal(|| {
        crate::utils::datetime::effective_timezone(&initial_tz)
            .name()
            .to_string()
    });
    // Per-user date/time format. Empty string = "Browser
    // default" sentinel, sent to the server as None on save.
    let date_format = use_signal(|| props.initial.date_format_string.clone().unwrap_or_default());

    let mut saving = use_signal(|| false);
    let mut error = use_signal(String::new);
    let mut saved = use_signal(|| false);

    // Block the profile PUT while the server is unreachable so a
    // Save cannot silently fail (edits are discarded, not queued). Reactive:
    // the button re-enables itself on reconnect.
    let can_mutate = crate::hooks::use_can_mutate();
    let can_write = crate::hooks::use_auth().read().can_write();

    let handle_save = move |_| {
        if saving() {
            return;
        }
        saving.set(true);
        error.set(String::new());
        saved.set(false);
        // first_name / last_name / phone stripped from the
        // wire; bunyip owns those fields (see UpdateMeRequest doc).
        let body = UpdateMeRequest {
            mobile: optional_field(&mobile()),
            title: optional_field(&title()),
            timezone: optional_field(&timezone()),
            date_format_string: optional_field(&date_format()),
        };
        spawn(async move {
            #[cfg(feature = "app")]
            {
                // SPEC-6.7.14: save the profile.
                match crate::hooks::fetch::api::put_authed_typed::<MeResponse, _>("/auth/me", &body)
                    .await
                {
                    Ok(_) => saved.set(true),
                    Err(e) => error.set(format!("Could not save profile: {}", e.user_message())),
                }
            }
            #[cfg(not(feature = "app"))]
            {
                let _ = body;
            }
            saving.set(false);
        });
    };

    let brand = crate::branding::product_name();

    rsx! {
        Card {
            title: "Personal info".to_string(),
            subtitle: format!("How you appear in this organization. Saved to {brand}."),
            div { class: "space-y-6",
                if !error().is_empty() {
                    ErrorBanner { "{error}" }
                }
                if saved() {
                    StatusBanner { tone: BannerTone::Success, "Profile saved." }
                }

                // Identity fields on the first row, time and date
                // rendering on the second.
                div { class: "grid gap-4 sm:grid-cols-2",
                    Input {
                        name: "title",
                        label: "Title",
                        placeholder: "e.g. Senior Technician",
                        value: title(),
                        oninput: move |e: FormEvent| title.set(e.value()),
                    }
                    Input {
                        name: "mobile",
                        label: "Mobile",
                        r#type: "tel".to_string(),
                        inputmode: "tel",
                        autocomplete: "tel",
                        value: mobile(),
                        help: "Your own number, stored here. Your name and work phone belong to your account; change those in Account settings above.".to_string(),
                        oninput: move |e: FormEvent| mobile.set(e.value()),
                    }
                    Select {
                        name: "timezone",
                        label: "Timezone",
                        options: timezone_options(&timezone()),
                        value: timezone(),
                        help: "Affects appointment + dispatch grid times. Auto-detected from your browser when unset.",
                        onchange: move |e: FormEvent| timezone.set(e.value()),
                    }
                    DateFormatField { value: date_format }
                }

                div { class: "flex justify-end",
                    Button {
                        variant: ButtonVariant::Primary,
                        onclick: handle_save,
                        disabled: saving() || !can_mutate || !can_write,
                        loading: saving(),
                        title: (!can_mutate).then(|| "Can't save changes while the server is unreachable".to_string()),
                        "Save Changes"
                    }
                }
            }
        }
    }
}

/// Standalone-mode second factor, driven against mokosh-server's
/// own `/me/mfa/*` routes. Rendered by `StaffProfilePage` only when
/// `!has_issuer()`. `onchange` fires after a successful enable or disable so
/// the parent can `me_resource.restart()` and pick up the new `mfa_enabled`.
#[derive(Props, Clone, PartialEq)]
struct MfaCardProps {
    mfa_enabled: bool,
    onchange: EventHandler<()>,
}

#[component]
fn MfaCard(props: MfaCardProps) -> Element {
    let mut show_setup = use_signal(|| false);
    let mut show_disable = use_signal(|| false);
    let can_mutate = crate::hooks::use_can_mutate();
    let can_write = crate::hooks::use_auth().read().can_write();

    rsx! {
        Card {
            title: "Two-factor authentication".to_string(),
            subtitle: "A TOTP code from an authenticator app, held on this account directly. Independent of Bunyip.".to_string(),
            div { class: "flex items-center justify-between gap-4",
                if props.mfa_enabled {
                    Badge { variant: BadgeVariant::Green, "Enabled" }
                } else {
                    Badge { "Disabled" }
                }
                if props.mfa_enabled {
                    Button {
                        variant: ButtonVariant::Danger,
                        disabled: !can_mutate || !can_write,
                        title: (!can_mutate).then(|| "Can't change MFA while the server is unreachable".to_string()),
                        onclick: move |_| show_disable.set(true),
                        "Disable"
                    }
                } else {
                    Button {
                        variant: ButtonVariant::Primary,
                        disabled: !can_mutate || !can_write,
                        title: (!can_mutate).then(|| "Can't change MFA while the server is unreachable".to_string()),
                        onclick: move |_| show_setup.set(true),
                        "Set up"
                    }
                }
            }
        }
        MfaSetupModal {
            open: show_setup(),
            onclose: move |_| show_setup.set(false),
            onenabled: move |_| {
                show_setup.set(false);
                props.onchange.call(());
            },
        }
        MfaDisableModal {
            open: show_disable(),
            onclose: move |_| show_disable.set(false),
            ondisabled: move |_| {
                show_disable.set(false);
                props.onchange.call(());
            },
        }
    }
}

/// One step of [`MfaSetupModal`]: show the secret + QR URI and collect the
/// confirmation code, or show the freshly minted recovery codes.
#[derive(Clone, PartialEq)]
enum MfaSetupStep {
    /// `POST /me/mfa/setup` is in flight.
    Loading,
    /// Secret issued; waiting on the user's 6-8 digit code.
    EnterCode {
        secret: String,
        provisioning_uri: String,
    },
    /// `POST /me/mfa/enable` succeeded; show the one-time recovery codes.
    Recovery {
        codes: Vec<String>,
    },
    Error(String),
}

#[derive(Props, Clone, PartialEq)]
struct MfaSetupModalProps {
    open: bool,
    onclose: EventHandler<()>,
    onenabled: EventHandler<()>,
}

/// `POST /me/mfa/setup` runs once each time the modal opens (a fresh call
/// mints a fresh secret server-side, so re-opening after a cancel is safe).
#[component]
fn MfaSetupModal(props: MfaSetupModalProps) -> Element {
    let mut step = use_signal(|| MfaSetupStep::Loading);
    let mut code = use_signal(String::new);
    let mut submitting = use_signal(|| false);

    let open = props.open;
    use_effect(use_reactive!(|open| {
        if !open {
            return;
        }
        step.set(MfaSetupStep::Loading);
        code.set(String::new());
        spawn(async move {
            #[cfg(feature = "app")]
            {
                // SPEC-6.7.14: start MFA setup.
                match crate::hooks::fetch::api::post_authed_typed::<MfaSetupResponse, ()>(
                    "/auth/me/mfa/setup",
                    &(),
                )
                .await
                {
                    Ok(resp) => step.set(MfaSetupStep::EnterCode {
                        secret: resp.secret,
                        provisioning_uri: resp.provisioning_uri,
                    }),
                    Err(e) => step.set(MfaSetupStep::Error(e.user_message())),
                }
            }
            #[cfg(not(feature = "app"))]
            {
                step.set(MfaSetupStep::Error("non-app build".into()));
            }
        });
    }));

    if !props.open {
        return rsx! {};
    }

    let onclose = props.onclose;
    let onenabled = props.onenabled;

    let confirm = move |_| {
        if submitting() {
            return;
        }
        let MfaSetupStep::EnterCode { .. } = step() else {
            return;
        };
        submitting.set(true);
        let body = MfaEnableRequest { code: code() };
        spawn(async move {
            #[cfg(feature = "app")]
            {
                // SPEC-6.7.14: confirm the TOTP code and enable MFA.
                match crate::hooks::fetch::api::post_authed_typed::<MfaEnableResponse, _>(
                    "/auth/me/mfa/enable",
                    &body,
                )
                .await
                {
                    Ok(resp) => step.set(MfaSetupStep::Recovery {
                        codes: resp.recovery_codes,
                    }),
                    Err(e) => step.set(MfaSetupStep::Error(e.user_message())),
                }
            }
            #[cfg(not(feature = "app"))]
            {
                let _ = body;
            }
            submitting.set(false);
        });
    };

    rsx! {
        Modal {
            open: true,
            title: "Set up two-factor authentication".to_string(),
            onclose: move |_| onclose.call(()),
            footer: match step() {
                MfaSetupStep::Recovery { .. } => rsx! {
                    Button {
                        variant: ButtonVariant::Primary,
                        onclick: move |_| onenabled.call(()),
                        "Done"
                    }
                },
                MfaSetupStep::EnterCode { .. } => rsx! {
                    Button {
                        variant: ButtonVariant::Secondary,
                        disabled: submitting(),
                        onclick: move |_| onclose.call(()),
                        "Cancel"
                    }
                    Button {
                        variant: ButtonVariant::Primary,
                        loading: submitting(),
                        disabled: code().trim().is_empty(),
                        onclick: confirm,
                        "Confirm"
                    }
                },
                _ => rsx! {
                    Button {
                        variant: ButtonVariant::Secondary,
                        onclick: move |_| onclose.call(()),
                        "Close"
                    }
                },
            },
            match step() {
                MfaSetupStep::Loading => rsx! {
                    p { class: "text-sm text-muted", "Generating a secret\u{2026}" }
                },
                MfaSetupStep::Error(msg) => rsx! {
                    ErrorBanner { "{msg}" }
                },
                MfaSetupStep::EnterCode { secret, provisioning_uri } => rsx! {
                    div { class: "space-y-4",
                        p { class: "text-sm text-content",
                            "Scan this into your authenticator app, or enter the secret manually."
                        }
                        div { class: "rounded-md border border-line bg-surface-2 p-3 space-y-2",
                            p { class: "text-xs uppercase text-muted", "Secret" }
                            p { class: "font-mono text-sm text-content break-all", "{secret}" }
                            p { class: "text-xs uppercase text-muted", "Provisioning URI" }
                            p { class: "font-mono text-xs text-content break-all", "{provisioning_uri}" }
                        }
                        Input {
                            name: "mfa_code",
                            label: "Code from your authenticator app",
                            value: code(),
                            oninput: move |e: FormEvent| code.set(e.value()),
                        }
                    }
                },
                MfaSetupStep::Recovery { codes } => rsx! {
                    div { class: "space-y-3",
                        StatusBanner { tone: BannerTone::Success, "Two-factor authentication is enabled." }
                        p { class: "text-sm text-content",
                            "Save these recovery codes now. Each works once, and they will not be shown again."
                        }
                        div { class: "rounded-md border border-line bg-surface-2 p-3 font-mono text-sm text-content grid grid-cols-2 gap-2",
                            for recovery_code in codes {
                                span { "{recovery_code}" }
                            }
                        }
                    }
                },
            }
        }
    }
}

#[derive(Props, Clone, PartialEq)]
struct MfaDisableModalProps {
    open: bool,
    onclose: EventHandler<()>,
    ondisabled: EventHandler<()>,
}

#[component]
fn MfaDisableModal(props: MfaDisableModalProps) -> Element {
    let mut password = use_signal(String::new);
    let mut error = use_signal(String::new);
    let mut submitting = use_signal(|| false);

    let open = props.open;
    use_effect(use_reactive!(|open| {
        if open {
            password.set(String::new());
            error.set(String::new());
        }
    }));

    if !props.open {
        return rsx! {};
    }

    let onclose = props.onclose;
    let ondisabled = props.ondisabled;

    let confirm = move |_| {
        if submitting() || password().is_empty() {
            return;
        }
        submitting.set(true);
        error.set(String::new());
        // SPEC-6.4.20: disable requires the current password.
        let body = MfaDisableRequest {
            password: password(),
        };
        spawn(async move {
            #[cfg(feature = "app")]
            {
                // SPEC-6.7.14: disable MFA.
                match crate::hooks::fetch::api::post_authed_json_no_content(
                    "/auth/me/mfa/disable",
                    &body,
                )
                .await
                {
                    Ok(()) => ondisabled.call(()),
                    Err(e) => error.set(e.user_message()),
                }
            }
            #[cfg(not(feature = "app"))]
            {
                let _ = body;
            }
            submitting.set(false);
        });
    };

    rsx! {
        Modal {
            open: true,
            title: "Disable two-factor authentication".to_string(),
            onclose: move |_| onclose.call(()),
            footer: rsx! {
                Button {
                    variant: ButtonVariant::Secondary,
                    disabled: submitting(),
                    onclick: move |_| onclose.call(()),
                    "Cancel"
                }
                Button {
                    variant: ButtonVariant::Danger,
                    loading: submitting(),
                    disabled: password().is_empty(),
                    onclick: confirm,
                    "Disable"
                }
            },
            div { class: "space-y-3",
                p { class: "text-sm text-content",
                    "Confirm your password to turn off two-factor authentication."
                }
                if !error().is_empty() {
                    ErrorBanner { "{error}" }
                }
                Input {
                    name: "mfa_disable_password",
                    label: "Current password",
                    r#type: "password".to_string(),
                    value: password(),
                    oninput: move |e: FormEvent| password.set(e.value()),
                }
            }
        }
    }
}

/// End every session this user holds, on every device, including
/// this one. Calls mokosh-server's `POST /auth/logout-all` through
/// `sign_out::sign_out_everywhere`, the same shared
/// helper the profile page's other sign-out never bypasses.
/// Confirmed behind a modal since the click ends this tab's session too:
/// there is no "everywhere but here" middle ground to soften it with.
#[component]
fn SignOutEverywhereCard() -> Element {
    let mut show_confirm = use_signal(|| false);
    let mut submitting = use_signal(|| false);

    let confirm = move |_| {
        if submitting() {
            return;
        }
        submitting.set(true);
        spawn(async move {
            crate::modules::auth::sign_out::sign_out_everywhere().await;
        });
    };

    rsx! {
        // Page's one destructive action, marked as a danger zone.
        Card {
            title: "Sign out everywhere".to_string(),
            subtitle: "Ends every session on every device, including this one.".to_string(),
            danger: true,
            div { class: "flex justify-end",
                Button {
                    variant: ButtonVariant::Danger,
                    onclick: move |_| show_confirm.set(true),
                    "Sign out everywhere"
                }
            }
        }
        Modal {
            open: show_confirm(),
            title: "Sign out everywhere?".to_string(),
            onclose: move |_| show_confirm.set(false),
            footer: rsx! {
                Button {
                    variant: ButtonVariant::Secondary,
                    disabled: submitting(),
                    onclick: move |_| show_confirm.set(false),
                    "Cancel"
                }
                Button {
                    variant: ButtonVariant::Danger,
                    loading: submitting(),
                    onclick: confirm,
                    "Sign out everywhere"
                }
            },
            p { class: "text-sm text-content",
                "This ends every session on every device, including this one. \
                 You'll be signed out now and need to sign in again."
            }
        }
    }
}

/// Date/time format picker that sits next to the timezone
/// dropdown. Ships the preset list + a "Customize" link that opens
/// the [`CustomFormatBuilder`] modal. The matching token
/// grammar + renderer live in [`crate::utils::datetime`].
#[component]
fn DateFormatField(value: Signal<String>) -> Element {
    let mut value = value;
    let mut show_builder = use_signal(|| false);
    let preview_now = chrono::Utc::now();
    let current = value();
    // A live rendering even for "Browser default" (the locale form).
    let preview = format_user_datetime(preview_now, Some(&current));

    let mut opts: Vec<SelectOption> = vec![SelectOption::new("", "Browser default (locale)")];
    // Prefill each preset with a live example rendered
    // against the current instant so the option reads as
    // `Jun-11-2026 08:40 (MMM-DD-YYYY HH:mm)` instead of the bare
    // token string.
    for (_label, fmt) in PRESET_FORMATS {
        opts.push(SelectOption::new(*fmt, preset_label(preview_now, fmt)));
    }
    // If the user already has a custom format that isn't in the preset
    // list (saved via the Custom builder), surface it as the active
    // option so saving doesn't silently overwrite it.
    if !current.is_empty() && !PRESET_FORMATS.iter().any(|(_, f)| *f == current) {
        opts.push(SelectOption::new(
            current.clone(),
            format!("{} (custom)", preset_label(preview_now, &current)),
        ));
    }

    rsx! {
        div { class: "space-y-1",
            Select {
                name: "date_format_string",
                label: "Date & time format",
                options: opts,
                value: current.clone(),
                help: "Applied everywhere a timestamp is shown. \"Browser default\" follows your system locale.",
                onchange: move |e: FormEvent| value.set(e.value()),
            }
            // One helper row anchored to the select, not two loose lines.
            div { class: "flex items-center justify-between gap-3 text-sm",
                p { class: "min-w-0 truncate text-muted",
                    span { class: "font-medium text-content", "Preview: " }
                    "{preview}"
                }
                Button {
                    variant: ButtonVariant::Link,
                    size: ButtonSize::Small,
                    class: "shrink-0".to_string(),
                    onclick: move |_| show_builder.set(true),
                    "Customize"
                }
            }
            CustomFormatBuilder { value: value, open: show_builder }
        }
    }
}

/// Token pill grouped by the component it sets.
#[derive(PartialEq)]
struct TokenGroup {
    label: &'static str,
    items: &'static [(&'static str, &'static str)], // (token, descriptor)
}

const TOKEN_GROUPS: &[TokenGroup] = &[
    TokenGroup {
        label: "Year",
        items: &[("YYYY", "4-digit"), ("YY", "2-digit")],
    },
    TokenGroup {
        label: "Month",
        items: &[
            ("MM", "padded"),
            ("M", "short"),
            ("MMM", "abbr"),
            ("MMMM", "full"),
        ],
    },
    TokenGroup {
        label: "Day",
        items: &[("DD", "padded"), ("D", "short"), ("Do", "ordinal")],
    },
    TokenGroup {
        label: "Weekday",
        items: &[("ddd", "abbr"), ("dddd", "full")],
    },
    TokenGroup {
        label: "Hour",
        items: &[
            ("HH", "24h pad"),
            ("H", "24h"),
            ("hh", "12h pad"),
            ("h", "12h"),
        ],
    },
    TokenGroup {
        label: "Minute",
        items: &[("mm", "padded"), ("m", "short")],
    },
    TokenGroup {
        label: "Second",
        items: &[("ss", "padded"), ("s", "short")],
    },
    TokenGroup {
        label: "AM/PM",
        items: &[("A", "upper"), ("a", "lower"), ("a.m.", "dots")],
    },
    TokenGroup {
        label: "Separators",
        items: &[
            ("-", "dash"),
            ("/", "slash"),
            (".", "dot"),
            (",", "comma"),
            (" ", "space"),
            (":", "colon"),
        ],
    },
];

/// Free-form custom date/time format builder.
///
/// Opens in a modal triggered by the "Customize" link under the
/// preset dropdown. The user picks tokens via the pill grid or types
/// directly into the format string input; either path keeps the live
/// preview at the top in sync. Unrecognized alphabetic runs (e.g. a
/// typo'd `yyyy`) light up as a yellow warning so the user knows the
/// renderer will pass that text through verbatim.
///
/// Saving from the modal just writes the format back into the parent
/// signal; the actual persistence happens when the user clicks Save
/// changes on the Profile page, sharing the same /me PUT round-trip
/// the preset slice already uses.
#[component]
fn CustomFormatBuilder(value: Signal<String>, open: Signal<bool>) -> Element {
    let mut value = value;
    let mut open = open;
    // Local draft so cancelling the modal does not stomp the parent's
    // saved value (e.g. the user opens the builder, makes a mess, hits
    // Cancel: the previously-saved preset survives).
    let initial = value();
    let mut draft = use_signal(|| initial.clone());
    // Reseed the draft each time the modal opens so a reopened builder
    // starts from the currently-saved value, not the last cancelled
    // edit. `open` flipping to true is the trigger.
    use_effect(move || {
        if open() {
            draft.set(value());
        }
    });

    let draft_str = draft();
    let preview_now = chrono::Utc::now();
    let preview = if draft_str.trim().is_empty() {
        "Browser default".to_string()
    } else {
        format_user_datetime(preview_now, Some(&draft_str))
    };
    let warnings = token_warnings(&draft_str);
    let preset_value = if PRESET_FORMATS.iter().any(|(_, f)| *f == draft_str) {
        draft_str.clone()
    } else {
        String::new()
    };

    let mut preset_opts: Vec<SelectOption> = vec![SelectOption::new("", "(none -- custom format)")];
    // Same prefilled example labels as the main picker.
    for (_label, fmt) in PRESET_FORMATS {
        preset_opts.push(SelectOption::new(*fmt, preset_label(preview_now, fmt)));
    }

    rsx! {
        Modal {
            open: open(),
            title: "Custom date & time format".to_string(),
            size: ModalSize::XLarge,
            onclose: move |_| open.set(false),
            footer: rsx! {
                Button {
                    variant: ButtonVariant::Secondary,
                    onclick: move |_| open.set(false),
                    "Cancel"
                }
                Button {
                    variant: ButtonVariant::Primary,
                    disabled: !warnings.is_empty(),
                    title: (!warnings.is_empty())
                        .then(|| "Resolve the format warnings before applying.".to_string()),
                    onclick: move |_| {
                        value.set(draft());
                        open.set(false);
                    },
                    "Apply"
                }
            },
            div { class: "space-y-4 p-4",
                Select {
                    name: "preset_seed",
                    label: "Start from a preset",
                    options: preset_opts,
                    value: preset_value,
                    help: "Pick a preset to populate the format string below, then tweak.",
                    onchange: move |e: FormEvent| {
                        let v = e.value();
                        if !v.is_empty() {
                            draft.set(v);
                        }
                    },
                }
                Input {
                    name: "format_string",
                    label: "Format string",
                    value: draft_str.clone(),
                    oninput: move |e: FormEvent| draft.set(e.value()),
                }
                div { class: "rounded-md bg-app px-3 py-2 text-sm",
                    span { class: "font-medium text-content", "Preview: " }
                    span { class: "text-content", "{preview}" }
                }
                if !warnings.is_empty() {
                    div { class: "rounded-md bg-yellow-50 dark:bg-yellow-900/40 px-3 py-2 text-sm text-yellow-700 dark:text-yellow-200",
                        span { aria_hidden: "true", "\u{26A0} " }
                        "Unrecognized tokens: "
                        span { class: "font-mono", "{warnings.join(\", \")}" }
                        " -- these will appear as literal text. Fix or remove them to apply."
                    }
                }
                div { class: "rounded-md border border-line p-3 space-y-2",
                    div { class: "text-sm font-medium text-content",
                        "Date Builder"
                    }
                    for group in TOKEN_GROUPS.iter() {
                        TokenGroupRow { group: group, draft: draft }
                    }
                }
            }
        }
    }
}

/// One row of the Date Builder grid: a label on the left, pill buttons
/// on the right. Clicking a pill appends its token to the draft format
/// string (caret-aware insertion is a future polish; v1 appends at the
/// end which preserves typed prefix and is predictable).
#[component]
fn TokenGroupRow(group: &'static TokenGroup, draft: Signal<String>) -> Element {
    let mut draft = draft;
    let preview_now = chrono::Utc::now();
    // Resolve once for the whole row of token previews, not
    // once per token.
    let tz = crate::utils::datetime::user_timezone();
    rsx! {
        div { class: "flex items-start gap-3 py-1",
            div { class: "w-20 shrink-0 text-xs text-muted pt-1.5",
                "{group.label}"
            }
            div { class: "flex flex-wrap gap-1.5",
                for (token, descriptor) in group.items.iter() {
                    {
                        let token = *token;
                        let descriptor = *descriptor;
                        let rendered = if token.chars().all(|c| !c.is_ascii_alphabetic()) {
                            // Separator tokens render as themselves; the
                            // tokenizer would just pass them through.
                            if token == " " { "\u{2423}".to_string() } else { token.to_string() }
                        } else {
                            crate::utils::datetime::format_user_datetime_in(preview_now, Some(token), tz)
                        };
                        rsx! {
                            button {
                                key: "{group.label}-{token}-{descriptor}",
                                class: "inline-flex items-center gap-1 rounded border border-accent-200 dark:border-accent-700 bg-accent-50 dark:bg-accent-900/40 px-2 py-1 text-xs text-accent-700 dark:text-accent-300 hover:bg-accent-100 dark:hover:bg-accent-900/60",
                                title: "Token: {token}",
                                onclick: move |_| {
                                    let mut cur = draft();
                                    cur.push_str(token);
                                    draft.set(cur);
                                },
                                span { class: "font-mono font-medium", "{rendered}" }
                                span { class: "text-accent-500 dark:text-accent-400", "{descriptor}" }
                            }
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod identity_strip_tests {
    use super::account_settings_panel;

    /// With a Bunyip hub configured, the corner links there.
    #[test]
    fn links_to_the_bunyip_hub_when_an_issuer_is_configured() {
        let panel = account_settings_panel(true, "https://hub.example/settings");
        assert_eq!(
            panel.link_url.as_deref(),
            Some("https://hub.example/settings")
        );
    }

    /// Standalone (no issuer) gets no link at all, since there is
    /// no Bunyip hub for it to point at, and the note says so instead of
    /// claiming Bunyip owns anything.
    #[test]
    fn has_no_link_when_standalone() {
        let panel = account_settings_panel(false, "https://hub.example/settings");
        assert_eq!(panel.link_url, None);
        assert!(!panel.note.contains("Bunyip"));
    }
}

/// The profile's presentation rules.
#[cfg(test)]
mod profile_layout_tests {
    use super::{role_badge_tooltip, role_display_name, PROFILE_BODY_CLASS};
    use crate::modules::auth::UserRole;

    #[test]
    fn the_role_badge_reads_as_a_name_not_a_wire_value() {
        // `admin` renders as "Owner" to users; the server
        // identifier stays `admin`.
        assert_eq!(role_display_name(UserRole::Admin), "Owner");
        assert_eq!(role_display_name(UserRole::SuperAdmin), "Super admin");
        assert_eq!(role_display_name(UserRole::Technician), "Technician");
        assert_eq!(role_display_name(UserRole::ReadOnly), "Read only");
    }

    /// The badge lost its "<brand> Role" label, so the tooltip carries the distinction.
    #[test]
    fn the_role_tooltip_separates_the_two_roles() {
        assert_eq!(
            role_badge_tooltip("Mokosh"),
            "Your role in Mokosh. Your Bunyip hub role is managed separately."
        );
    }

    #[test]
    fn the_body_is_focused_and_gapped() {
        for class in ["mx-auto", "w-full", "max-w-5xl", "space-y-6"] {
            assert!(
                PROFILE_BODY_CLASS.split_whitespace().any(|c| c == class),
                "{class} missing from {PROFILE_BODY_CLASS}"
            );
        }
    }

    /// `Card` pads its own body, so nothing on this page adds another `p-6`.
    #[test]
    fn no_card_body_adds_its_own_padding() {
        let needle = ["p", "6"].join("-");
        let doubled = include_str!("profile.rs")
            .split(|c: char| c == '"' || c.is_whitespace())
            .any(|token| token == needle);
        assert!(
            !doubled,
            "a `{needle}` inside a padded Card doubles its padding"
        );
    }
}

/// Local-only preferences. No server writes; everything persists to
/// `localStorage` via `utils::prefs`. Applies immediately on
/// selection.
// SPEC-6.3.5: persist time format, first day of week and duration format
// to local storage under their stable keys, with no server call.
#[component]
fn PreferencesCard() -> Element {
    let mut time_format = use_signal(|| prefs::get_str(PREF_TIME_FORMAT, "12h"));
    let mut first_day = use_signal(|| prefs::get_str(PREF_FIRST_DAY, "sunday"));
    let mut duration_format = use_signal(|| {
        prefs::get_str(
            crate::utils::duration::PREF_DURATION_FORMAT,
            crate::utils::duration::DEFAULT_DURATION_FORMAT,
        )
    });

    rsx! {
        Card {
            title: "Preferences".to_string(),
            subtitle: "Saved on this device. Applies immediately.".to_string(),
            // Theme + accent live in Settings > Appearance; the pointer sits here
            // rather than on a control-less grid column.
            actions: rsx! {
                Link {
                    to: Route::SettingsAppearance {},
                    class: "text-right text-sm font-medium text-accent hover:opacity-90",
                    "Theme and accent: Settings > Appearance"
                }
            },
            div { class: "grid gap-6 sm:grid-cols-2",
                // Time format
                fieldset { class: "space-y-2",
                    legend { class: "text-sm font-medium text-content",
                        "Time format"
                    }
                    for (val, label) in [("12h", "12-hour (1:30 PM)"), ("24h", "24-hour (13:30)")] {
                        label {
                            class: "flex items-center gap-2 text-sm text-content",
                            input {
                                r#type: "radio",
                                name: "time_format",
                                value: "{val}",
                                checked: time_format() == val,
                                onchange: move |_| {
                                    time_format.set(val.to_string());
                                    prefs::set_str(PREF_TIME_FORMAT, val);
                                },
                            }
                            "{label}"
                        }
                    }
                }

                // First day of week
                fieldset { class: "space-y-2",
                    legend { class: "text-sm font-medium text-content",
                        "First day of week"
                    }
                    for (val, label) in [("sunday", "Sunday"), ("monday", "Monday")] {
                        label {
                            class: "flex items-center gap-2 text-sm text-content",
                            input {
                                r#type: "radio",
                                name: "first_day",
                                value: "{val}",
                                checked: first_day() == val,
                                onchange: move |_| {
                                    first_day.set(val.to_string());
                                    prefs::set_str(PREF_FIRST_DAY, val);
                                },
                            }
                            "{label}"
                        }
                    }
                }

                // Duration format: how logged time is displayed
                // across timesheets, the time list, and the
                // dashboard.
                fieldset { class: "space-y-2",
                    legend { class: "text-sm font-medium text-content",
                        "Duration format"
                    }
                    for (val , label) in [("decimal", "Decimal (1.5h)"), ("hm", "Hours:minutes (1:30)")] {
                        label {
                            class: "flex items-center gap-2 text-sm text-content",
                            input {
                                r#type: "radio",
                                name: "duration_format",
                                value: "{val}",
                                checked: duration_format() == val,
                                onchange: move |_| {
                                    duration_format.set(val.to_string());
                                    prefs::set_str(crate::utils::duration::PREF_DURATION_FORMAT, val);
                                },
                            }
                            "{label}"
                        }
                    }
                }
            }
        }
    }
}

// ============================================================================
// Contact-plane profile.
// ============================================================================

/// Contact-plane profile page. Rendered when [`has_contact_session`]
/// returns true (see `ProfilePage`'s early branch). Fetches
/// `/contact/auth/me`, populates the personal-info form, PUTs back to
/// `/contact/auth/me`. Email is display-only ("Managed by your MSP")
/// per prompt 013a; contacts cannot change identity through the portal.
///
/// `settings:manage_own` gates EDITING, not reading. The
/// server requires it on `PUT /contact/auth/me` only; `GET` needs nothing
/// beyond the contact session. This page used to put the whole profile
/// behind it and told the refused contact to "Ask your MSP to grant you
/// the settings:manage_own capability" - an internal identifier, on a page
/// hiding the customer's own name and phone number from them. Every
/// Read-Only contact hit it, since that role holds no `settings:manage_own`.
/// Without the capability the details now render read-only and say who
/// manages them.
#[component]
fn ContactProfilePage() -> Element {
    // Every hook fires BEFORE the not-permitted early
    // return so the render that takes the exit does not leave the
    // component a hook short.
    use_page_title("Profile");
    let can_manage_own = crate::hooks::capabilities::use_capability("settings:manage_own");
    let me_resource = use_resource(|| async {
        #[cfg(feature = "web")]
        {
            // SPEC-6.7.14: load the contact's own profile.
            crate::hooks::fetch::api::get_contact_authed::<ContactMeResponse>("/contact/auth/me")
                .await
        }
        #[cfg(not(feature = "web"))]
        {
            Err::<ContactMeResponse, crate::hooks::fetch::api::ApiError>(
                crate::hooks::fetch::api::ApiError::Network("non-web build".into()),
            )
        }
    });
    let snap = me_resource.read_unchecked();

    rsx! {
        PageHeader {
            title: "Profile",
            subtitle: "Your contact information for this portal.",
        }

        div { class: "{PROFILE_BODY_CLASS}",
            match &*snap {
                None => rsx! { crate::components::DetailSkeleton {} },
                Some(Err(err)) => {
                    let detail = err.to_string();
                    let toast = err.user_message();
                    rsx! {
                        Card {
                            div { class: "py-12 text-center",
                                p { class: "text-sm text-red-600 dark:text-red-400",
                                    "Could not load your profile: {toast}"
                                }
                                p { class: "mt-2 text-xs text-muted", "Detail: {detail}" }
                            }
                        }
                    }
                }
                Some(Ok(me)) => {
                    if can_manage_own {
                        rsx! { ContactPersonalInfoForm { initial: me.clone() } }
                    } else {
                        rsx! { ContactPersonalInfoReadOnly { me: me.clone() } }
                    }
                }
            }
        }
    }
}

/// The sentence above a profile the contact cannot edit.
///
/// Names the MSP when the brand supplies one, because "ask Niceguy IT" is
/// something a customer can do and "ask your administrator" is not. Never
/// mentions a capability: that is the defect this replaced.
pub(crate) fn read_only_profile_note(msp_name: Option<&str>) -> String {
    match msp_name {
        Some(name) => format!(
            "{name} manages these details. If anything here is wrong, ask {name} to update it."
        ),
        None => {
            "Your provider manages these details. If anything here is wrong, ask them to update it."
                .to_string()
        }
    }
}

/// A missing value, said as missing rather than left as an empty cell that
/// reads like a rendering fault.
pub(crate) fn profile_value(value: Option<&str>) -> String {
    value
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| "Not set".to_string())
}

#[derive(Props, Clone, PartialEq)]
struct ContactPersonalInfoReadOnlyProps {
    me: ContactMeResponse,
}

/// The contact's own details, for a role that cannot edit them.
#[component]
fn ContactPersonalInfoReadOnly(props: ContactPersonalInfoReadOnlyProps) -> Element {
    let brand = crate::hooks::branding::EFFECTIVE_BRANDING.read().clone();
    let msp_name = brand
        .display_name
        .clone()
        .filter(|s| !s.is_empty())
        .or_else(|| brand.company_name.clone().filter(|s| !s.is_empty()));
    let note = read_only_profile_note(msp_name.as_deref());
    let me = props.me;
    let name = format!("{} {}", me.first_name, me.last_name);
    let rows: Vec<(&'static str, String)> = vec![
        ("Name", profile_value(Some(name.as_str()))),
        ("Email", profile_value(Some(me.email.as_str()))),
        ("Phone", profile_value(me.phone.as_deref())),
        ("Mobile", profile_value(me.mobile.as_deref())),
        ("Timezone", profile_value(Some(me.timezone.as_str()))),
        ("Company", profile_value(me.company_name.as_deref())),
    ];
    rsx! {
        Card { title: "Personal info".to_string(), subtitle: note,
            dl { class: "grid grid-cols-1 gap-x-6 gap-y-4 sm:grid-cols-2",
                for (label, value) in rows {
                    div { key: "{label}",
                        dt { class: "text-xs font-medium text-muted", "{label}" }
                        dd { class: "mt-1 text-sm text-content", "{value}" }
                    }
                }
            }
        }
    }
}

#[derive(Props, Clone, PartialEq)]
struct ContactPersonalInfoFormProps {
    initial: ContactMeResponse,
}

/// Editable contact-owned fields. Email is rendered but not editable;
/// staff owns contact identity (see MSP CRM). The submit path PUTs the
/// same `/contact/auth/me` route.
#[component]
fn ContactPersonalInfoForm(props: ContactPersonalInfoFormProps) -> Element {
    let mut first_name = use_signal(|| props.initial.first_name.clone());
    let mut last_name = use_signal(|| props.initial.last_name.clone());
    let mut phone = use_signal(|| props.initial.phone.clone().unwrap_or_default());
    let mut mobile = use_signal(|| props.initial.mobile.clone().unwrap_or_default());
    // Shared `effective_timezone` resolver, same shape as
    // `PersonalInfoForm` above.
    let mut timezone = use_signal(|| {
        crate::utils::datetime::effective_timezone(&props.initial.timezone)
            .name()
            .to_string()
    });

    let mut saving = use_signal(|| false);
    let mut error = use_signal(String::new);
    let mut saved = use_signal(|| false);

    let can_mutate = crate::hooks::use_can_mutate();
    let email = props.initial.email.clone();
    let company_name = props.initial.company_name.clone();

    let handle_save = move |_| {
        if saving() {
            return;
        }
        saving.set(true);
        error.set(String::new());
        saved.set(false);
        let body = UpdateContactMeRequest {
            first_name: optional_field(&first_name()),
            last_name: optional_field(&last_name()),
            phone: optional_field(&phone()),
            mobile: optional_field(&mobile()),
            timezone: optional_field(&timezone()),
        };
        spawn(async move {
            #[cfg(feature = "web")]
            {
                // SPEC-6.7.14: save the contact's own profile.
                match crate::hooks::fetch::api::put_contact_authed_typed::<ContactMeResponse, _>(
                    "/contact/auth/me",
                    &body,
                )
                .await
                {
                    Ok(_) => saved.set(true),
                    Err(e) => error.set(format!("Could not save profile: {}", e.user_message())),
                }
            }
            #[cfg(not(feature = "web"))]
            {
                let _ = body;
            }
            saving.set(false);
        });
    };

    rsx! {
        Card {
            title: "Personal info".to_string(),
            subtitle: "Your name, contact numbers, and timezone. Email is managed by your MSP."
                .to_string(),
            div { class: "space-y-6",
                if !error().is_empty() {
                    ErrorBanner { "{error}" }
                }
                if saved() {
                    StatusBanner { tone: BannerTone::Success, "Profile saved." }
                }

                div { class: "grid gap-4 sm:grid-cols-2",
                    Input {
                        name: "first_name",
                        label: "First name",
                        value: first_name(),
                        oninput: move |e: FormEvent| first_name.set(e.value()),
                    }
                    Input {
                        name: "last_name",
                        label: "Last name",
                        value: last_name(),
                        oninput: move |e: FormEvent| last_name.set(e.value()),
                    }
                    div { class: "space-y-1",
                        label { class: "block text-sm font-medium text-content", "Email" }
                        div {
                            class: "block w-full rounded-md border border-line bg-surface-2 px-3 py-2 text-sm text-content",
                            "{email}"
                        }
                        p { class: "text-xs text-muted", "Managed by your MSP." }
                    }
                    if let Some(name) = company_name.clone() {
                        if !name.trim().is_empty() {
                            div { class: "space-y-1",
                                label { class: "block text-sm font-medium text-content", "Company" }
                                div {
                                    class: "block w-full rounded-md border border-line bg-surface-2 px-3 py-2 text-sm text-content",
                                    "{name}"
                                }
                                p { class: "text-xs text-muted", "Company scope for this portal." }
                            }
                        }
                    }
                    Select {
                        name: "timezone",
                        label: "Timezone",
                        options: timezone_options(&timezone()),
                        value: timezone(),
                        help: "Affects timestamps rendered for you.",
                        onchange: move |e: FormEvent| timezone.set(e.value()),
                    }
                    Input {
                        name: "phone",
                        label: "Work phone",
                        r#type: "tel".to_string(),
                        inputmode: "tel",
                        autocomplete: "tel",
                        value: phone(),
                        oninput: move |e: FormEvent| phone.set(e.value()),
                    }
                    Input {
                        name: "mobile",
                        label: "Mobile",
                        r#type: "tel".to_string(),
                        inputmode: "tel",
                        autocomplete: "tel",
                        value: mobile(),
                        oninput: move |e: FormEvent| mobile.set(e.value()),
                    }
                }

                div { class: "flex justify-end",
                    Button {
                        variant: ButtonVariant::Primary,
                        onclick: handle_save,
                        disabled: saving() || !can_mutate,
                        loading: saving(),
                        title: (!can_mutate).then(|| "Can't save changes while the server is unreachable".to_string()),
                        "Save Changes"
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        MeResponse, MfaDisableRequest, MfaEnableRequest, MfaEnableResponse, MfaSetupResponse,
        UpdateMeRequest,
    };

    /// This module's own source, minus this test module: the assertion below
    /// names the very strings it forbids.
    fn production_src() -> &'static str {
        const PROFILE_SRC: &str = include_str!("profile.rs");
        PROFILE_SRC
            .split_once("#[cfg(test)]")
            .map(|(before, _)| before)
            .expect("this file has a test module")
    }

    /// Recurrence guard.
    ///
    /// The page used to send `first_name`, `last_name` and `phone` to
    /// `PUT /auth/me`, which discards all three: they were removed from
    /// `UpdateUserRequest` because bunyip owns identity and mokosh keeps a
    /// read-only cache. The PUT succeeded, the keys reached no column, and the
    /// screen said "Saved".
    ///
    /// A source scan rather than a behavioural test, because what is being
    /// pinned is which keys the body carries, and that is visible in the
    /// source. Anything added back here has to exist in `UpdateUserRequest`
    /// first.
    #[test]
    fn the_profile_never_sends_a_field_the_server_discards() {
        let body_start = production_src()
            .find("struct UpdateMeRequest")
            .expect("the request body is defined here");
        let body = &production_src()[body_start..];
        let body = &body[..body.find('}').expect("struct ends")];

        for ignored in ["first_name", "last_name", "phone:"] {
            assert!(
                !body.contains(ignored),
                "`{ignored}` is absent from mokosh-server's UpdateUserRequest, so sending it \
                 saves nothing and tells the user it did"
            );
        }
        // `mobile` IS mokosh's own column, and the distinction is the whole
        // point: it stays.
        assert!(body.contains("mobile"));
    }

    /// Recurrence guard.
    ///
    /// Both "Mobile" fields on this page render `r#type: "tel"` but had
    /// `inputmode` and `autocomplete` missed in review while their sibling
    /// "phone"/"Work phone" fields in the same files got all three. A
    /// source scan so a future `tel` field added without the other two
    /// attributes fails here instead of in the next review round.
    #[test]
    fn every_tel_input_also_carries_inputmode_and_autocomplete() {
        const PROFILE_SRC: &str = include_str!("profile.rs");
        // stop before this test module itself, whose own source quotes the
        // marker below and would otherwise match against itself.
        let src = &PROFILE_SRC[..PROFILE_SRC.find("mod tests {").expect("this test module")];
        let marker = r#"r#type: "tel".to_string(),"#;
        let mut from = 0;
        let mut found = 0;
        while let Some(offset) = src[from..].find(marker) {
            let start = from + offset;
            let window_end = (start + 400).min(src.len());
            let window = &src[start..window_end];
            let block_end = window.find('}').unwrap_or(window.len());
            let block = &window[..block_end];
            assert!(
                block.contains("inputmode: \"tel\"") && block.contains("autocomplete: \"tel\""),
                "a tel input at byte {start} is missing inputmode=\"tel\" or \
                 autocomplete=\"tel\""
            );
            found += 1;
            from = start + marker.len();
        }
        assert!(found >= 2, "expected to find the Mobile tel inputs");
    }

    // ---- Shared-DTO contract ---------------------------------------------
    //
    // The guard above pins which keys the body carries; it cannot see the
    // shared DTO, so a field removed next fails exactly the way
    // `first_name` did. These two functions are the gate. `mokosh_types::auth`
    // derives `Deserialize` on `UpdateUserRequest` and `Serialize` on
    // `UserResponse`, which is the server's half of the wire and the opposite
    // of what a client needs, so this page cannot use them directly. Each
    // destructures the shared DTO exhaustively and feeds the bindings into the
    // struct this page actually sends or decodes, so a field added, removed,
    // renamed or retyped on mokosh-server fails this build instead of drifting
    // silently. They are never called; compiling them is the whole check. Same
    // shape as the gate in `src/pages/login.rs`.

    #[allow(dead_code)]
    fn update_request_fields_are_all_considered(req: mokosh_types::auth::UpdateUserRequest) {
        let mokosh_types::auth::UpdateUserRequest {
            email,
            mobile,
            title,
            role,
            status,
            timezone,
            date_format_string,
            theme_base_mode,
            theme_accent_id,
            login_location_alerts,
        } = req;
        let _ = UpdateMeRequest {
            mobile,
            title,
            timezone,
            date_format_string,
        };
        // Deliberately not sent by this screen: bunyip owns the email, the
        // server's `update_current_user` strips role and status from any
        // inbound body, the theme pair is a local-only preference persisted to
        // `localStorage` by `utils::prefs`, and the login-location opt-out has
        // no control here.
        let _ = (
            email,
            role,
            status,
            theme_base_mode,
            theme_accent_id,
            login_location_alerts,
        );
    }

    /// `GET`/`PUT /api/v1/auth/me` both answer with
    /// `mokosh_types::auth::UserResponse` (mokosh-server
    /// `src/modules/auth/routes.rs`), which this page narrows to `MeResponse`.
    #[allow(dead_code)]
    fn user_response_fields_this_page_reads(resp: mokosh_types::auth::UserResponse) {
        let mokosh_types::auth::UserResponse {
            id,
            email,
            first_name,
            last_name,
            full_name,
            phone,
            mobile,
            title,
            avatar_url,
            timezone,
            date_format_string,
            theme_base_mode,
            theme_accent_id,
            role,
            status,
            mfa_enabled,
            last_login_at,
            created_at,
            profile_completed,
            own_company_id,
            tenant_kind,
        } = resp;
        // Nothing is widened: every field the form binds is decoded at the
        // type the server sends, so a `String` that becomes an `Option` over
        // there is a compile error here rather than a silently empty input.
        let _ = MeResponse {
            mobile,
            title,
            timezone,
            date_format_string,
            mfa_enabled,
        };
        // Read from `AuthContext` (the identity strip) or not rendered at all:
        // the names, email and avatar are bunyip's and shown read-only, the
        // theme pair is a local preference, and the rest is account metadata
        // this screen does not display.
        let _ = (
            id,
            email,
            first_name,
            last_name,
            full_name,
            phone,
            avatar_url,
            theme_base_mode,
            theme_accent_id,
            role,
            status,
            last_login_at,
            created_at,
            profile_completed,
            own_company_id,
            // The owning tenant's kind. Read off
            // `AuthContext` where the sidebar and the switcher branch on it;
            // this screen renders no tenant metadata.
            tenant_kind,
        );
    }

    /// `POST /me/mfa/setup` answers with
    /// `mokosh_types::auth::MfaSetupResponse`, narrowed to this page's
    /// `MfaSetupResponse`. Every field is rendered (secret for manual entry,
    /// URI for the QR/copy step), so nothing is dropped.
    #[allow(dead_code)]
    fn mfa_setup_response_fields_this_page_reads(resp: mokosh_types::auth::MfaSetupResponse) {
        let mokosh_types::auth::MfaSetupResponse {
            secret,
            provisioning_uri,
        } = resp;
        let _ = MfaSetupResponse {
            secret,
            provisioning_uri,
        };
    }

    /// `POST /me/mfa/enable` takes
    /// `mokosh_types::auth::MfaEnableRequest`; this page sends every field.
    #[allow(dead_code)]
    fn mfa_enable_request_fields_this_page_sends(req: mokosh_types::auth::MfaEnableRequest) {
        let mokosh_types::auth::MfaEnableRequest { code } = req;
        let _ = MfaEnableRequest { code };
    }

    /// `POST /me/mfa/enable` answers with
    /// `mokosh_types::auth::MfaEnableResponse`; this page renders every field
    /// (the recovery codes, shown once).
    #[allow(dead_code)]
    fn mfa_enable_response_fields_this_page_reads(resp: mokosh_types::auth::MfaEnableResponse) {
        let mokosh_types::auth::MfaEnableResponse { recovery_codes } = resp;
        let _ = MfaEnableResponse { recovery_codes };
    }

    /// `POST /me/mfa/disable` takes
    /// `mokosh_types::auth::MfaDisableRequest`; this page sends every field.
    #[allow(dead_code)]
    fn mfa_disable_request_fields_this_page_sends(req: mokosh_types::auth::MfaDisableRequest) {
        let mokosh_types::auth::MfaDisableRequest { password } = req;
        let _ = MfaDisableRequest { password };
    }
}

/// What a contact who cannot edit their profile reads.
#[cfg(test)]
mod read_only_profile_tests {
    use super::{profile_value, read_only_profile_note};

    /// The note names who manages the details, and never a capability: the
    /// sentence it replaced was "Ask your MSP to grant you the
    /// settings:manage_own capability".
    #[test]
    fn the_note_names_the_msp_and_no_capability() {
        let note = read_only_profile_note(Some("Niceguy IT"));
        assert!(note.contains("Niceguy IT"), "{note}");
        for internal in [":", "capability", "settings", "manage_own"] {
            assert!(!note.contains(internal), "{internal:?} in {note}");
        }
        let anonymous = read_only_profile_note(None);
        assert!(anonymous.contains("provider"), "{anonymous}");
        assert!(!anonymous.contains("capability"), "{anonymous}");
    }

    /// An absent value says so, rather than an empty cell that reads like a
    /// rendering fault.
    #[test]
    fn a_missing_value_reads_as_not_set() {
        assert_eq!(profile_value(None), "Not set");
        assert_eq!(profile_value(Some("   ")), "Not set");
        assert_eq!(profile_value(Some("+1 555 0100")), "+1 555 0100");
    }
}

#[cfg(test)]
mod readonly_gate_tests {
    /// both own-MFA controls in `MfaCard` must gate on
    /// `can_write` in addition to `can_mutate`, so a ReadOnly caller
    /// sees them disabled even while the server is reachable. Slices
    /// off this module's own source first, since it quotes the exact
    /// pattern it checks for.
    fn code() -> String {
        let src = include_str!("profile.rs");
        let end = src.find("mod readonly_gate_tests").unwrap();
        src[..end].split_whitespace().collect::<Vec<_>>().join(" ")
    }

    #[test]
    fn readonly_role_disables_own_mfa_controls() {
        let code = code();
        assert_eq!(
            code.matches("let can_write = crate::hooks::use_auth().read().can_write();")
                .count(),
            2,
            "MfaCard and PersonalInfoForm must each read can_write"
        );
        assert_eq!(
            code.matches("disabled: !can_mutate || !can_write,").count(),
            2,
            "the Disable and Set up buttons must combine can_mutate with can_write"
        );
    }

    #[test]
    fn readonly_role_disables_personal_info_save() {
        let code = code();
        assert!(
            code.contains("disabled: saving() || !can_mutate || !can_write,"),
            "PersonalInfoForm's Save Changes button must combine can_mutate with can_write"
        );
    }

    /// Renders `MfaCard` for a real `ReadOnly` fixture and asserts the
    /// `disabled` attribute actually lands in the output, rather than
    /// trusting the source-string check above on its own.
    mod mfa_card_render_tests {
        use super::super::MfaCard;
        use crate::hooks::auth::AuthContext;
        use dioxus::prelude::*;
        use mokosh_types::auth::{CurrentUser, UserRole};

        fn fixture_user(role: UserRole) -> CurrentUser {
            serde_json::from_value(serde_json::json!({
                "id": "11111111-1111-1111-1111-111111111111",
                "tenant_id": "22222222-2222-2222-2222-222222222222",
                "email": "fixture@example.com",
                "first_name": "Fixture",
                "last_name": "User",
                "role": role,
                "timezone": "UTC",
                "avatar_url": null,
            }))
            .expect("fixture CurrentUser must deserialize")
        }

        thread_local! {
            static FIXTURE_ROLE: std::cell::Cell<UserRole> = const { std::cell::Cell::new(UserRole::Technician) };
        }

        #[derive(Clone, Routable, Debug, PartialEq)]
        enum TestRoute {
            #[route("/")]
            Root {},
        }

        #[component]
        fn Root() -> Element {
            let role = FIXTURE_ROLE.with(|r| r.get());
            use_context_provider(|| {
                Signal::new(AuthContext {
                    user: Some(fixture_user(role)),
                    ..AuthContext::default()
                })
            });
            crate::components::use_page_title_provider();
            rsx! {
                MfaCard {
                    mfa_enabled: false,
                    onchange: move |_| {},
                }
            }
        }

        fn render(role: UserRole) -> String {
            FIXTURE_ROLE.with(|r| r.set(role));
            let mut dom = VirtualDom::new(|| rsx! { Router::<TestRoute> {} });
            dom.rebuild_in_place();
            dioxus_ssr::render(&dom)
        }

        #[test]
        fn readonly_caller_sees_set_up_disabled() {
            let out = render(UserRole::ReadOnly);
            assert!(
                out.contains("disabled=\"true\""),
                "a ReadOnly caller must see the Set up button rendered disabled; got: {out}"
            );
        }

        #[test]
        fn write_capable_caller_sees_set_up_enabled() {
            let out = render(UserRole::Admin);
            assert!(
                !out.contains("disabled=\"true\""),
                "an Admin caller (server reachable) must not see the Set up button \
                 disabled; got: {out}"
            );
        }
    }

    /// Renders `PersonalInfoForm` for a real `ReadOnly` fixture and asserts
    /// the Save Changes button's `disabled` attribute actually lands in the
    /// output.
    mod personal_info_form_render_tests {
        use super::super::{MeResponse, PersonalInfoForm};
        use crate::hooks::auth::AuthContext;
        use dioxus::prelude::*;
        use mokosh_types::auth::{CurrentUser, UserRole};

        fn fixture_user(role: UserRole) -> CurrentUser {
            serde_json::from_value(serde_json::json!({
                "id": "11111111-1111-1111-1111-111111111111",
                "tenant_id": "22222222-2222-2222-2222-222222222222",
                "email": "fixture@example.com",
                "first_name": "Fixture",
                "last_name": "User",
                "role": role,
                "timezone": "UTC",
                "avatar_url": null,
            }))
            .expect("fixture CurrentUser must deserialize")
        }

        fn fixture_me() -> MeResponse {
            serde_json::from_value(serde_json::json!({
                "mobile": null,
                "title": null,
                "timezone": "UTC",
                "date_format_string": null,
                "mfa_enabled": false,
            }))
            .expect("fixture MeResponse must deserialize")
        }

        thread_local! {
            static FIXTURE_ROLE: std::cell::Cell<UserRole> = const { std::cell::Cell::new(UserRole::Technician) };
        }

        #[derive(Clone, Routable, Debug, PartialEq)]
        enum TestRoute {
            #[route("/")]
            Root {},
        }

        #[component]
        fn Root() -> Element {
            let role = FIXTURE_ROLE.with(|r| r.get());
            use_context_provider(|| {
                Signal::new(AuthContext {
                    user: Some(fixture_user(role)),
                    ..AuthContext::default()
                })
            });
            crate::components::use_page_title_provider();
            rsx! { PersonalInfoForm { initial: fixture_me() } }
        }

        fn render(role: UserRole) -> String {
            FIXTURE_ROLE.with(|r| r.set(role));
            let mut dom = VirtualDom::new(|| rsx! { Router::<TestRoute> {} });
            dom.rebuild_in_place();
            dioxus_ssr::render(&dom)
        }

        #[test]
        fn readonly_caller_sees_save_changes_disabled() {
            let out = render(UserRole::ReadOnly);
            assert!(
                out.contains("disabled=\"true\""),
                "a ReadOnly caller must see the Save Changes button rendered disabled; got: {out}"
            );
        }

        #[test]
        fn write_capable_caller_sees_save_changes_enabled() {
            let out = render(UserRole::Admin);
            assert!(
                !out.contains("disabled=\"true\""),
                "an Admin caller (server reachable) must not see the Save Changes button \
                 disabled; got: {out}"
            );
        }
    }
}
