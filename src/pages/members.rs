#![cfg(feature = "multi-tenant")]
//! Unified members page: shell + People tab.
//!
//! One route (`/settings/members?tab=...`), three tabs (People, Teams,
//! Invitations). The Teams and Invitations panes are stubs here; phases 4
//! and 5 own those. The nav / switcher labels change in phase 6.
//!
//! `tab` is a query parameter so a deep-link preserves which pane the
//! operator opened and a reload stays on it (T51). Unknown values fall
//! back to People, which is the default landing pane the design settles
//! on.
//!
//! The page gate relaxes from "admin only" to "manager and up" (phase 3
//! T28): a non-admin manager still reads the roster, but every row-level
//! destructive action is hidden. The admin keeps the actions.
//!
//! Row-action dispatch (phase 3 T21..T25): the same user-facing "change
//! role" or "remove" can land on either `/users` or `/grants` depending
//! on the row's kind. The service `change_role_path` /
//! `remove_action_path` below are the one place that mapping lives, and
//! the module-local tests pin each URL by row shape so a later edit
//! cannot silently cross the wires.

use dioxus::prelude::*;
use serde::Deserialize;

use crate::components::{
    use_page_title, AlertType, Badge, BadgeVariant, BannerTone, Button, ButtonVariant,
    ConfirmDialog, ContentUnavailable, DataTable, IconSize, Input, MailIcon, Modal, PageHeader,
    SearchInput, Select, SelectOption, StatusBanner, Table, TableBody, TableCell, TableEmpty,
    TableHead, TableHeader, TableLoading, TableRow,
};
use crate::utils::url::urlencoding_minimal;
use crate::Route;

/// The six-ish roles the server accepts on both `/users` and `/grants`.
/// Matches the server's role projection; a seventh role (`super_admin`) is
/// deliberately absent from the picker because it is bootstrap-only and
/// the server refuses to assign it through either endpoint. Rendered as
/// `SelectOption`s on every row's role picker.
/// `admin` reads as "Owner" to users. Keep this table in step
/// with `crate::utils::roles::display_role_label`; the two are the one
/// source of truth for role labels in the SPA.
const ROLE_PICKER: &[(&str, &str)] = &[
    ("admin", "Owner"),
    ("manager", "Manager"),
    ("technician", "Technician"),
    ("dispatcher", "Dispatcher"),
    ("sales", "Sales"),
    ("finance", "Finance"),
    ("read_only", "Read-only"),
];

/// Label a role for display using `ROLE_PICKER`, matching the label the
/// row's own `Select` already shows for the same role. Falls back to
/// `crate::utils::roles::display_role_label` for a role `ROLE_PICKER`
/// does not list, so an excluded role such as `super_admin` reads the
/// same here as it does on every other surface.
fn role_picker_label(role: &str) -> String {
    ROLE_PICKER
        .iter()
        .find(|(value, _)| *value == role)
        .map(|(_, label)| label.to_string())
        .unwrap_or_else(|| crate::utils::roles::display_role_label(role))
}

/// `kind` filter options, matching the two non-default literals
/// `mokosh-server/src/modules/members/service.rs`'s `ALLOWED_KINDS`
/// accepts. The third literal (`everyone`) is the unset/"All kinds" state
/// below, so it is never sent as an explicit value.
const KIND_PICKER: &[(&str, &str)] = &[("user", "Users"), ("guest", "Guests")];

/// Team filter options, from `GET /teams`. Mirrors `invitations.rs`'s
/// `TeamOption` (id + name + is_active).
#[derive(Clone, Debug, PartialEq, Deserialize)]
struct TeamOption {
    id: uuid::Uuid,
    name: String,
    is_active: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    People,
    Teams,
    Invitations,
}

impl Tab {
    // SPEC-6.1.17: unrecognized tab values default to People.
    fn from_query(q: &str) -> Self {
        match q {
            "teams" => Tab::Teams,
            "invitations" => Tab::Invitations,
            // Everything else, including an empty query string and
            // `people`, lands on People so a bookmark that drops the
            // query string still opens the default pane.
            _ => Tab::People,
        }
    }

    fn slug(self) -> &'static str {
        match self {
            Tab::People => "people",
            Tab::Teams => "teams",
            Tab::Invitations => "invitations",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Tab::People => "People",
            Tab::Teams => "Teams",
            Tab::Invitations => "Invitations",
        }
    }
}

// ---------------------------------------------------------------------------
// Wire types mirrored from mokosh-server `crates/mokosh-types/src/members.rs`.
// Deliberately not pulled from `mokosh_types::members::*`: this file is the
// SPA's own read shape and gives it `#[serde(default)]` where the server's
// `skip_serializing_if = None` makes a key optional on the wire. If the
// server renames a field, the mismatch surfaces here at the first fetch
// rather than through a mokosh-types bump that could silently change the
// SPA's deserialize behaviour.
//
// This mirror is hand-maintained: a field added to the server's
// `MemberRow` (`mokosh-server/crates/mokosh-types/src/members.rs`) is
// backward compatible on the wire and will NOT surface as a fetch error,
// so it silently never reaches this enum unless someone cross-checks the
// two definitions by hand. Check both variants against the
// server's whenever either changes.

/// One row of the unified list.
// SPEC-6.2.1: decode by the kind tag, every field but the id defaults.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum MemberRow {
    User {
        user_id: uuid::Uuid,
        #[serde(default)]
        email: String,
        #[serde(default)]
        first_name: String,
        #[serde(default)]
        last_name: String,
        #[serde(default)]
        role: String,
        #[serde(default)]
        status: String,
        #[serde(default)]
        last_login_at: Option<chrono::DateTime<chrono::Utc>>,
        #[serde(default)]
        team_memberships: Vec<TeamChip>,
        /// `Some(_)` when this `users` row was placed by a cross-account
        /// grant. The SPA renders "Guest" beside the name
        /// and the destructive actions revoke the grant rather than
        /// deactivate the user.
        #[serde(default)]
        placed_by_grant_id: Option<String>,
    },
    UnplacedGuest {
        grant_id: String,
        #[serde(default)]
        grantee_email: Option<String>,
        #[serde(default)]
        grantee_name: Option<String>,
        #[serde(default)]
        role: String,
        #[serde(default)]
        granted_at: Option<chrono::DateTime<chrono::Utc>>,
    },
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct TeamChip {
    pub team_id: uuid::Uuid,
    #[serde(default)]
    pub team_name: String,
    #[serde(default)]
    pub color: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct MembersResponse {
    #[serde(default)]
    pub rows: Vec<MemberRow>,
    #[serde(default)]
    pub total: u64,
    #[serde(default)]
    pub bunyip_reachable: bool,
}

/// Matches the `per_page` sent server-side, so the requested page size and
/// the `DataTable`'s pager math agree. Mirrors the Teams tab
/// (`members_teams_tab.rs`) and the rest of the app's list pages.
// SPEC-6.3.3: page the server list at this size.
const PER_PAGE: usize = 25;

/// Filter values threaded into `fetch_members_page`'s query string. Each
/// field is appended as its same-named query parameter when non-empty and
/// omitted otherwise, matching the server's `MembersFilter`.
#[derive(Clone, Debug, Default, PartialEq)]
struct MembersFilters {
    q: String,
    role: String,
    kind: String,
    team_id: String,
}

impl MembersFilters {
    fn query_suffix(&self) -> String {
        let mut suffix = String::new();
        if !self.q.is_empty() {
            suffix.push_str(&format!("&q={}", urlencoding_minimal(&self.q)));
        }
        if !self.role.is_empty() {
            suffix.push_str(&format!("&role={}", urlencoding_minimal(&self.role)));
        }
        if !self.kind.is_empty() {
            suffix.push_str(&format!("&kind={}", urlencoding_minimal(&self.kind)));
        }
        if !self.team_id.is_empty() {
            suffix.push_str(&format!("&team_id={}", urlencoding_minimal(&self.team_id)));
        }
        suffix
    }
}

/// Fetch exactly one page of `/members`: one request per
/// filter settle, the same server-side pagination pattern the Teams tab
/// (`members_teams_tab.rs:154-173`) already uses, instead of the retired
/// `fetch_all_members` helper's page-walking loop.
// SPEC-6.7.10: list the member roster page.
#[cfg(feature = "app")]
async fn fetch_members_page(
    filters: &MembersFilters,
    page: usize,
) -> Result<MembersResponse, String> {
    let suffix = filters.query_suffix();
    let path = format!("/members?page={page}&per_page={PER_PAGE}{suffix}");
    crate::hooks::fetch::api::get_authed::<MembersResponse>(&path).await
}

#[cfg(not(feature = "app"))]
async fn fetch_members_page(
    _filters: &MembersFilters,
    _page: usize,
) -> Result<MembersResponse, String> {
    Ok(MembersResponse::default())
}

// ---------------------------------------------------------------------------
// Row-action dispatch. Pure functions over `MemberRow`; the test module
// below pins each URL so a future edit cannot silently route a guest's
// role change to `/users` or a native user's deactivate to `/grants`.

/// Pick the HTTP path that answers "change the role on this row". Native
/// users route through `/users`; guests (placed or unplaced) route through
/// `/grants` because the role lives on the grant, not on the users row.
// SPEC-6.2.3: address a native user through /users, a guest through /grants.
pub fn change_role_path(row: &MemberRow) -> String {
    match row {
        MemberRow::User {
            user_id,
            placed_by_grant_id: None,
            ..
        } => format!("/users/{user_id}"),
        MemberRow::User {
            placed_by_grant_id: Some(grant_id),
            ..
        } => format!("/grants/{grant_id}"),
        MemberRow::UnplacedGuest { grant_id, .. } => format!("/grants/{grant_id}"),
    }
}

/// Pick the HTTP path that answers "remove this row". A native user is
/// deactivated via `/users?status=inactive`; a guest (placed or unplaced)
/// has its grant revoked.
// SPEC-6.2.3: address a native user through /users, a guest through /grants.
pub fn remove_action_path(row: &MemberRow) -> String {
    match row {
        MemberRow::User {
            user_id,
            placed_by_grant_id: None,
            ..
        } => format!("/users/{user_id}"),
        MemberRow::User {
            placed_by_grant_id: Some(grant_id),
            ..
        } => format!("/grants/{grant_id}"),
        MemberRow::UnplacedGuest { grant_id, .. } => format!("/grants/{grant_id}"),
    }
}

fn row_kind_badge(row: &MemberRow) -> (BadgeVariant, &'static str) {
    match row {
        MemberRow::User {
            placed_by_grant_id: None,
            ..
        } => (BadgeVariant::Blue, "Direct"),
        MemberRow::User {
            placed_by_grant_id: Some(_),
            ..
        } => (BadgeVariant::Purple, "Guest"),
        MemberRow::UnplacedGuest { .. } => (BadgeVariant::Gray, "Awaiting first sign-in"),
    }
}

fn row_display_name(row: &MemberRow) -> String {
    match row {
        MemberRow::User {
            first_name,
            last_name,
            email,
            ..
        } => {
            let full = format!("{} {}", first_name, last_name).trim().to_string();
            if full.is_empty() {
                email.clone()
            } else {
                full
            }
        }
        MemberRow::UnplacedGuest {
            grantee_name,
            grantee_email,
            grant_id,
            ..
        } => grantee_name
            .clone()
            .or_else(|| grantee_email.clone())
            .unwrap_or_else(|| format!("Invitee {}", &grant_id[..grant_id.len().min(8)])),
    }
}

fn row_email(row: &MemberRow) -> String {
    match row {
        MemberRow::User { email, .. } => email.clone(),
        MemberRow::UnplacedGuest { grantee_email, .. } => grantee_email.clone().unwrap_or_default(),
    }
}

fn row_role(row: &MemberRow) -> &str {
    match row {
        MemberRow::User { role, .. } => role,
        MemberRow::UnplacedGuest { role, .. } => role,
    }
}

fn row_teams(row: &MemberRow) -> &[TeamChip] {
    match row {
        MemberRow::User {
            team_memberships, ..
        } => team_memberships,
        MemberRow::UnplacedGuest { .. } => &[],
    }
}

/// `last_login_at` as a relative-time string beside the role, or
/// `"never"` when the user has not yet signed in. Not meaningful for
/// `UnplacedGuest`, which has no `last_login_at`.
fn row_last_login_label(row: &MemberRow) -> String {
    match row {
        MemberRow::User {
            last_login_at: Some(dt),
            ..
        } => crate::utils::datetime::fmt_relative(*dt),
        MemberRow::User {
            last_login_at: None,
            ..
        } => "never".to_string(),
        MemberRow::UnplacedGuest { .. } => String::new(),
    }
}

/// `granted_at` as a relative-time string beside the "Awaiting first
/// sign-in" badge. Empty for `User`, which has no `granted_at`.
fn row_granted_at_label(row: &MemberRow) -> String {
    match row {
        MemberRow::UnplacedGuest {
            granted_at: Some(dt),
            ..
        } => crate::utils::datetime::fmt_relative(*dt),
        MemberRow::UnplacedGuest {
            granted_at: None, ..
        } => String::new(),
        MemberRow::User { .. } => String::new(),
    }
}

/// Dispatch a role change on `row` to `new_role` through the right
/// endpoint for the row kind. Native users route through `PUT /users` so
/// the role lands on the users row; placed and unplaced guests route
/// through `PATCH /grants` because the role lives on the grant, not on
/// the users row. The pure path functions above are used so a refactor
/// that touches the URL table has one place to look.
// SPEC-6.7.10: change role via PUT /users/{id} or PATCH /grants/{id}.
#[cfg(feature = "app")]
async fn change_role(row: &MemberRow, new_role: &str) -> Result<(), String> {
    let path = change_role_path(row);
    let body = serde_json::json!({ "role": new_role });
    match row {
        MemberRow::User {
            placed_by_grant_id: None,
            ..
        } => crate::hooks::fetch::api::put_authed::<serde_json::Value, _>(&path, &body)
            .await
            .map(|_| ()),
        MemberRow::User {
            placed_by_grant_id: Some(_),
            ..
        }
        | MemberRow::UnplacedGuest { .. } => {
            crate::hooks::fetch::api::patch_authed::<serde_json::Value, _>(&path, &body)
                .await
                .map(|_| ())
        }
    }
}

/// Dispatch a remove on `row` through the right endpoint for the row
/// kind. A native user is DEACTIVATED (status=inactive); a guest (placed
/// or unplaced) has its grant REVOKED. The two outcomes read the same to
/// the operator (the row disappears from the roster) but differ in what
/// gets written: the users row stays, tombstoned, where the grant row is
/// updated with `revoked_at`.
// SPEC-6.7.10: remove via PUT /users/{id} (deactivate) or DELETE /grants/{id} (revoke).
// SPEC-6.9.2: deactivate (reversible) a user, revoke (not reversible) a guest.
#[cfg(feature = "app")]
async fn remove(row: &MemberRow) -> Result<(), String> {
    let path = remove_action_path(row);
    match row {
        MemberRow::User {
            placed_by_grant_id: None,
            ..
        } => crate::hooks::fetch::api::put_authed::<serde_json::Value, _>(
            &path,
            &serde_json::json!({ "status": "inactive" }),
        )
        .await
        .map(|_| ()),
        MemberRow::User {
            placed_by_grant_id: Some(_),
            ..
        }
        | MemberRow::UnplacedGuest { .. } => crate::hooks::fetch::api::delete_authed(&path).await,
    }
}

/// After a successful remove, send the operator back to page
/// one, mirroring the same reset every filter change in this file already
/// does (see the `oninput`/`onchange` handlers below). Without this, removing
/// the sole row on a page beyond page one leaves `current_page` pointing past
/// the end of the now-smaller roster: the next fetch returns zero rows for a
/// nonempty total, and `DataTable`'s pager hides itself (`total_items >
/// per_page` is false), stranding the operator on an empty-state message with
/// no way back to page one. Extracted as a free function, mirroring
/// `set_ticket_search` in `tickets.rs:1342`, so a `VirtualDom` test can
/// exercise the reset without driving the real `remove()` network call.
// SPEC-6.6.3: reset to page 1 after a successful remove.
fn reset_page_after_remove(current_page: &mut Signal<usize>) {
    current_page.set(1);
}

/// Exercises `reset_page_after_remove` against a real `Signal`
/// inside a bare `VirtualDom`, mirroring the search-resets-page tests
/// in `tickets.rs`. A plain `#[test]` cannot drive a `use_resource` restart,
/// so this pins both halves of the acceptance criteria: the signal becomes 1,
/// and the resource that reads it next fetches page 1.
#[cfg(not(target_arch = "wasm32"))]
#[cfg(test)]
mod remove_resets_page_tests {
    use super::reset_page_after_remove;
    use dioxus::dioxus_vdom::NoOpMutations;
    use dioxus::prelude::*;
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::time::Duration;

    #[tokio::test]
    async fn removing_the_last_row_on_page_two_resets_to_page_one_and_refetches_it() {
        let fetched_pages: Rc<RefCell<Vec<usize>>> = Rc::new(RefCell::new(Vec::new()));

        let mut dom = VirtualDom::new_with_props(
            |fetched_pages: Rc<RefCell<Vec<usize>>>| {
                let mut current_page = use_signal(|| 1usize);

                let _resource = {
                    let fetched_pages = fetched_pages.clone();
                    use_resource(move || {
                        let page = (*current_page.read()).max(1);
                        fetched_pages.borrow_mut().push(page);
                        async move {}
                    })
                };

                // Stands in for the operator navigating to page two (the
                // roster's last page, with a single row on it) before
                // removing that row.
                use_future(move || async move {
                    current_page.set(2);
                });

                // Stands in for `on_confirm_remove`'s success branch, some
                // time after the remove's own request lands.
                use_future(move || async move {
                    tokio::time::sleep(Duration::from_millis(50)).await;
                    reset_page_after_remove(&mut current_page);
                });

                rsx! {}
            },
            fetched_pages.clone(),
        );

        dom.rebuild_in_place();
        tokio::select! {
            _ = dom.wait_for_work() => {}
            _ = tokio::time::sleep(Duration::from_millis(500)) => {}
        };
        dom.render_immediate(&mut NoOpMutations);

        let pages = fetched_pages.borrow().clone();
        assert!(
            pages.contains(&2),
            "test setup must have navigated to page two before the remove, got {pages:?}"
        );
        assert_eq!(
            pages.last(),
            Some(&1),
            "removing the last row on page two must reset to page one and refetch it, got {pages:?}"
        );
    }
}

#[derive(Props, Clone, PartialEq)]
pub struct MembersPageProps {
    pub tab: String,
}

#[component]
pub fn MembersPage(props: MembersPageProps) -> Element {
    use_page_title("Members");
    let auth = crate::hooks::use_auth();
    // Phase 3 T28: the page gate is "manager and up" so a non-admin
    // manager still reads the roster; the row-level actions below render
    // only when the stricter admin gate also holds.
    // SPEC-6.1.17: page gate is manager-and-up, distinct from the admin gate on mutation controls below.
    // SPEC-6.4.15: the view gate and the mutation gate must stay distinct.
    let can_manage = auth
        .read()
        .user
        .as_ref()
        .is_some_and(|u| u.role.can_manage_users());
    let is_admin = auth.read().is_admin();
    let is_org_tenant = auth.read().is_org_tenant();
    let navigator = use_navigator();
    let active = Tab::from_query(&props.tab);
    // Every hook runs before the first early return below so
    // the hook count stays stable across renders.
    let mut show_invite_user = use_signal(|| false);

    // Members is an org-tenant concept; a personal tenant has one user
    // and nothing to list, so the page refuses rather than renders an
    // empty shell.
    if !is_org_tenant {
        return rsx! {
            ContentUnavailable { title: "Members".to_string() }
        };
    }
    if !can_manage {
        return rsx! {
            ContentUnavailable { title: "Members".to_string() }
        };
    }

    rsx! {
        PageHeader {
            title: "Members".to_string(),
            actions: if is_admin && active == Tab::People {
                Some(rsx! {
                    // "Invite guest" would create a bunyip grant invitation
                    // that lands this tenant in another workspace's roster
                    // through the webhook that feeds `mokosh_bunyip_grants`.
                    // The endpoint is not here yet (follow-up on the server),
                    // so the affordance is shown but disabled with a hint
                    // instead of fabricating a flow.
                    Button {
                        variant: ButtonVariant::Secondary,
                        disabled: true,
                        title: "Guest invitations are issued from the Bunyip hub. Coming soon.".to_string(),
                        "Invite guest"
                    }
                    Button {
                        variant: ButtonVariant::Primary,
                        onclick: move |_| show_invite_user.set(true),
                        "Invite user"
                    }
                })
            } else {
                None
            },
        }
        div { class: "flex gap-2 border-b border-line mb-4",
            for t in [Tab::People, Tab::Teams, Tab::Invitations] {
                {
                    let is_active = active == t;
                    let class = if is_active {
                        "px-3 py-2 text-sm font-medium border-b-2 border-accent text-content"
                    } else {
                        "px-3 py-2 text-sm text-muted hover:text-content"
                    };
                    let slug = t.slug().to_string();
                    let label = t.label();
                    rsx! {
                        button {
                            key: "{slug}",
                            r#type: "button",
                            class,
                            onclick: move |_| {
                                navigator.replace(Route::MembersPage { tab: slug.clone() });
                            },
                            "{label}"
                        }
                    }
                }
            }
        }
        // SPEC-6.1.17: three tabs, People/Teams/Invitations.
        match active {
            Tab::People => rsx! { PeoplePane { can_mutate: is_admin } },
            Tab::Teams => rsx! {
                crate::pages::members_teams_tab::TeamsTab {}
            },
            Tab::Invitations => rsx! {
                InvitationsTab { can_mutate: is_admin }
            },
        }
        if show_invite_user() {
            InviteUserModal {
                onclose: move |_| show_invite_user.set(false),
                onsaved: move |_| {
                    show_invite_user.set(false);
                    navigator.replace(Route::MembersPage { tab: "invitations".to_string() });
                },
            }
        }
    }
}

#[component]
fn InviteUserModal(onclose: EventHandler<()>, onsaved: EventHandler<()>) -> Element {
    let mut email = use_signal(String::new);
    let mut role = use_signal(|| String::from("technician"));
    let mut saving = use_signal(|| false);
    let mut error = use_signal(String::new);

    let role_options: Vec<SelectOption> = ROLE_PICKER
        .iter()
        .map(|(v, l)| SelectOption::new(*v, *l))
        .collect();

    // Shape mirrors `src/pages/invitations.rs`'s preview_context: the
    // server builds the accept link and expiry at send time, so the
    // preview only needs the recipient and role the form holds today.
    let preview_context = move |_: ()| {
        serde_json::json!({
            "recipient_email": email.read().trim(),
            "role": role.read().clone(),
        })
    };

    let submit = move |_| {
        if saving() {
            return;
        }
        let e = email.read().trim().to_string();
        if e.is_empty() {
            error.set("Email is required.".to_string());
            return;
        }
        let r = role.read().clone();
        saving.set(true);
        error.set(String::new());
        spawn(async move {
            #[cfg(feature = "app")]
            {
                let body = serde_json::json!({ "email": e, "role": r });
                #[derive(serde::Deserialize)]
                struct Created {
                    #[allow(dead_code)]
                    id: uuid::Uuid,
                    #[serde(default)]
                    mail_sent: Option<bool>,
                }
                // SPEC-6.7.10: send the invitation.
                match crate::hooks::fetch::api::post_authed::<Created, _>("/invitations", &body)
                    .await
                {
                    Ok(created) => {
                        if invite_mail_failed(created.mail_sent) {
                            crate::hooks::toast::push_toast(
                                AlertType::Warning,
                                MEMBERS_MAIL_NOT_SENT_WARNING,
                            );
                        } else {
                            crate::hooks::toast::push_toast(
                                AlertType::Success,
                                "Invitation sent.",
                            );
                        }
                        onsaved.call(());
                    }
                    Err(err) => error.set(format!("Could not send invite: {err}")),
                }
            }
            #[cfg(not(feature = "app"))]
            {
                let _ = (e, r);
            }
            saving.set(false);
        });
    };

    rsx! {
        Modal {
            open: true,
            title: "Invite user".to_string(),
            onclose: move |_| { if !saving() { onclose.call(()); } },
            footer: rsx! {
                Button {
                    variant: ButtonVariant::Secondary,
                    onclick: move |_| { if !saving() { onclose.call(()); } },
                    "Cancel"
                }
                crate::components::EmailPreview {
                    event_type: "invitations.created".to_string(),
                    context: preview_context,
                }
                Button {
                    variant: ButtonVariant::Primary,
                    loading: saving(),
                    onclick: submit,
                    MailIcon { size: IconSize::Small, class: "mr-2".to_string() }
                    "Send invite"
                }
            },
            div { class: "space-y-3",
                if !error.read().is_empty() {
                    StatusBanner { tone: BannerTone::Error, class: String::new(),
                        {error.read().clone()}
                    }
                }
                Input {
                    name: "invite_email",
                    label: "Email",
                    r#type: "email".to_string(),
                    value: email(),
                    required: true,
                    disabled: saving(),
                    oninput: move |e: FormEvent| { error.set(String::new()); email.set(e.value()); },
                }
                Select {
                    name: "invite_role",
                    label: "Role",
                    options: role_options,
                    value: role(),
                    disabled: saving(),
                    onchange: move |e: FormEvent| { role.set(e.value()); },
                }
                p { class: "text-xs text-muted",
                    "The invitee receives an email with a link to accept and set their password."
                }
            }
        }
    }
}

#[component]
fn PeoplePane(can_mutate: bool) -> Element {
    let mut search = use_signal(String::new);
    let mut role_filter = use_signal(String::new);
    let mut kind_filter = use_signal(String::new);
    let mut team_filter = use_signal(String::new);
    // Debounce the search box so a burst of keystrokes
    // fires one refetch per pause in typing rather than one per keystroke.
    // SPEC-6.6.2: 300ms debounce; search/filter changes reset the current page.
    let search_debounced = crate::hooks::use_debounced_signal(search, 300);
    // Paging state for the roster, reset to page 1 on every
    // search/filter change (the `assets.rs` pattern) so a stale page number
    // from a bigger result set never strands the operator on an out-of-range
    // page of a smaller one.
    let mut current_page = use_signal(|| 1usize);

    // Team filter options, mirroring the invite modal's team picker
    // (`invitations.rs`): every active team, fetched once via the paging
    // helper so a tenant with more teams than one page still lists them all.
    let teams_resource = use_resource(move || async move {
        let _gen = crate::hooks::fetch::active_tenant_generation();
        #[cfg(feature = "app")]
        {
            // SPEC-6.7.10: load the team filter options.
            crate::hooks::fetch::api::get_all_authed::<TeamOption>("/teams")
                .await
                .inspect_err(|e| tracing::warn!("team filter load failed: {e}"))
                .ok()
        }
        #[cfg(not(feature = "app"))]
        {
            Some(Vec::<TeamOption>::new())
        }
    });
    let team_options: Vec<SelectOption> = {
        let mut opts = vec![SelectOption::new("", "All teams")];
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
    let role_options: Vec<SelectOption> = {
        let mut opts = vec![SelectOption::new("", "All roles")];
        opts.extend(ROLE_PICKER.iter().map(|(v, l)| SelectOption::new(*v, *l)));
        opts
    };
    let kind_options: Vec<SelectOption> = {
        let mut opts = vec![SelectOption::new("", "All kinds")];
        opts.extend(KIND_PICKER.iter().map(|(v, l)| SelectOption::new(*v, *l)));
        opts
    };

    let mut members = use_resource(move || {
        let filters = MembersFilters {
            q: search_debounced.read().trim().to_string(),
            role: role_filter.read().clone(),
            kind: kind_filter.read().clone(),
            team_id: team_filter.read().clone(),
        };
        let page = (*current_page.read()).max(1);
        async move {
            let _gen = crate::hooks::fetch::active_tenant_generation();
            let _reachable = crate::hooks::use_server_reachable();
            // SPEC-6.5.10: log on a failed load.
            fetch_members_page(&filters, page)
                .await
                .inspect_err(|e| tracing::error!("members list load failed: {e}"))
                .ok()
        }
    });
    let snap = members.read_unchecked();
    // Action state: the row the operator picked for removal, and the last
    // dispatch error (rendered inside the confirm dialog so it sits next
    // to the button that produced it, matching the ConfirmDialog's
    // `error` prop contract).
    let mut remove_target: Signal<Option<MemberRow>> = use_signal(|| None);
    let mut remove_error: Signal<String> = use_signal(String::new);
    let mut remove_busy: Signal<bool> = use_signal(|| false);
    let mut role_error: Signal<String> = use_signal(String::new);

    // `use_callback` gives a stable handle across `PeoplePane` renders so
    // `PeopleBodyProps::eq`'s closure-identity comparison does not force
    // `PeopleBody` to re-execute (and re-clone the roster) on an unrelated
    // signal change (e.g. `remove_busy`, `remove_error`, `role_error`).
    let on_change_role = use_callback(move |(row, new_role): (MemberRow, String)| {
        role_error.set(String::new());
        spawn(async move {
            #[cfg(feature = "app")]
            {
                match change_role(&row, &new_role).await {
                    Ok(()) => members.restart(),
                    // SPEC-6.5.11: failed role change, scoped to this control.
                    Err(e) => role_error.set(format!("Could not change role: {e}")),
                }
            }
            #[cfg(not(feature = "app"))]
            {
                let _ = (row, new_role);
            }
        });
    });

    let on_confirm_remove = move |_| {
        let Some(row) = remove_target.read().clone() else {
            return;
        };
        remove_busy.set(true);
        remove_error.set(String::new());
        spawn(async move {
            #[cfg(feature = "app")]
            {
                match remove(&row).await {
                    Ok(()) => {
                        remove_target.set(None);
                        remove_busy.set(false);
                        reset_page_after_remove(&mut current_page);
                        members.restart();
                    }
                    // SPEC-6.5.11: failed remove, scoped to the confirm dialog.
                    Err(e) => {
                        remove_busy.set(false);
                        remove_error.set(format!("Could not remove: {e}"));
                    }
                }
            }
            #[cfg(not(feature = "app"))]
            {
                let _ = row;
                remove_busy.set(false);
            }
        });
    };

    let on_cancel_remove = move |_| {
        remove_target.set(None);
        remove_error.set(String::new());
    };

    let on_remove = use_callback(move |row: MemberRow| {
        remove_error.set(String::new());
        remove_target.set(Some(row));
    });

    let on_page_change = use_callback(move |p: usize| current_page.set(p));

    let (confirm_title, confirm_message, confirm_text) = match &*remove_target.read() {
        Some(MemberRow::User {
            placed_by_grant_id: None,
            ..
        }) => {
            let target = remove_target.read().clone().unwrap();
            (
                format!("Deactivate {}?", row_display_name(&target)),
                "Their access to this workspace ends. You can reactivate them later.".to_string(),
                "Deactivate".to_string(),
            )
        }
        Some(row) => (
            format!("Revoke access for {}?", row_display_name(row)),
            "They lose access to this workspace immediately. You can re-invite later.".to_string(),
            "Revoke access".to_string(),
        ),
        None => (String::new(), String::new(), "Confirm".to_string()),
    };

    rsx! {
        div { class: "flex flex-col sm:flex-row gap-4",
            div { class: "flex-1",
                SearchInput {
                    value: search.read().clone(),
                    placeholder: "Search people…",
                    oninput: move |e: FormEvent| {
                        search.set(e.value());
                        current_page.set(1);
                    },
                }
            }
            Select {
                name: "people_role_filter",
                options: role_options,
                value: role_filter.read().clone(),
                onchange: move |e: FormEvent| {
                    role_filter.set(e.value());
                    current_page.set(1);
                },
            }
            Select {
                name: "people_kind_filter",
                options: kind_options,
                value: kind_filter.read().clone(),
                onchange: move |e: FormEvent| {
                    kind_filter.set(e.value());
                    current_page.set(1);
                },
            }
            Select {
                name: "people_team_filter",
                options: team_options,
                value: team_filter.read().clone(),
                onchange: move |e: FormEvent| {
                    team_filter.set(e.value());
                    current_page.set(1);
                },
            }
        }
        if !role_error.read().is_empty() {
            StatusBanner { tone: BannerTone::Error, class: "mb-3".to_string(),
                {role_error.read().clone()}
            }
        }
        PeopleBody {
            loading: snap.is_none(),
            payload: match &*snap {
                Some(Some(payload)) => Some(payload.clone()),
                _ => None,
            },
            can_mutate,
            current_page: (*current_page.read()).max(1),
            per_page: PER_PAGE,
            on_change_role,
            on_remove,
            on_page_change,
        }
        ConfirmDialog {
            open: remove_target.read().is_some(),
            title: confirm_title,
            message: confirm_message,
            confirm_text,
            destructive: true,
            loading: *remove_busy.read(),
            error: remove_error.read().clone(),
            onconfirm: on_confirm_remove,
            oncancel: on_cancel_remove,
        }
    }
}

#[derive(Props, Clone, PartialEq)]
struct PeopleBodyProps {
    /// `None` once the initial fetch resolves (success or failure); `true`
    /// while `use_resource` has not yet produced a value.
    loading: bool,
    /// `None` covers both "still loading" and "fetch failed"; `rows.is_empty()`
    /// on `Some` covers the zero-rows case. `TableEmpty` renders both with
    /// their own wording, matching Teams' loading/empty split.
    payload: Option<MembersResponse>,
    can_mutate: bool,
    current_page: usize,
    per_page: usize,
    on_change_role: EventHandler<(MemberRow, String)>,
    on_remove: EventHandler<MemberRow>,
    on_page_change: EventHandler<usize>,
}

#[component]
fn PeopleBody(props: PeopleBodyProps) -> Element {
    let loading = props.loading;
    let payload = props.payload;
    let can_mutate = props.can_mutate;
    let current_page = props.current_page;
    let per_page = props.per_page;
    let on_change_role = props.on_change_role;
    let on_remove = props.on_remove;
    let on_page_change = props.on_page_change;
    let columns = if can_mutate { 6 } else { 5 };
    let rows: Vec<MemberRow> = payload.as_ref().map(|p| p.rows.clone()).unwrap_or_default();
    let total_items = payload.as_ref().map(|p| p.total as usize).unwrap_or(0);

    rsx! {
        // SPEC-6.5.10: guest-identity-lookup-unreachable warning banner.
        if let Some(payload) = &payload {
            if !payload.bunyip_reachable {
                StatusBanner { tone: BannerTone::Warning, class: "mb-3".to_string(),
                    "Guest list unavailable: the identity service could not be reached. Native users are shown; guests may be missing."
                }
            }
        }
        DataTable {
            loading,
            total_items,
            current_page,
            per_page,
            columns,
            onpagechange: move |p| on_page_change.call(p),
            Table {
                TableHead {
                    TableRow {
                        TableHeader { "Name" }
                        TableHeader { "Email" }
                        TableHeader { "Kind" }
                        TableHeader { "Role" }
                        TableHeader { "Teams" }
                        if can_mutate {
                            TableHeader { span { class: "sr-only", "Actions" } }
                        }
                    }
                }
                if loading {
                    TableLoading { columns, rows: 3 }
                // SPEC-6.5.10: failed-load message.
                } else if payload.is_none() {
                    TableEmpty {
                        columns,
                        message: "Could not load the member list.".to_string(),
                    }
                // SPEC-6.5.10: empty-roster message.
                } else if rows.is_empty() {
                    TableEmpty {
                        columns,
                        message: "Nobody has access to this workspace yet.".to_string(),
                    }
                } else {
                    TableBody {
                        for row in rows.iter() {
                            {
                                let (variant, kind_label) = row_kind_badge(row);
                                let key = match row {
                                    MemberRow::User { user_id, .. } => format!("u:{user_id}"),
                                    MemberRow::UnplacedGuest { grant_id, .. } => {
                                        format!("g:{grant_id}")
                                    }
                                };
                                let display_name = row_display_name(row);
                                let email = row_email(row);
                                let role = row_role(row).to_string();
                                let teams = row_teams(row).to_vec();
                                let last_login_label = row_last_login_label(row);
                                let granted_at_label = row_granted_at_label(row);
                                rsx! {
                                    TableRow { key: "{key}",
                                        TableCell { class: "font-medium", "{display_name}" }
                                        TableCell { class: "text-muted", "{email}" }
                                        TableCell {
                                            Badge { variant, "{kind_label}" }
                                            if !granted_at_label.is_empty() {
                                                span { class: "ml-2 text-xs text-muted", "{granted_at_label}" }
                                            }
                                        }
                                        TableCell {
                                            "{role_picker_label(&role)}"
                                            if !last_login_label.is_empty() {
                                                span { class: "ml-2 text-xs text-muted", "{last_login_label}" }
                                            }
                                        }
                                        TableCell {
                                            {
                                                let shown: Vec<_> = teams.iter().take(3).cloned().collect();
                                                let overflow = teams.len().saturating_sub(shown.len());
                                                rsx! {
                                                    div { class: "flex flex-wrap gap-1",
                                                        for t in shown.iter() {
                                                            {
                                                                let tk = t.team_id.to_string();
                                                                let name = t.team_name.clone();
                                                                rsx! {
                                                                    Badge { key: "{tk}", variant: BadgeVariant::Gray, "{name}" }
                                                                }
                                                            }
                                                        }
                                                        if overflow > 0 {
                                                            span { class: "text-xs text-muted",
                                                                "+{overflow} more"
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                        if can_mutate {
                                            TableCell {
                                                div { class: "flex items-center gap-2",
                                                    {
                                                        let row_for_role = row.clone();
                                                        let options: Vec<SelectOption> = ROLE_PICKER
                                                            .iter()
                                                            .map(|(v, l)| SelectOption::new(*v, *l))
                                                            .collect();
                                                        rsx! {
                                                            Select {
                                                                name: format!("role-{key}"),
                                                                options,
                                                                value: role.clone(),
                                                                onchange: move |e: FormEvent| {
                                                                    on_change_role
                                                                        .call((row_for_role.clone(), e.value()));
                                                                },
                                                            }
                                                        }
                                                    }
                                                    {
                                                        let row_for_remove = row.clone();
                                                        rsx! {
                                                            button {
                                                                r#type: "button",
                                                                class: "text-sm text-red-600 hover:text-red-700 dark:text-red-400 dark:hover:text-red-300",
                                                                onclick: move |_| on_remove.call(row_for_remove.clone()),
                                                                "Remove"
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
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Invitations tab
//
// The grant-invitation surface shipped as `/api/v1/grants/invitations`
// (owner outbox + CRUD) and `/api/v1/my-grants/invitations` (grantee inbox,
// the id-scoped accept/decline was added there). This tab renders the
// pending team-invitations from `GET /invitations`, the same source the
// admin page reads, so the operator has a working "who have I invited" view
// in one place inside the members page. Cross-account grants an owner sent
// to another Bunyip user live on `/api/v1/grants/invitations` and surface
// elsewhere; folding the two inboxes together is a future design pass that
// does not change the shell here. Cancel per row stays optimistic (no
// confirm; the invitee has never had access, so cancelling costs nothing)
// matching the design's Cancel-is-one-click posture.

#[derive(Clone, Debug, PartialEq, Deserialize)]
struct TeamInvitation {
    id: uuid::Uuid,
    #[serde(default)]
    email: String,
    #[serde(default)]
    role: String,
    expires_at: chrono::DateTime<chrono::Utc>,
}

#[component]
fn InvitationsTab(can_mutate: bool) -> Element {
    let mut invites = use_resource(move || async move {
        let _gen = crate::hooks::fetch::active_tenant_generation();
        let _reachable = crate::hooks::use_server_reachable();
        #[cfg(feature = "app")]
        {
            // SPEC-6.7.10: list pending invitations.
            crate::hooks::fetch::api::get_all_authed::<TeamInvitation>("/invitations")
                .await
                .inspect_err(|e| tracing::error!("invitations list load failed: {e}"))
                .ok()
        }
        #[cfg(not(feature = "app"))]
        {
            Some(Vec::<TeamInvitation>::new())
        }
    });
    let snap = invites.read_unchecked();
    let mut cancel_error: Signal<String> = use_signal(String::new);
    let mut pending_cancel: Signal<Option<(uuid::Uuid, String)>> = use_signal(|| None);
    let mut cancelling: Signal<bool> = use_signal(|| false);

    let on_confirm_cancel = move |_| {
        let Some((invite_id, _email)) = pending_cancel.read().clone() else {
            return;
        };
        cancelling.set(true);
        cancel_error.set(String::new());
        spawn(async move {
            #[cfg(feature = "app")]
            {
                let path = format!("/invitations/{invite_id}");
                // SPEC-6.7.10: cancel the invitation.
                match crate::hooks::fetch::api::delete_authed(&path).await {
                    Ok(()) => {
                        pending_cancel.set(None);
                        cancelling.set(false);
                        invites.restart();
                    }
                    // SPEC-6.5.11: failed cancel, scoped to this row.
                    Err(e) => {
                        cancelling.set(false);
                        cancel_error.set(format!("Could not cancel: {e}"));
                    }
                }
            }
            #[cfg(not(feature = "app"))]
            {
                let _ = invite_id;
                cancelling.set(false);
            }
        });
    };

    let on_cancel_dialog = move |_| {
        if !*cancelling.read() {
            pending_cancel.set(None);
            cancel_error.set(String::new());
        }
    };

    let (confirm_title, confirm_message) = match &*pending_cancel.read() {
        Some((_, email)) => (
            format!("Cancel invitation for {email}?"),
            "They will no longer be able to accept this invite. You can send a new one later."
                .to_string(),
        ),
        None => (String::new(), String::new()),
    };

    let loading = snap.is_none();
    let load_failed = matches!(&*snap, Some(None));
    let rows: Vec<TeamInvitation> = match &*snap {
        Some(Some(rows)) => rows.clone(),
        _ => Vec::new(),
    };
    let columns = if can_mutate { 4 } else { 3 };

    rsx! {
        if !cancel_error.read().is_empty() {
            StatusBanner { tone: BannerTone::Error, class: "mb-3".to_string(),
                {cancel_error.read().clone()}
            }
        }
        DataTable {
            loading,
            columns,
            Table {
                TableHead {
                    TableRow {
                        TableHeader { "Email" }
                        TableHeader { "Role" }
                        TableHeader { "Expires" }
                        if can_mutate {
                            TableHeader { span { class: "sr-only", "Actions" } }
                        }
                    }
                }
                if loading {
                    TableLoading { columns, rows: 3 }
                // SPEC-6.5.11: failed invitation list load message.
                } else if load_failed {
                    TableEmpty {
                        columns,
                        message: "Couldn't load pending invitations. Refresh to try again.".to_string(),
                    }
                } else if rows.is_empty() {
                    TableEmpty {
                        columns,
                        message: "No pending invitations. Invite a user from the People tab to send one."
                            .to_string(),
                    }
                } else {
                    TableBody {
                        for invite in rows.iter() {
                            {
                                let id = invite.id;
                                let email = invite.email.clone();
                                let role = invite.role.clone();
                                let expires = invite.expires_at.format("%Y-%m-%d").to_string();
                                rsx! {
                                    TableRow { key: "{id}",
                                        TableCell { class: "font-medium", "{email}" }
                                        TableCell { class: "text-muted", "{role_picker_label(&role)}" }
                                        TableCell { class: "text-muted", "{expires}" }
                                        if can_mutate {
                                            TableCell {
                                                button {
                                                    r#type: "button",
                                                    class: "text-sm text-red-600 hover:text-red-700 dark:text-red-400 dark:hover:text-red-300",
                                                    onclick: {
                                                        let email_for_prompt = email.clone();
                                                        move |_| {
                                                            cancel_error.set(String::new());
                                                            pending_cancel.set(Some((id, email_for_prompt.clone())));
                                                        }
                                                    },
                                                    "Cancel"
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
        ConfirmDialog {
            open: pending_cancel.read().is_some(),
            title: confirm_title,
            message: confirm_message,
            confirm_text: "Cancel invitation".to_string(),
            cancel_text: "Keep invitation".to_string(),
            destructive: true,
            loading: *cancelling.read(),
            error: cancel_error.read().clone(),
            onconfirm: on_confirm_cancel,
            oncancel: on_cancel_dialog,
        }
    }
}

const MEMBERS_MAIL_NOT_SENT_WARNING: &str =
    "Invitation created, but the email could not be sent; share the link manually or check the mail relay";

// Only an explicit `false` warns; `None` (older server) and `Some(true)` keep the
// plain success path. Mirrors the Invitations page's mail_failed helper.
fn invite_mail_failed(mail_sent: Option<bool>) -> bool {
    mail_sent == Some(false)
}

#[cfg(test)]
mod tests {
    //! T21 / T22 / T23 / T24 / T25: pin the dispatch URL per row kind.
    //! These are deliberate re-assertions of the one place the server
    //! surface differs between native users and grantees. A refactor
    //! that routes a guest's role change through `/users` would
    //! silently drop a bunyip-side invariant; this is the test that
    //! catches it before CI runs.

    use super::{
        change_role_path, invite_mail_failed, remove_action_path, role_picker_label,
        row_granted_at_label, row_last_login_label, MemberRow, MembersFilters, ROLE_PICKER,
    };
    use chrono::{TimeZone, Utc};
    use uuid::Uuid;

    #[test]
    fn role_picker_label_renders_admin_as_owner() {
        assert_eq!(role_picker_label("admin"), "Owner");
    }

    #[test]
    fn role_picker_label_falls_back_to_display_role_label_for_an_unlisted_role() {
        assert_eq!(role_picker_label("super_admin"), "Super admin");
    }

    #[test]
    fn role_picker_label_matches_display_role_label_for_every_role_outside_the_picker() {
        for role in ["super_admin", "ops", "service_delivery", "", "unknown_role"] {
            assert!(
                !ROLE_PICKER.iter().any(|(value, _)| *value == role),
                "test role {role:?} must not be in ROLE_PICKER"
            );
            assert_eq!(
                role_picker_label(role),
                crate::utils::roles::display_role_label(role)
            );
        }
    }

    #[test]
    fn members_filters_query_suffix_omits_unset_fields() {
        let filters = MembersFilters::default();
        assert_eq!(filters.query_suffix(), "");
    }

    #[test]
    fn members_filters_query_suffix_includes_set_fields() {
        let filters = MembersFilters {
            q: "a b".to_string(),
            role: "manager".to_string(),
            kind: "guest".to_string(),
            team_id: "11111111-1111-4111-8111-111111111111".to_string(),
        };
        assert_eq!(
            filters.query_suffix(),
            "&q=a%20b&role=manager&kind=guest&team_id=11111111-1111-4111-8111-111111111111"
        );
    }

    fn native_user() -> MemberRow {
        MemberRow::User {
            user_id: Uuid::parse_str("11111111-1111-4111-8111-111111111111").unwrap(),
            email: "native@acme.example".to_string(),
            first_name: "Nat".to_string(),
            last_name: "Native".to_string(),
            role: "manager".to_string(),
            status: "active".to_string(),
            last_login_at: None,
            team_memberships: Vec::new(),
            placed_by_grant_id: None,
        }
    }

    fn placed_guest(grant_id: &str) -> MemberRow {
        MemberRow::User {
            user_id: Uuid::parse_str("22222222-2222-4222-8222-222222222222").unwrap(),
            email: "guest@partner.example".to_string(),
            first_name: "Grace".to_string(),
            last_name: "Guest".to_string(),
            role: "manager".to_string(),
            status: "active".to_string(),
            last_login_at: None,
            team_memberships: Vec::new(),
            placed_by_grant_id: Some(grant_id.to_string()),
        }
    }

    fn unplaced_guest(grant_id: &str) -> MemberRow {
        MemberRow::UnplacedGuest {
            grant_id: grant_id.to_string(),
            grantee_email: None,
            grantee_name: None,
            role: "finance".to_string(),
            granted_at: None,
        }
    }

    #[test]
    fn row_last_login_label_is_never_when_absent_and_relative_when_present() {
        assert_eq!(row_last_login_label(&native_user()), "never");
        let logged_in = MemberRow::User {
            user_id: Uuid::parse_str("11111111-1111-4111-8111-111111111111").unwrap(),
            email: "native@acme.example".to_string(),
            first_name: "Nat".to_string(),
            last_name: "Native".to_string(),
            role: "manager".to_string(),
            status: "active".to_string(),
            last_login_at: Some(Utc.with_ymd_and_hms(2020, 1, 1, 0, 0, 0).unwrap()),
            team_memberships: Vec::new(),
            placed_by_grant_id: None,
        };
        assert!(!row_last_login_label(&logged_in).is_empty());
        assert_eq!(row_last_login_label(&unplaced_guest("grant-abc")), "");
    }

    #[test]
    fn row_granted_at_label_is_empty_for_users_and_absent_guests() {
        assert_eq!(row_granted_at_label(&native_user()), "");
        assert_eq!(row_granted_at_label(&unplaced_guest("grant-abc")), "");
        let granted = MemberRow::UnplacedGuest {
            grant_id: "grant-abc".to_string(),
            grantee_email: None,
            grantee_name: None,
            role: "finance".to_string(),
            granted_at: Some(Utc.with_ymd_and_hms(2020, 1, 1, 0, 0, 0).unwrap()),
        };
        assert!(!row_granted_at_label(&granted).is_empty());
    }

    #[test]
    fn t21_change_role_on_a_native_user_hits_users() {
        let row = native_user();
        assert_eq!(
            change_role_path(&row),
            "/users/11111111-1111-4111-8111-111111111111"
        );
    }

    #[test]
    fn t22_change_role_on_a_placed_guest_hits_grants() {
        let row = placed_guest("grant-abc");
        assert_eq!(change_role_path(&row), "/grants/grant-abc");
    }

    #[test]
    fn t23_change_role_on_an_unplaced_guest_hits_grants() {
        let row = unplaced_guest("grant-def");
        assert_eq!(change_role_path(&row), "/grants/grant-def");
    }

    #[test]
    fn t24_remove_a_native_user_hits_users() {
        let row = native_user();
        assert_eq!(
            remove_action_path(&row),
            "/users/11111111-1111-4111-8111-111111111111"
        );
    }

    #[test]
    fn t25_remove_a_placed_guest_hits_grants() {
        let row = placed_guest("grant-xyz");
        assert_eq!(remove_action_path(&row), "/grants/grant-xyz");
    }

    #[test]
    fn remove_an_unplaced_guest_hits_grants() {
        let row = unplaced_guest("grant-uvw");
        assert_eq!(remove_action_path(&row), "/grants/grant-uvw");
    }

    #[test]
    fn invite_mail_failed_only_on_explicit_false() {
        assert!(invite_mail_failed(Some(false)));
        assert!(!invite_mail_failed(Some(true)));
        assert!(!invite_mail_failed(None));
    }
}
