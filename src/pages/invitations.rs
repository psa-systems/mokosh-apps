//! Team & invitations management (PMS-247).
//!
//! Admin-only surface to grow an organization: invite people by email + role,
//! see pending invitations, and revoke them. Wires to mokosh-server's
//! invitations API (`POST`/`GET`/`DELETE /api/v1/invitations`). Acceptance is
//! login-driven on the server (PMS-244): an invitee joins on their next sign-in.

use dioxus::prelude::*;

use crate::components::{
    use_page_title, Badge, BadgeVariant, BannerTone, Button, ButtonVariant, Card, ConfirmDialog,
    DataTable, ErrorBanner, IconSize, Input, MailIcon, PageHeader, Select, SelectOption,
    StatusBanner, Table, TableBody, TableCell, TableEmpty, TableHead, TableHeader, TableLoading,
    TableRow,
};
use crate::hooks::auth::use_auth;
use crate::modules::auth::UserRole;
use crate::utils::{FormGuard, Rule};

/// Subset of mokosh-server's `InvitationResponse` rendered here.
#[derive(Clone, Debug, serde::Deserialize)]
struct RemoteInvitation {
    id: uuid::Uuid,
    email: String,
    role: String,
    expires_at: chrono::DateTime<chrono::Utc>,
}

/// PMS-1161: just what the team-picker needs off the `Team` shape. Kept as a
/// slim projection so we do not pull the whole `RemoteTeam` from
/// `src/pages/teams.rs` into this module.
#[derive(Clone, Debug, serde::Deserialize)]
struct TeamOption {
    id: uuid::Uuid,
    name: String,
    is_active: bool,
}

#[derive(Clone, Debug, serde::Deserialize)]
struct PaginatedInvitations {
    data: Vec<RemoteInvitation>,
    #[serde(default)]
    meta: PaginationMeta,
}

/// MAPPS-838: server-side paginated envelope's meta block
/// (`PaginatedResponse::meta`). Only `total` is read here.
#[derive(Clone, Debug, Default, serde::Deserialize)]
struct PaginationMeta {
    #[serde(default)]
    total: u64,
}

/// MAPPS-838: matches the `per_page` sent server-side, so the requested
/// page size and the `DataTable`'s pager math agree.
// SPEC-6.3.3: page the server list at this size.
const PER_PAGE: usize = 25;

// SPEC-6.1.21: permission notice for non-admin, invite form and paginated
// pending list with per-row revoke for an admin.
#[component]
pub fn InvitationsPage() -> Element {
    // MAPPS-939: resolve once for the whole row list, not once per row's
    // "Expires" cell.
    let tz = crate::utils::datetime::user_timezone();
    let pref = crate::utils::datetime::user_format_pref();
    use_page_title("Invitations");
    let auth = use_auth();
    // MAPPS-518: the platform super-admin persona lives in
    // `platform_admins`, not on the tenant `users` row, so
    // `has_role(SuperAdmin)` here was checking a role that no longer
    // grants any privilege (and, post migration 133, no users row
    // ever carries it). Invitation-sending is a tenant-scoped
    // operation, so gate it on the tenant `admin` role alone.
    let is_admin = auth.read().has_role(UserRole::Admin);

    let mut email = use_signal(String::new);
    let mut role = use_signal(|| "technician".to_string());
    // PMS-1161: optional team the invitee joins on accept. `""` = no team,
    // which is what the server treats as `team_id: None`. Gated on
    // `is_org_tenant()` because a personal tenant has no teams to pick.
    let mut team_id = use_signal(String::new);
    let is_org_tenant = auth.read().is_org_tenant();
    let mut is_submitting = use_signal(|| false);
    let mut error = use_signal(String::new);
    // Non-fatal: invite saved but the mail dispatch failed.
    let mut warning = use_signal(String::new);
    // PMS-518: per-field inline error slot for the email field, fed by the
    // FormGuard in handle_invite. The form-level `error` banner is kept for the
    // server send failure, which has no single field to attach to.
    let mut email_error = use_signal(String::new);

    // MAPPS-838: paging state for the roster. Read inside the resource
    // closure below (not captured by value) so a page change actually
    // subscribes the resource and re-fetches, matching the fix MAPPS-148
    // applied to `contacts.rs`.
    let mut page = use_signal(|| 1usize);

    // Pending invitations for the active tenant. Re-fetches on tenant switch.
    // MAPPS-357: this is the page's primary resource. It keeps a hand-rolled
    // `use_resource` (rather than `use_remote_resource`) because the invite /
    // revoke flows call `invites.restart()`, and it subscribes to reachability
    // so the roster auto-refetches on reconnect. The fetcher keeps `.ok()`
    // (NOT `.unwrap_or_default()`) so a failed load stays distinguishable from
    // an empty roster, letting the outage render `ContentUnavailable` below.
    let mut invites = use_resource(move || {
        let current_page = (*page.read()).max(1);
        async move {
            let _gen = crate::hooks::fetch::active_tenant_generation();
            let _reachable = crate::hooks::use_server_reachable();
            #[cfg(feature = "app")]
            {
                // SPEC-6.7.12: list pending invitations.
                let path = format!("/invitations?page={current_page}&per_page={PER_PAGE}");
                crate::hooks::fetch::api::get_authed::<PaginatedInvitations>(&path)
                    .await
                    .inspect_err(|e| tracing::error!("team roster load failed: {e}"))
                    .ok()
            }
            #[cfg(not(feature = "app"))]
            {
                Some(PaginatedInvitations {
                    data: Vec::new(),
                    meta: PaginationMeta::default(),
                })
            }
        }
    });

    // PMS-1162 (2026-09-11): PMS-513's ROLE_ASSIGNMENT_ENABLED gate is
    // removed alongside the reconciliation that settled the team member
    // role vs. app-level role model (`docs/dev-docs/teams.md` in
    // mokosh-server). The picker is live again with its full app-role
    // taxonomy; the server's PMS-503 privilege ceiling still refuses a
    // caller granting a role above their own rank.
    // PMS-588: `admin` renders as "Owner". The server identifier is unchanged
    // (`SelectOption::new("admin", ...)` is still the value sent on invite).
    let role_options = vec![
        SelectOption::new("technician", "Technician"),
        SelectOption::new("manager", "Manager"),
        SelectOption::new("admin", "Owner"),
        SelectOption::new("dispatcher", "Dispatcher"),
        SelectOption::new("sales", "Sales"),
        SelectOption::new("finance", "Finance"),
    ];

    // PMS-1161: team picker for the invite. Personal tenants have no teams,
    // so the resource fetches nothing there and the picker renders as an
    // empty state. On an org tenant the picker offers "No team" plus each
    // active team; the id round-trips as `team_id` in the request body when
    // set. A team-scoped invite from a personal tenant is a nonsense shape
    // the server would 422 on `team_id`, and gating on tenant_kind here
    // means the operator never even sees the picker.
    let teams_resource = use_resource(move || async move {
        if !is_org_tenant {
            return Some(Vec::<TeamOption>::new());
        }
        let _gen = crate::hooks::fetch::active_tenant_generation();
        #[cfg(feature = "app")]
        {
            // The picker wants every active team, so read the whole list
            // through the paging helper: it walks page after page until a
            // short one, so a tenant with more teams than `MAX_PER_PAGE`
            // still fills the dropdown without silently truncating.
            // SPEC-6.7.12: team picker, organization tenant only.
            crate::hooks::fetch::api::get_all_authed::<TeamOption>("/teams")
                .await
                .inspect_err(|e| tracing::warn!("team picker load failed: {e}"))
                .ok()
        }
        #[cfg(not(feature = "app"))]
        {
            Some(Vec::<TeamOption>::new())
        }
    });
    let team_options: Vec<SelectOption> = {
        let mut opts = vec![SelectOption::new("", "No team")];
        if let Some(Some(teams)) = teams_resource.read_unchecked().as_ref() {
            opts.extend(
                teams
                    .iter()
                    .filter(|t| t.is_active)
                    .map(|t| SelectOption::new(t.id.to_string(), &t.name)),
            );
        }
        opts
    };

    let handle_invite = move |e: FormEvent| {
        e.prevent_default();
        let email_v = email.read().trim().to_string();

        // PMS-518: validate the required Email through the shared FormGuard so
        // the failure surfaces in the field's own inline slot and is focused.
        let mut guard = FormGuard::new();
        email_error.set(guard.field("email", &email_v, "Email", &[Rule::Required, Rule::Email]));
        if guard.blocked() {
            return;
        }
        let role_v = role.read().clone();
        // PMS-1161: parse the picked team as a Uuid; empty stays as None
        // so the server sees the pre-PMS-1161 shape and skips the enrolment.
        let team_v: Option<uuid::Uuid> = team_id.read().trim().parse::<uuid::Uuid>().ok();
        is_submitting.set(true);
        error.set(String::new());
        warning.set(String::new());
        spawn(async move {
            #[cfg(feature = "app")]
            {
                let mut body = serde_json::json!({ "email": email_v, "role": role_v });
                if let Some(t) = team_v {
                    body["team_id"] = serde_json::json!(t);
                }
                #[derive(serde::Deserialize)]
                struct Created {
                    #[allow(dead_code)]
                    id: uuid::Uuid,
                    #[serde(default)]
                    mail_sent: Option<bool>,
                }
                // SPEC-6.7.12: send the invitation.
                match crate::hooks::fetch::api::post_authed::<Created, _>("/invitations", &body)
                    .await
                {
                    Ok(created) => {
                        if mail_failed(created.mail_sent) {
                            warning.set(MAIL_NOT_SENT_WARNING.to_string());
                        }
                        email.set(String::new());
                        invites.restart();
                    }
                    Err(err) => error.set(format!("Could not send invite: {err}")),
                }
            }
            is_submitting.set(false);
        });
    };

    // MAPPS-377: every hook must run before the admin / outage early returns
    // below, so hoist the reachability reads and the revoke-dialog signals to
    // the top. None of them depend on post-return state.
    let reachable = crate::hooks::use_server_reachable();
    let can_mutate = crate::hooks::use_can_mutate();
    let mut pending_revoke = use_signal::<Option<(uuid::Uuid, String)>>(|| None);
    let mut revoking = use_signal(|| false);

    if !is_admin {
        return rsx! {
            PageHeader {
                title: "Team",
                subtitle: "Manage who can access this organization",
            }
            Card {
                p { class: "text-sm text-muted",
                    "You need an admin role to manage invitations."
                }
            }
        };
    }

    let snapshot = invites.read_unchecked();
    let is_loading = snapshot.is_none();
    let fetch_failed = matches!(*snapshot, Some(None));
    let (rows, total): (Vec<RemoteInvitation>, u64) = match &*snapshot {
        Some(Some(payload)) => (payload.data.clone(), payload.meta.total),
        _ => (Vec::new(), 0),
    };
    let current_page = (*page.read()).max(1);

    // MAPPS-357: a failed load while the server is flagged down is an outage,
    // not an empty roster - render the honest unavailable state (which keeps
    // the nav + banner) instead of an empty invitations table. A fetch that
    // fails while still reachable (a 4xx) keeps the normal empty-state below.
    // Writes are blocked while down; `can_mutate` disables the buttons.
    // SPEC-6.5.13: only an unreachable server replaces the page with this
    // notice; an ordinary empty or failed list keeps the normal table.
    if fetch_failed && !reachable {
        return rsx! {
            crate::components::ContentUnavailable { title: "Team".to_string() }
        };
    }

    // PMS-369: the Revoke button used to fire DELETE /invitations/{id}
    // on first click with no confirmation, so a misclick on the row
    // immediately destroyed a pending invite. The Revoke button below
    // now stages the target id and email into `pending_revoke`, which
    // opens a ConfirmDialog; only the explicit Revoke press inside the
    // dialog fires the DELETE. Cancel and the X both clear the signal.

    // MAPPS-482: what the invite form already holds. The accept link and the
    // expiry are the server's to fill at send time.
    let preview_context = move || {
        serde_json::json!({
            "recipient_email": email.read().trim(),
            "role": role.read().clone(),
        })
    };

    rsx! {
        PageHeader {
            title: "Team",
            subtitle: "Invite people to this organization and manage pending invitations",
        }

        Card {
            form { class: "space-y-4", onsubmit: handle_invite,
                if !error.read().is_empty() {
                    ErrorBanner { "{error.read()}" }
                }
                if !warning.read().is_empty() {
                    StatusBanner { tone: BannerTone::Warning, "{warning.read()}" }
                }
                div {
                    class: if is_org_tenant { "grid grid-cols-1 gap-4 sm:grid-cols-3 sm:items-end" } else { "grid grid-cols-1 gap-4 sm:grid-cols-2 sm:items-end" },
                    Input {
                        name: "email",
                        label: "Email",
                        r#type: "email".to_string(),
                        placeholder: "person@example.com",
                        required: true,
                        rules: vec![Rule::Required, Rule::Email],
                        error: email_error.read().clone(),
                        value: email.read().clone(),
                        oninput: move |e: FormEvent| {
                            email_error.set(String::new());
                            email.set(e.value());
                        },
                    }
                    Select {
                        name: "role",
                        label: "Role",
                        options: role_options,
                        value: role.read().clone(),
                        onchange: move |e: FormEvent| role.set(e.value()),
                    }
                    // PMS-1161: team picker, org tenants only. A personal
                    // tenant has no teams to pick from and the server would
                    // refuse a `team_id` on such a tenant with a 422 -
                    // hiding the picker keeps the operator from ever
                    // reaching that state.
                    if is_org_tenant {
                        Select {
                            name: "team_id",
                            label: "Team (optional)",
                            options: team_options,
                            value: team_id.read().clone(),
                            onchange: move |e: FormEvent| team_id.set(e.value()),
                        }
                    }
                    div { class: "flex items-center gap-3",
                        Button {
                            variant: ButtonVariant::Primary,
                            r#type: "submit".to_string(),
                            loading: is_submitting(),
                            // MAPPS-357: block invites while the server is down.
                            disabled: is_submitting() || !can_mutate,
                            title: (!can_mutate).then(|| "Can't send an invite while the server is unreachable".to_string()),
                            MailIcon { size: IconSize::Small, class: "mr-2".to_string() }
                            "Send invite"
                        }
                        crate::components::EmailPreview {
                            event_type: "invitations.created".to_string(),
                            context: preview_context,
                        }
                    }
                }
            }
        }

        // PMS-369: Revoke confirmation. `pending_revoke` carries the
        // (id, email) of the row whose Revoke button was clicked; the
        // dialog renders with the email inlined so the user can see
        // which invite they are about to revoke. `revoking` gates the
        // dialog's loading state so a click during the in-flight
        // request does not double-fire.
        {
            let pending = pending_revoke.read().clone();
            let open = pending.is_some();
            let email_label = pending
                .as_ref()
                .map(|(_, e)| e.clone())
                .unwrap_or_default();
            // SPEC-6.9.3: revoke deletes outright with no undo; say so before sending.
            let message = if email_label.is_empty() {
                "Revoke this invitation? The invitee will not be able to accept it.".to_string()
            } else {
                format!(
                    "Revoke the invitation for {email_label}? They will not be able to accept it."
                )
            };
            let mut invites_for_confirm = invites;
            let on_confirm = move |_: ()| {
                let Some((id, _)) = pending_revoke.read().clone() else {
                    return;
                };
                if revoking() {
                    return;
                }
                revoking.set(true);
                spawn(async move {
                    #[cfg(feature = "app")]
                    {
                        // SPEC-6.7.12: revoke the invitation.
                        match crate::hooks::fetch::api::delete_authed(&format!(
                            "/invitations/{id}"
                        ))
                        .await
                        {
                            Ok(()) => invites_for_confirm.restart(),
                            Err(err) => {
                                error.set(format!("Could not revoke invitation: {err}"))
                            }
                        }
                    }
                    #[cfg(not(feature = "app"))]
                    {
                        let _ = id;
                    }
                    revoking.set(false);
                    pending_revoke.set(None);
                });
            };
            rsx! {
                ConfirmDialog {
                    open,
                    title: "Revoke invitation".to_string(),
                    message,
                    confirm_text: "Revoke".to_string(),
                    cancel_text: "Cancel".to_string(),
                    destructive: true,
                    loading: revoking(),
                    onconfirm: on_confirm,
                    oncancel: move |_| {
                        if !revoking() {
                            pending_revoke.set(None);
                        }
                    },
                }
            }
        }

        div { class: "mt-6",
            DataTable {
                loading: is_loading,
                total_items: total as usize,
                current_page,
                per_page: PER_PAGE,
                columns: 4,
                onpagechange: move |p| page.set(p),
                Table {
                    TableHead {
                        TableRow {
                            TableHeader { "Email" }
                            TableHeader { "Role" }
                            TableHeader { "Expires" }
                            TableHeader { span { class: "sr-only", "Actions" } }
                        }
                    }
                    if is_loading {
                        TableLoading { columns: 4, rows: 3 }
                    } else if rows.is_empty() {
                        TableEmpty {
                            columns: 4,
                            title: "No pending invitations".to_string(),
                            description: "Use the Invite form above to grant a teammate access.".to_string(),
                        }
                    } else {
                        TableBody {
                            for inv in rows.iter().cloned() {
                                TableRow { key: "{inv.id}",
                                    TableCell { "{inv.email}" }
                                    TableCell {
                                        // PMS-588: role string routes through
                                        // the shared helper so `admin` reads
                                        // as "Owner".
                                        Badge {
                                            variant: BadgeVariant::Gray,
                                            "{crate::utils::roles::display_role_label(&inv.role)}"
                                        }
                                    }
                                    TableCell {
                                        time {
                                            datetime: "{inv.expires_at.to_rfc3339()}",
                                            "{crate::utils::datetime::fmt_user_dt_in(inv.expires_at, pref.as_deref(), tz, Some(\"%Y-%m-%d\"))}"
                                        }
                                    }
                                    TableCell {
                                        Button {
                                            variant: ButtonVariant::Secondary,
                                            // MAPPS-357: block revoke while the server is down.
                                            disabled: !can_mutate,
                                            title: (!can_mutate).then(|| "Can't revoke while the server is unreachable".to_string()),
                                            onclick: move |_| {
                                                pending_revoke.set(Some((inv.id, inv.email.clone())));
                                            },
                                            "Revoke"
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

const MAIL_NOT_SENT_WARNING: &str = "Invitation created, but the email could not be sent; share the link manually or check the mail relay";

/// Only an explicit `false` warns; `None` (older server) and `Some(true)` keep the plain success path.
fn mail_failed(mail_sent: Option<bool>) -> bool {
    mail_sent == Some(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mail_sent_cases() {
        assert!(mail_failed(Some(false)));
        assert!(!mail_failed(Some(true)));
        assert!(!mail_failed(None));
    }
}
