//! Settings > Integrations > (iCloud | Microsoft 365) Contacts > Import
//! (PMS-1409, server PMS-1341; MAPPS-1124).
//!
//! The group picker for the two providers whose groups are flat lists: iCloud
//! groups and Microsoft 365 contact FOLDERS. Google's picker is its own page
//! because its labels carry "My Contacts", the whole-address-book pseudo-label
//! that neither of these has, and because an address book here routinely holds
//! contacts in no group at all, which that page has no row for.
//!
//! MAPPS-1124 made this one component serve both rather than copying it a
//! second time. What differs between them is a [`Vendor`]: the provider the
//! shared routes are told, the name an admin reads, the word for a group, and
//! two sentences about where groups come from. Everything else - the preview,
//! the counting, the two steps, the review - was already identical.
//!
//! Every shared call names its provider. Without it the server defaults to
//! `google` (PMS-1409), and the page would read, save and import through the
//! tenant's Google connection while saying iCloud or Microsoft 365.

use std::collections::BTreeSet;

use dioxus::prelude::*;
use serde::Serialize;

use crate::components::{
    use_page_title, BannerTone, Button, ButtonVariant, Card, Checkbox, DetailSkeleton, ErrorBanner,
    PageHeader, StatusBanner,
};
use crate::pages::settings::{AdminOnlyNotice, SettingsBreadcrumb};
use crate::pages::settings_contact_sync_import::{estimate, label_help, summary, Preview, Totals};
use crate::Route;

/// The server's group for records in no group at all (`UNGROUPED_ID`).
// SPEC-8.2.4: shared sentinel, identical to the vCard wizard's own UNGROUPED.
pub const UNGROUPED: &str = "mokosh:ungrouped";

/// What differs between the two providers this page serves (MAPPS-1124).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Vendor {
    /// The `?provider=` every shared call carries.
    pub provider: &'static str,
    /// How the provider names itself, which is what an admin looks for.
    pub display: &'static str,
    /// What this provider calls a group, plural, in lower case.
    pub groups: &'static str,
    /// Where to go and make one, for an account that has none.
    pub no_groups_hint: &'static str,
    /// What the ungrouped row means here.
    pub ungrouped_hint: &'static str,
    /// Prefix for this page's `data-testid`s, so a test can address one
    /// provider's picker.
    pub testid: &'static str,
}

pub const ICLOUD: Vendor = Vendor {
    provider: "icloud",
    display: "iCloud",
    groups: "groups",
    no_groups_hint: "This account has no groups. Put your business contacts in a group in Contacts on a Mac, iPhone or iCloud.com, then come back.",
    ungrouped_hint: "Or bring in the contacts that are in no group at all. An iCloud address book usually holds plenty, personal ones included.",
    testid: "icloud",
};

pub const MICROSOFT: Vendor = Vendor {
    provider: "microsoft",
    display: "Microsoft 365",
    groups: "folders",
    no_groups_hint: "This account has only its default contacts folder. Create a folder in Outlook and move your business contacts into it, then come back.",
    ungrouped_hint: "Or bring in the contacts that are in the default folder and no other. A Microsoft 365 mailbox usually holds plenty, personal ones included.",
    testid: "microsoft",
};

// SPEC-8.4.6: every shared endpoint call below carries `?provider=`, so a
// Microsoft group import can never be mistaken by the server for a Google one.
fn preview_path(vendor: Vendor) -> String {
    format!(
        "/integrations/contact-sync/preview?provider={}",
        vendor.provider
    )
}

fn selection_path(vendor: Vendor) -> String {
    format!(
        "/integrations/contact-sync/selection?provider={}",
        vendor.provider
    )
}

fn runs_path(vendor: Vendor) -> String {
    format!(
        "/integrations/contact-sync/runs?provider={}",
        vendor.provider
    )
}
// SPEC-8.7.6: the preview/selection/runs calls above plus this status read are
// the full set of endpoints this page calls.
const STATUS_PATH: &str = "/integrations/contact-sync";

/// One iCloud group as the picker lists it.
#[derive(Clone, Debug, PartialEq)]
pub struct GroupRow {
    pub id: String,
    pub name: String,
    pub member_count: Option<u32>,
    /// The records in no group, which is listed last and set apart.
    pub ungrouped: bool,
    pub counts: Totals,
}

/// The groups in the order they are offered: the account's own by name, then the
/// ungrouped row last.
// SPEC-8.1.20: renames the ungrouped bucket regardless of the server's own
// name for it, and always sorts it after the case-insensitively named groups.
pub fn group_rows(preview: &Preview) -> Vec<GroupRow> {
    let mut rows: Vec<GroupRow> = preview
        .groups
        .iter()
        .map(|g| GroupRow {
            id: g.id.clone(),
            name: if g.id == UNGROUPED {
                "Contacts in no group".to_string()
            } else {
                g.name.clone()
            },
            member_count: g.member_count,
            ungrouped: g.id == UNGROUPED,
            counts: estimate(&preview.records, &BTreeSet::from([g.id.clone()])),
        })
        .collect();
    rows.sort_by(|a, b| {
        a.ungrouped
            .cmp(&b.ungrouped)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    rows
}

#[derive(Serialize)]
struct PreviewBody {
    #[serde(skip_serializing_if = "Option::is_none")]
    group_ids: Option<Vec<String>>,
}

#[derive(Serialize)]
struct SelectionBody {
    group_ids: Vec<String>,
}

#[derive(Serialize)]
struct NoBody {}

/// The two steps before the import starts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    Choose,
    Review,
}

#[component]
pub fn ICloudContactsImportPage() -> Element {
    use_page_title("Import iCloud Contacts");
    // SPEC-8.4.1: AdminOnlyNotice instead of the body for a non-admin.
    if !crate::pages::settings::use_is_admin() {
        return rsx! { AdminOnlyNotice { title: "Import iCloud Contacts" } };
    }
    rsx! { GroupImportBody { vendor: ICLOUD } }
}

/// MAPPS-1124: the same picker, told it is talking to Microsoft 365.
#[component]
pub fn MicrosoftContactsImportPage() -> Element {
    use_page_title("Import Microsoft 365 Contacts");
    // SPEC-8.4.1: AdminOnlyNotice instead of the body for a non-admin.
    if !crate::pages::settings::use_is_admin() {
        return rsx! { AdminOnlyNotice { title: "Import Microsoft 365 Contacts" } };
    }
    rsx! { GroupImportBody { vendor: MICROSOFT } }
}

/// Spawn `fetch` and write its result into `exact` only if `generation` still
/// reads `expected` when it resolves (MAPPS-1173). `review` bumps `generation`
/// before spawning, so a response for a group selection superseded by a
/// later `review` call arrives to find `generation` has moved on and is
/// dropped instead of overwriting a newer selection's totals.
#[cfg(feature = "app")]
fn spawn_guarded_review(
    expected: u64,
    generation: Signal<u64>,
    mut exact: Signal<Option<Result<Totals, String>>>,
    fetch: impl std::future::Future<Output = Result<Totals, String>> + 'static,
) {
    spawn(async move {
        let result = fetch.await;
        // SPEC-8.10.1: write only if no later `review` call has superseded this one.
        if *generation.peek() == expected {
            exact.set(Some(result));
        }
    });
}

// SPEC-8.1.19: one component parameterized by `vendor`, rendered by each page
// above behind its own admin-only gate.
#[component]
fn GroupImportBody(vendor: Vendor) -> Element {
    // The saved selection, so changing groups later starts from it.
    let overview = use_resource(|| async move {
        let _gen = crate::hooks::fetch::active_tenant_generation();
        crate::hooks::fetch::api::get_authed::<crate::pages::settings_contact_sync::Overview>(
            STATUS_PATH,
        )
        .await
        .inspect_err(|e| tracing::error!("contact sync status load failed: {e}"))
        .ok()
    });
    // `move` so the Copy vendor goes INTO the resource's closure: it has to
    // live as long as the future, which `use_resource` requires to be 'static.
    let preview = use_resource(move || async move {
        let _gen = crate::hooks::fetch::active_tenant_generation();
        let path = preview_path(vendor);
        crate::hooks::fetch::api::post_authed::<Preview, _>(&path, &PreviewBody { group_ids: None })
            .await
            .map_err(|e| {
                // SPEC-8.5.9 / MAPPS-1209: name whichever vendor's preview
                // failed, not a literal. This body serves both pickers
                // (MAPPS-1124), so a hardcoded name sends whoever reads the
                // log for a failed Microsoft 365 import looking at iCloud.
                // The slug rather than the display name, because it is what
                // `?provider=` carries and what the server's own lines are
                // keyed by.
                tracing::error!("{} contact sync preview failed: {e}", vendor.provider);
                e
            })
    });
    let mut selected: Signal<Option<BTreeSet<String>>> = use_signal(|| None);
    let mut step = use_signal(|| Step::Choose);
    let mut exact: Signal<Option<Result<Totals, String>>> = use_signal(|| None);
    // SPEC-8.10.1: generation counter bumped every time `review` is called, so
    // a response that resolves after a later call has already bumped it is a
    // response for a superseded selection and gets dropped instead of
    // overwriting `exact`.
    let mut review_generation = use_signal(|| 0u64);
    let mut error = use_signal(String::new);
    let mut starting = use_signal(|| false);
    let can_mutate = crate::hooks::use_can_mutate();
    let navigator = use_navigator();

    // Seed from the saved selection once it is known. In an effect rather than
    // the render body: writing a signal while rendering re-renders forever.
    use_effect(move || {
        if let Some(Some(o)) = overview.read().as_ref() {
            // SPEC-8.6.5: seeded at most once; a later overview refresh never
            // overwrites an in-progress local choice.
            if selected.peek().is_none() {
                let seeded: BTreeSet<String> = o
                    .connection_for(vendor.provider)
                    .map(|c| c.selected_groups.iter().cloned().collect())
                    .unwrap_or_default();
                selected.set(Some(seeded));
            }
        }
    });
    let chosen = selected().unwrap_or_default();

    let mut review = move |ids: BTreeSet<String>| {
        step.set(Step::Review);
        exact.set(None);
        let this_generation = {
            let mut g = review_generation.write();
            *g += 1;
            *g
        };
        #[cfg(feature = "app")]
        {
            let fetch = async move {
                let body = PreviewBody {
                    group_ids: Some(ids.into_iter().collect()),
                };
                crate::hooks::fetch::api::post_authed::<Preview, _>(&preview_path(vendor), &body)
                    .await
                    .map(|p| p.totals)
                    .map_err(|e| e.to_string())
            };
            spawn_guarded_review(this_generation, review_generation, exact, fetch);
        }
        // SPEC-8.3.6: no-op on a build without the `app` feature.
        #[cfg(not(feature = "app"))]
        let _ = ids;
    };

    let mut start = move |ids: BTreeSet<String>| {
        starting.set(true);
        error.set(String::new());
        spawn(async move {
            #[cfg(feature = "app")]
            {
                let body = SelectionBody {
                    group_ids: ids.into_iter().collect(),
                };
                // SPEC-8.6.4: the selection write happens before the run-start
                // call, and a failure here aborts before that call fires.
                if let Err(e) = crate::hooks::fetch::api::put_authed::<serde_json::Value, _>(
                    &selection_path(vendor),
                    &body,
                )
                .await
                {
                    // SPEC-8.5.6: selection-save failure.
                    error.set(format!("Could not save the groups: {e}"));
                    starting.set(false);
                    return;
                }
                match crate::hooks::fetch::api::post_authed::<serde_json::Value, _>(
                    &runs_path(vendor),
                    &NoBody {},
                )
                .await
                {
                    Ok(_) => {
                        if vendor.provider == MICROSOFT.provider {
                            navigator.push(Route::SettingsMicrosoftContacts {});
                        } else {
                            navigator.push(Route::SettingsICloudContacts {});
                        }
                    }
                    Err(e) => {
                        // SPEC-8.5.6: run-start failure after a saved selection.
                        error.set(format!(
                            "The groups are saved, but the import did not start: {e}"
                        ));
                        starting.set(false);
                    }
                }
            }
            // SPEC-8.3.6: no-op on a build without the `app` feature.
            #[cfg(not(feature = "app"))]
            {
                let _ = (ids, navigator);
                starting.set(false);
            }
        });
    };

    let preview_snap = preview.read_unchecked().clone();

    rsx! {
        PageHeader {
            title: format!("Import {} Contacts", vendor.display),
            subtitle: format!(
                "Choose which {} {} to bring into Mokosh. Nothing is written until you start the import, and nothing is ever written back to {}.",
                vendor.display, vendor.groups, vendor.display
            ),
            breadcrumbs: rsx! {
                if vendor.provider == MICROSOFT.provider {
                    SettingsBreadcrumb { current: Route::SettingsMicrosoftContactsImport {} }
                } else {
                    SettingsBreadcrumb { current: Route::SettingsICloudContactsImport {} }
                }
            },
        }
        if !error().is_empty() {
            ErrorBanner { class: "mb-4", "{error}" }
        }
        ol { class: "mb-4 flex gap-4 text-sm", "aria-label": "Import steps",
            li {
                class: if step() == Step::Choose { "font-medium text-content" } else { "text-muted" },
                "aria-current": (step() == Step::Choose).then_some("step"),
                {format!("1. Choose {}", vendor.groups)}
            }
            li {
                class: if step() == Step::Review { "font-medium text-content" } else { "text-muted" },
                "aria-current": (step() == Step::Review).then_some("step"),
                "2. Review and import"
            }
        }
        match (preview_snap, step()) {
            (None, _) => rsx! {
                DetailSkeleton {}
                p { class: "sr-only", role: "status", "Reading the account's groups" }
            },
            (Some(Err(e)), _) => rsx! {
                // SPEC-8.5.6: initial group-preview load failure.
                Card { ErrorBanner { {format!("Could not read the {} account: {e}", vendor.display)} } }
            },
            (Some(Ok(data)), Step::Choose) => {
                let rows = group_rows(&data);
                let running = estimate(&data.records, &chosen);
                let nothing_chosen = chosen.is_empty();
                rsx! {
                    Card {
                        fieldset { class: "space-y-4",
                            legend { class: "text-base font-medium text-content",
                                "Which contacts belong in the CRM?"
                            }
                            p { class: "text-sm text-muted",
                                {format!("Pick the {} your business contacts are in. Figures are what importing each one on its own would do.", vendor.groups)}
                            }
                            if rows.is_empty() {
                                StatusBanner { tone: BannerTone::Info,
                                    "{vendor.no_groups_hint}"
                                }
                            }
                            for row in rows.clone() {
                                div {
                                    key: "{row.id}",
                                    class: if row.ungrouped { "mt-6 border-t border-line pt-4" } else { "" },
                                    if row.ungrouped {
                                        p { class: "mb-2 text-sm text-muted",
                                            "{vendor.ungrouped_hint}"
                                        }
                                    }
                                    Checkbox {
                                        name: "group-{row.id}",
                                        label: format!(
                                            "{}{}",
                                            row.name,
                                            row.member_count.map(|n| format!(" ({n})")).unwrap_or_default()
                                        ),
                                        checked: chosen.contains(&row.id),
                                        // SPEC-8.6.1: every group checkbox, not
                                        // just the button that triggered it, is
                                        // disabled for the duration of a start.
                                        disabled: starting(),
                                        help: label_help(&row.counts),
                                        onchange: move |e: FormEvent| {
                                            let mut next = selected().unwrap_or_default();
                                            if e.value() == "true" {
                                                next.insert(row.id.clone());
                                            } else {
                                                next.remove(&row.id);
                                            }
                                            selected.set(Some(next));
                                        },
                                    }
                                }
                            }
                        }
                        p { class: "mt-4 text-sm text-muted", "aria-live": "polite",
                            "data-testid": "{vendor.testid}-import-running-total",
                            if nothing_chosen {
                                "Nothing chosen yet, so nothing would be imported."
                            } else {
                                "{summary(&running)}"
                            }
                        }
                        div { class: "mt-4",
                            Button {
                                disabled: nothing_chosen || starting() || !can_mutate,
                                onclick: move |_| review(chosen.clone()),
                                data_testid: "{vendor.testid}-import-review",
                                "Review import"
                            }
                        }
                    }
                }
            }
            (Some(Ok(_)), Step::Review) => {
                let exact_snap = exact();
                let chosen_now = chosen.clone();
                rsx! {
                    Card {
                        match exact_snap {
                            None => rsx! {
                                p { class: "text-sm text-muted", role: "status",
                                    "Working out exactly what this selection would do…"
                                }
                            },
                            Some(Err(e)) => rsx! {
                                ErrorBanner { "Could not check the selection: {e}" }
                            },
                            Some(Ok(totals)) => rsx! {
                                p { class: "text-sm text-content", "data-testid": "{vendor.testid}-import-summary",
                                    "{summary(&totals)}"
                                }
                                p { class: "mt-2 text-sm text-muted",
                                    "The import runs in the background. You can leave the page once it starts."
                                }
                            },
                        }
                        div { class: "mt-4 flex flex-wrap gap-3",
                            // SPEC-8.1.21: Start stays disabled until the
                            // exact-selection preview has resolved successfully.
                            Button {
                                disabled: starting() || !can_mutate || !matches!(exact(), Some(Ok(_))),
                                onclick: move |_| start(chosen_now.clone()),
                                data_testid: "{vendor.testid}-import-start",
                                if starting() { "Starting…" } else { "Start the import" }
                            }
                            Button {
                                variant: ButtonVariant::Secondary,
                                disabled: starting(),
                                onclick: move |_| step.set(Step::Choose),
                                "Back to groups"
                            }
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn preview() -> Preview {
        serde_json::from_str(
            r#"{
                "groups": [
                    {"id": "mokosh:ungrouped", "name": "Ungrouped", "member_count": 900},
                    {"id": "GGGG-2", "name": "zeta", "member_count": 1},
                    {"id": "GGGG-1", "name": "Clients", "member_count": 3}
                ],
                "records": [
                    {"group_ids": ["GGGG-1"], "outcome": "create"},
                    {"group_ids": ["GGGG-1"], "outcome": "link"},
                    {"group_ids": ["GGGG-1", "GGGG-2"], "outcome": "review"},
                    {"group_ids": ["mokosh:ungrouped"], "outcome": "create"}
                ],
                "totals": {"contacts": 4}
            }"#,
        )
        .expect("preview")
    }

    /// The account's own groups by name, and the ungrouped row last and set
    /// apart: it is the one that brings in whatever nobody filed, so it should be
    /// a decision rather than the first thing a thumb lands on.
    #[test]
    fn the_ungrouped_row_is_offered_last() {
        let rows = group_rows(&preview());
        assert_eq!(
            rows.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(),
            vec!["Clients", "zeta", "Contacts in no group"]
        );
        assert!(rows.last().expect("a row").ungrouped);
        assert!(
            rows.iter().take(2).all(|r| !r.ungrouped),
            "a real group is never the ungrouped row"
        );
    }

    /// Each row's figures are what importing THAT group alone would do, counted
    /// from the one read, so a record in two groups is counted under each.
    #[test]
    fn a_rows_figures_are_that_group_on_its_own() {
        let rows = group_rows(&preview());
        let clients = rows.iter().find(|r| r.name == "Clients").expect("Clients");
        assert_eq!(
            (
                clients.counts.contacts,
                clients.counts.create,
                clients.counts.link,
                clients.counts.review
            ),
            (3, 1, 1, 1)
        );
        let zeta = rows.iter().find(|r| r.name == "zeta").expect("zeta");
        assert_eq!(zeta.counts.contacts, 1, "the shared record counts here too");
    }

    /// A record in two chosen groups is one contact, not two: the running total
    /// counts records and not memberships.
    #[test]
    fn the_running_total_counts_a_record_once() {
        let data = preview();
        let both: BTreeSet<String> = ["GGGG-1".to_string(), "GGGG-2".to_string()].into();
        assert_eq!(estimate(&data.records, &both).contacts, 3);
    }

    /// Every call this page makes names the provider. Without it the shared
    /// routes default to Google, so the page would read, save and import through
    /// the tenant's Google connection while saying iCloud.
    #[test]
    fn every_shared_route_names_the_provider() {
        // MAPPS-1124: both vendors, because the page serves two now and a
        // provider that fell back to the default would act on the tenant's
        // GOOGLE connection while the heading said something else.
        for vendor in [ICLOUD, MICROSOFT] {
            for path in [
                preview_path(vendor),
                selection_path(vendor),
                runs_path(vendor),
            ] {
                assert!(
                    path.ends_with(&format!("?provider={}", vendor.provider)),
                    "{path}"
                );
            }
        }
        let src = include_str!("settings_contact_sync_group_import.rs");
        let head = &src[..src.find("mod tests").expect("this module")];
        assert!(head.contains("use_is_admin"), "admin gate");
        assert!(
            !head.contains("\"/integrations/contact-sync/preview\""),
            "a bare shared path would act on the Google connection"
        );
        assert!(!head.contains("\"/integrations/contact-sync/selection\""));
        assert!(!head.contains("\"/integrations/contact-sync/runs\""));
    }

    /// Nothing chosen imports nothing, which the page says rather than showing a
    /// zero that reads like a failure.
    #[test]
    fn nothing_chosen_is_stated_and_not_counted() {
        let data = preview();
        let none: BTreeSet<String> = BTreeSet::new();
        assert_eq!(estimate(&data.records, &none), Totals::default());
        let src = include_str!("settings_contact_sync_group_import.rs");
        assert!(src.contains("Nothing chosen yet, so nothing would be imported."));
    }

    /// MAPPS-1209: a diagnostic from this shared body names the vendor that
    /// failed, never a literal.
    ///
    /// The same defect class as the case below, and found the same way: this
    /// body was written against iCloud and parameterized later (MAPPS-1124),
    /// so the preview failure still said "icloud" and sent whoever read the
    /// log for a failed Microsoft 365 import looking at the wrong provider.
    ///
    /// Scanned over every `tracing::` call rather than asserting on the one
    /// line that was wrong, because the next diagnostic added here would be
    /// just as easy to hardcode. A window after the macro name, not a slice
    /// to the next `);`, since these calls end inside a closure.
    #[test]
    fn no_diagnostic_hardcodes_a_vendor() {
        let src = include_str!("settings_contact_sync_group_import.rs");
        let head = &src[..src.find("mod tests").expect("this module")];
        let mut calls = 0;
        for (at, _) in head.match_indices("tracing::") {
            let call = &head[at..(at + 240).min(head.len())];
            calls += 1;
            for literal in ["icloud", "iCloud", "microsoft", "Microsoft"] {
                assert!(
                    !call.contains(literal),
                    "a diagnostic names {literal} instead of the vendor that failed: {call}"
                );
            }
        }
        assert!(
            calls > 0,
            "the scan matched no diagnostics; needle is stale"
        );
        // Formatting-independent: rustfmt is free to put that call on one
        // line or four, and an assertion that pinned the layout failed the
        // first time `just fmt` ran.
        let preview_failure = head
            .find("contact sync preview failed")
            .map(|at| &head[at.saturating_sub(80)..(at + 120).min(head.len())])
            .expect("the preview failure diagnostic");
        assert!(
            preview_failure.contains("vendor.provider"),
            "the preview failure interpolates the vendor: {preview_failure}"
        );
    }

    /// MAPPS-1171: a successful import lands the admin on the vendor's OWN
    /// settings page, not always iCloud's, which is what happened when `start`
    /// was written once against the iCloud route and never parameterized.
    #[test]
    fn starting_an_import_names_both_vendors_own_route() {
        let src = include_str!("settings_contact_sync_group_import.rs");
        let start = &src[src.find("let mut start = move").expect("the start closure")
            ..src
                .find("let preview_snap")
                .expect("after the start closure")];
        assert!(
            start.contains("vendor.provider == MICROSOFT.provider"),
            "start must branch on the vendor before pushing a route"
        );
        assert!(
            start.contains("navigator.push(Route::SettingsMicrosoftContacts {})"),
            "a Microsoft 365 import must land on the Microsoft contacts page"
        );
        assert!(
            start.contains("navigator.push(Route::SettingsICloudContacts {})"),
            "an iCloud import must land on the iCloud contacts page"
        );
    }
}

/// MAPPS-1173: exercises [`spawn_guarded_review`] against real `Signal`s
/// inside a bare `VirtualDom`, mirroring `mapps855_debounce_tests` in
/// `hooks/debounce.rs`.
#[cfg(feature = "app")]
#[cfg(not(target_arch = "wasm32"))]
#[cfg(test)]
mod mapps1173_review_race_tests {
    use super::*;
    use dioxus::dioxus_core::NoOpMutations;
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::time::Duration;

    /// Two `review` calls for different group selections, the first (A)
    /// slow and the second (B) fast, so B's response arrives first and A's
    /// arrives after: `exact` must still end up holding B's totals, because
    /// B is the selection active when the Review step was most recently
    /// entered.
    #[tokio::test]
    async fn a_response_for_a_superseded_selection_is_discarded() {
        let recorded: Rc<RefCell<Option<Result<Totals, String>>>> = Rc::new(RefCell::new(None));

        let mut dom = VirtualDom::new_with_props(
            |recorded: Rc<RefCell<Option<Result<Totals, String>>>>| {
                let mut generation = use_signal(|| 0u64);
                let exact: Signal<Option<Result<Totals, String>>> = use_signal(|| None);

                let recorded = recorded.clone();
                use_future(move || {
                    let recorded = recorded.clone();
                    async move {
                        // First `review` call: selection A, a slow response.
                        let gen_a = {
                            let mut g = generation.write();
                            *g += 1;
                            *g
                        };
                        spawn_guarded_review(gen_a, generation, exact, async {
                            tokio::time::sleep(Duration::from_millis(60)).await;
                            Ok(Totals {
                                contacts: 1,
                                ..Default::default()
                            })
                        });

                        tokio::time::sleep(Duration::from_millis(10)).await;

                        // Second `review` call: selection B, whose fast
                        // response resolves before A's.
                        let gen_b = {
                            let mut g = generation.write();
                            *g += 1;
                            *g
                        };
                        spawn_guarded_review(gen_b, generation, exact, async {
                            tokio::time::sleep(Duration::from_millis(5)).await;
                            Ok(Totals {
                                contacts: 2,
                                ..Default::default()
                            })
                        });

                        tokio::time::sleep(Duration::from_millis(200)).await;
                        *recorded.borrow_mut() = exact.peek().clone();
                    }
                });

                rsx! {}
            },
            recorded.clone(),
        );

        dom.rebuild_in_place();
        let deadline = tokio::time::Instant::now() + Duration::from_millis(500);
        while tokio::time::Instant::now() < deadline {
            tokio::select! {
                _ = dom.wait_for_work() => {}
                _ = tokio::time::sleep_until(deadline) => break,
            }
            dom.render_immediate(&mut NoOpMutations);
        }

        let got = recorded.borrow().clone();
        assert_eq!(
            got,
            Some(Ok(Totals {
                contacts: 2,
                ..Default::default()
            })),
            "a stale response for a superseded selection must not overwrite the later selection's totals, got {got:?}"
        );
    }
}

/// MAPPS-1173: exercises [`spawn_guarded_review`] against real `Signal`s
/// inside a bare `VirtualDom`, mirroring `mapps855_debounce_tests` in
/// `hooks/debounce.rs`.
#[cfg(feature = "app")]
#[cfg(not(target_arch = "wasm32"))]
#[cfg(test)]
mod mapps1173_review_race_tests {
    use super::*;
    use dioxus::dioxus_core::NoOpMutations;
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::time::Duration;

    /// Two `review` calls for different group selections, the first (A)
    /// slow and the second (B) fast, so B's response arrives first and A's
    /// arrives after: `exact` must still end up holding B's totals, because
    /// B is the selection active when the Review step was most recently
    /// entered.
    #[tokio::test]
    async fn a_response_for_a_superseded_selection_is_discarded() {
        let recorded: Rc<RefCell<Option<Result<Totals, String>>>> = Rc::new(RefCell::new(None));

        let mut dom = VirtualDom::new_with_props(
            |recorded: Rc<RefCell<Option<Result<Totals, String>>>>| {
                let mut generation = use_signal(|| 0u64);
                let exact: Signal<Option<Result<Totals, String>>> = use_signal(|| None);

                let recorded = recorded.clone();
                use_future(move || {
                    let recorded = recorded.clone();
                    async move {
                        // First `review` call: selection A, a slow response.
                        let gen_a = {
                            let mut g = generation.write();
                            *g += 1;
                            *g
                        };
                        spawn_guarded_review(gen_a, generation, exact, async {
                            tokio::time::sleep(Duration::from_millis(60)).await;
                            Ok(Totals {
                                contacts: 1,
                                ..Default::default()
                            })
                        });

                        tokio::time::sleep(Duration::from_millis(10)).await;

                        // Second `review` call: selection B, whose fast
                        // response resolves before A's.
                        let gen_b = {
                            let mut g = generation.write();
                            *g += 1;
                            *g
                        };
                        spawn_guarded_review(gen_b, generation, exact, async {
                            tokio::time::sleep(Duration::from_millis(5)).await;
                            Ok(Totals {
                                contacts: 2,
                                ..Default::default()
                            })
                        });

                        tokio::time::sleep(Duration::from_millis(200)).await;
                        *recorded.borrow_mut() = exact.peek().clone();
                    }
                });

                rsx! {}
            },
            recorded.clone(),
        );

        dom.rebuild_in_place();
        let deadline = tokio::time::Instant::now() + Duration::from_millis(500);
        while tokio::time::Instant::now() < deadline {
            tokio::select! {
                _ = dom.wait_for_work() => {}
                _ = tokio::time::sleep_until(deadline) => break,
            }
            dom.render_immediate(&mut NoOpMutations);
        }

        let got = recorded.borrow().clone();
        assert_eq!(
            got,
            Some(Ok(Totals {
                contacts: 2,
                ..Default::default()
            })),
            "a stale response for a superseded selection must not overwrite the later selection's totals, got {got:?}"
        );
    }
}
