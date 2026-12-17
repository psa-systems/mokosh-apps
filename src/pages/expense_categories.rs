//! The tenant's own taxonomy of what money went to.
//!
//! A category is applied to a bill line or an expense line to classify the
//! cost. One taxonomy per tenant: a tenant seeds its own set rather than
//! inheriting a global list, because an MSP's chart of costs is theirs and
//! an inherited list is one nobody owns.
//!
//! The same Settings page shape Products and Vendors use, with one
//! difference the server dictates: there is no DELETE route, so a category
//! is retired with `is_active = false` and the modal offers no Delete
//! button. Retiring rather than deleting is also the right model, because a
//! bill line already classified keeps naming it.
//!
//! Finance-gated, like its siblings and for the same reason: the server
//! answers `super_admin | admin | finance`.
//!
//! A QuickBooks tenant maps each of these to a ledger account on the
//! provider's mapping page: a QuickBooks bill line carries an
//! `AccountRef`, and the category is what resolves it.

use dioxus::prelude::*;
use serde::Deserialize;

use crate::components::{
    use_page_title, Badge, BadgeVariant, Button, ButtonVariant, DataTable, ErrorBanner, IconSize,
    PageHeader, PlusIcon, SettingFormModal, Table, TableBody, TableCell, TableEmpty, TableHead,
    TableHeader, TableLoading, TableRow,
};
use crate::utils::{FormGuard, Paginated, Rule};
use crate::Route;

const PER_PAGE: usize = 25;

/// `ExpenseCategoryResponse`.
#[derive(Clone, Debug, PartialEq, Deserialize)]
struct RemoteCategory {
    id: uuid::Uuid,
    #[serde(default)]
    name: String,
    #[serde(default)]
    is_active: bool,
}

/// The list path for a page. Pagination and nothing else, which is all
/// `GET /expense-categories` reads.
// SPEC-10.43.3: pagination only; no filter parameters exist on this route.
pub(crate) fn list_path(page: usize) -> String {
    format!("/expense-categories?page={page}&per_page={PER_PAGE}")
}

/// `/settings/expense-categories`. Finance-gated like Products.
#[component]
pub fn ExpenseCategoriesSettingsPage() -> Element {
    let auth = crate::hooks::use_auth();
    let has_finance = auth
        .read()
        .user
        .as_ref()
        .map(|u| u.role.can_manage_billing())
        .unwrap_or(false);

    use_page_title("Expense Categories");
    // SPEC-10.43.1: gate before the body so no list request is made.
    if !has_finance {
        return rsx! {
            crate::pages::billing::NoFinancePermission { title: "Expense Categories" }
        };
    }
    rsx! { ExpenseCategoriesSettingsBody {} }
}

#[component]
fn ExpenseCategoriesSettingsBody() -> Element {
    let mut page = use_signal(|| 1usize);
    let mut editing = use_signal(|| None::<CategoryFormState>);

    let current_page = (*page.read()).max(1);
    let mut resource = use_resource(move || {
        // Read inside the closure so the resource subscribes to the page
        // signal itself.
        // SPEC-10.43.4: page, tenant and reachability all re-run this fetch.
        let path = list_path((*page.read()).max(1));
        async move {
            let _gen = crate::hooks::fetch::active_tenant_generation();
            let _reachable = crate::hooks::use_server_reachable();
            crate::hooks::fetch::api::get_authed::<Paginated<RemoteCategory>>(&path)
                .await
                .inspect_err(|e| tracing::error!("expense category list load failed: {e}"))
                .ok()
        }
    });

    let snap = resource.read_unchecked();
    let is_loading = snap.is_none();
    let fetch_failed = matches!(*snap, Some(None));
    let (rows, total): (Vec<RemoteCategory>, u64) = match &*snap {
        Some(Some(resp)) => (resp.data.clone(), resp.meta.total),
        _ => (Vec::new(), 0),
    };

    let reachable = crate::hooks::use_server_reachable();
    let can_mutate = crate::hooks::use_can_mutate();
    let can_write = crate::hooks::use_auth().read().can_write();
    // SPEC-10.43.5: an outage replaces the page; otherwise the banner below shows.
    if fetch_failed && !reachable {
        return rsx! {
            crate::components::ContentUnavailable { title: "Expense Categories".to_string() }
        };
    }

    rsx! {
        // SPEC-10.43.2
        PageHeader {
            title: "Expense Categories",
            subtitle: "What a cost was for, on a bill line or an expense claim",
            breadcrumbs: rsx! {
                crate::pages::settings::SettingsBreadcrumb { current: Route::SettingsExpenseCategories {} }
            },
            actions: rsx! {
                Button {
                    variant: ButtonVariant::Primary,
                    // SPEC-10.43.9
                    disabled: !can_mutate || !can_write,
                    title: (!can_mutate).then(|| "Can't do this while the server is unreachable".to_string()),
                    onclick: move |_| editing.set(Some(CategoryFormState::new())),
                    PlusIcon { size: IconSize::Small, class: "mr-2".to_string() }
                    "New Category"
                }
            },
        }

        p { class: "mb-4 text-sm text-muted",
            "Your own list, not an inherited one. A QuickBooks tenant also maps each category to a ledger account on the QuickBooks page, because every bill line QuickBooks accepts names the account it posts to."
        }

        // SPEC-10.43.5
        if fetch_failed {
            ErrorBanner { class: "mb-3", "Could not load expense categories. Refresh the page to retry." }
        }

        // SPEC-10.43.13
        DataTable {
            loading: is_loading,
            total_items: total as usize,
            current_page,
            per_page: PER_PAGE,
            columns: 2,
            onpagechange: move |p| page.set(p),
            Table {
                TableHead {
                    TableRow {
                        TableHeader { "Name" }
                        TableHeader { "Status" }
                    }
                }
                // SPEC-10.43.6, SPEC-10.43.7: empty state only when the load succeeded.
                if is_loading {
                    TableLoading { columns: 2, rows: 4 }
                } else if rows.is_empty() && !fetch_failed {
                    TableEmpty {
                        columns: 2,
                        title: "No categories yet".to_string(),
                        description: "Add the kinds of cost you want to see split out: hardware, software, colocation, travel.".to_string(),
                        actions: rsx! {
                            Button {
                                variant: ButtonVariant::Primary,
                                disabled: !can_mutate || !can_write,
                                title: (!can_mutate).then(|| "Can't do this while the server is unreachable".to_string()),
                                onclick: move |_| editing.set(Some(CategoryFormState::new())),
                                PlusIcon { size: IconSize::Small, class: "mr-2".to_string() }
                                "New Category"
                            }
                        },
                    }
                } else {
                    TableBody {
                        for row in rows.iter().cloned() {
                            {
                                let key = row.id.to_string();
                                let edit_state = CategoryFormState::from_existing(&row);
                                let name = row.name.clone();
                                let active = row.is_active;
                                rsx! {
                                    TableRow { key: "{key}", clickable: true,
                                        onclick: {
                                            let edit_state = edit_state.clone();
                                            move |_| editing.set(Some(edit_state.clone()))
                                        },
                                        TableCell {
                                            // The row opens a modal, so this cell is
                                            // the keyboard path. SPEC-10.43.10
                                            onactivate: move |_| editing.set(Some(edit_state.clone())),
                                            span { class: "font-medium text-accent", "{name}" }
                                        }
                                        TableCell {
                                            // SPEC-10.43.8
                                            if active {
                                                Badge { variant: BadgeVariant::Green, "Active" }
                                            } else {
                                                Badge { variant: BadgeVariant::Gray, "Retired" }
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

        if let Some(state) = editing.read().clone() {
            CategoryFormModal {
                state,
                onclose: move |_| editing.set(None),
                // SPEC-10.43.11
                onsaved: move |_| {
                    editing.set(None);
                    resource.restart();
                },
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
struct CategoryFormState {
    id: Option<String>,
    name: String,
    is_active: bool,
}

impl CategoryFormState {
    // SPEC-10.44.1
    fn new() -> Self {
        Self {
            id: None,
            name: String::new(),
            is_active: true,
        }
    }

    fn from_existing(c: &RemoteCategory) -> Self {
        Self {
            id: Some(c.id.to_string()),
            name: c.name.clone(),
            is_active: c.is_active,
        }
    }

    /// The `UpsertExpenseCategoryRequest` body.
    // SPEC-10.44.3
    fn body(&self) -> serde_json::Value {
        serde_json::json!({
            "name": self.name.trim(),
            "is_active": self.is_active,
        })
    }
}

#[derive(Props, Clone, PartialEq)]
struct CategoryFormModalProps {
    state: CategoryFormState,
    onclose: EventHandler<()>,
    onsaved: EventHandler<()>,
}

#[component]
fn CategoryFormModal(props: CategoryFormModalProps) -> Element {
    let initial = props.state.clone();
    let is_edit = initial.id.is_some();

    let mut name = use_signal(|| initial.name.clone());
    let mut is_active = use_signal(|| initial.is_active);
    let mut saving = use_signal(|| false);
    let mut error = use_signal(String::new);
    let mut name_err = use_signal(String::new);

    let onclose = props.onclose;
    let onsaved = props.onsaved;

    let save_id = initial.id.clone();
    let handle_save = move |_| {
        // SPEC-10.44.5
        if *saving.read() {
            return;
        }
        error.set(String::new());

        // SPEC-10.44.2: both rules are checked client side before any request.
        let mut guard = FormGuard::new();
        let name_v = name.read().trim().to_string();
        name_err.set(guard.field(
            "category_name",
            &name_v,
            "Name",
            &[Rule::Required, Rule::MaxLen(100)],
        ));
        if guard.blocked() {
            return;
        }

        saving.set(true);
        let body = CategoryFormState {
            id: save_id.clone(),
            name: name_v,
            is_active: *is_active.read(),
        }
        .body();
        let id = save_id.clone();
        spawn(async move {
            #[cfg(feature = "app")]
            {
                // SPEC-10.44.4
                let result = match id {
                    None => crate::hooks::fetch::api::post_authed::<serde_json::Value, _>(
                        "/expense-categories",
                        &body,
                    )
                    .await
                    .map(|_| ()),
                    Some(id) => crate::hooks::fetch::api::put_authed::<serde_json::Value, _>(
                        &format!("/expense-categories/{id}"),
                        &body,
                    )
                    .await
                    .map(|_| ()),
                };
                match result {
                    Ok(()) => onsaved.call(()),
                    // SPEC-10.44.6
                    Err(err) => error.set(format!("Could not save category: {err}")),
                }
            }
            saving.set(false);
        });
    };

    rsx! {
        SettingFormModal {
            // SPEC-10.44.7
            title: if is_edit { "Edit Category".to_string() } else { "New Category".to_string() },
            is_edit,
            saving: *saving.read(),
            deleting: false,
            error: error.read().clone(),
            onclose: move |_| onclose.call(()),
            onsave: handle_save,
            // No DELETE route exists, and retiring is the right model
            // anyway: a bill line already classified keeps naming it. The
            // handler is required by the shared modal's props and is never
            // reachable, because `deletable: false` renders no button.
            // SPEC-10.43.12, SPEC-10.44.8
            deletable: false,
            ondelete: move |_| {},
            create_label: "Create Category".to_string(),
            crate::components::Input {
                name: "category_name",
                label: "Name",
                placeholder: "e.g. Colocation",
                required: true,
                maxlength: 100,
                rules: vec![Rule::Required, Rule::MaxLen(100)],
                help: "Unique in your list, ignoring case.",
                error: name_err(),
                value: name.read().clone(),
                oninput: move |e: FormEvent| {
                    name_err.set(String::new());
                    name.set(e.value());
                },
            }
            crate::components::Checkbox {
                name: "category_active",
                label: "Active",
                help: "Untick to retire: it stays on every line already classified with it and is not offered on a new one. Tick again to bring it back.",
                checked: *is_active.read(),
                onchange: move |_| {
                    let next = !*is_active.read();
                    is_active.set(next);
                },
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_list_path_asks_only_for_a_page() {
        assert_eq!(list_path(1), "/expense-categories?page=1&per_page=25");
        assert_eq!(list_path(2), "/expense-categories?page=2&per_page=25");
    }

    /// The name is trimmed and the active flag goes as a boolean.
    #[test]
    fn the_body_matches_the_upsert_request() {
        let body = CategoryFormState {
            id: None,
            name: "  Colocation  ".into(),
            is_active: false,
        }
        .body();
        assert_eq!(body["name"], "Colocation");
        assert_eq!(body["is_active"], false);
        assert_eq!(
            body.as_object().map(|o| o.len()),
            Some(2),
            "two fields, which is what UpsertExpenseCategoryRequest takes"
        );
    }

    /// Retiring is the only way out, because the server mounts no DELETE.
    ///
    /// A Delete button here would post to a route that does not exist and
    /// come back 405, which reads as a bug rather than as a decision.
    #[test]
    fn the_modal_offers_no_delete() {
        let src = include_str!("expense_categories.rs");
        let modal = &src[src.find("fn CategoryFormModal").expect("the modal")
            ..src.find("mod tests").expect("this module")];
        assert!(
            modal.contains("deletable: false"),
            "the modal withholds Delete"
        );
        assert!(
            modal.contains("ondelete: move |_| {}"),
            "and the handler the shared props require does nothing, because \
             no button can reach it"
        );
    }
}

#[cfg(test)]
mod readonly_gate_tests {
    /// the New Category affordance in
    /// `ExpenseCategoriesSettingsBody` must gate on `can_write` in
    /// addition to `can_mutate`, so a ReadOnly caller sees it disabled
    /// even while the server is reachable. Slices off this module's
    /// own source first, since it quotes the exact pattern it checks
    /// for.
    fn code() -> String {
        let src = include_str!("expense_categories.rs");
        let end = src.find("mod readonly_gate_tests").unwrap();
        src[..end].split_whitespace().collect::<Vec<_>>().join(" ")
    }

    #[test]
    fn readonly_role_disables_new_category_affordance() {
        let code = code();
        assert_eq!(
            code.matches("let can_write = crate::hooks::use_auth().read().can_write();")
                .count(),
            1,
            "ExpenseCategoriesSettingsBody must read can_write"
        );
        assert_eq!(
            code.matches("disabled: !can_mutate || !can_write,").count(),
            2,
            "both New Category buttons must combine can_mutate with can_write"
        );
    }

    /// Renders `ExpenseCategoriesSettingsBody`'s header New Category button
    /// for a real `ReadOnly` fixture and asserts the `disabled` attribute
    /// actually lands in the output. The empty-state New Category button is
    /// not covered here: it only renders once the category list resource
    /// resolves to an empty page, which this harness cannot drive without a
    /// live backend, so that control stays on the source-pattern check above.
    mod expense_categories_render_tests {
        use super::super::ExpenseCategoriesSettingsBody;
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
                ExpenseCategoriesSettingsBody {}
            }
        }

        fn render(role: UserRole) -> String {
            FIXTURE_ROLE.with(|r| r.set(role));
            let mut dom = VirtualDom::new(|| rsx! { Router::<TestRoute> {} });
            dom.rebuild_in_place();
            dioxus_ssr::render(&dom)
        }

        #[test]
        fn readonly_caller_sees_new_category_disabled() {
            let out = render(UserRole::ReadOnly);
            assert!(
                out.contains("disabled=\"true\""),
                "a ReadOnly caller must see the header New Category button rendered \
                 disabled; got: {out}"
            );
        }

        #[test]
        fn write_capable_caller_sees_new_category_enabled() {
            let out = render(UserRole::Admin);
            assert!(
                !out.contains("disabled=\"true\""),
                "an Admin caller (server reachable) must not see the header New \
                 Category button disabled; got: {out}"
            );
        }
    }
}
