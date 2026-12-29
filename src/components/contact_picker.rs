//! Reusable Contact picker.
//!
//! Mirror of [`crate::components::AssetPicker`] / [`crate::components::CompanyPicker`]:
//! hits `GET /contacts/contacts?q=...&per_page=20` once the query has been
//! still for 300 ms, renders the matches in a click-to-select dropdown, and reports the
//! selected contact's UUID + full name back through callbacks.
//!
//! Used to close these relational gaps:
//!   * the company-detail "Add Contact" flow, to attach an *existing*
//!     contact to a company instead of only creating a new one, and
//!   * the New Ticket form, to associate the ticket with an existing
//!     contact.
//!
//! Optional `company_filter`: when `Some(uuid)` the search is scoped to
//! that company via the server's `company_id` query param so the New
//! Ticket form only offers contacts that belong to the selected company.

use dioxus::prelude::*;
use serde::Deserialize;

use crate::components::form::submit_on_enter;
use crate::components::{
    Button, ButtonSize, ButtonVariant, ErrorBanner, IconSize, Input, Modal, ModalSize, PlusIcon,
};
use crate::hooks::{find_match_in_rows, use_dropdown_nav, NavRows};
use crate::utils::url::urlencoding_minimal;

/// Callback payload for [`ContactPickerProps::onselect_with_company`]: the
/// picked contact's id and name plus its current company id and name, when
/// the server carried both for the row.
pub type ContactPickerCompanyHandler =
    EventHandler<(String, String, Option<uuid::Uuid>, Option<String>)>;

#[derive(Clone, Debug, Deserialize)]
struct PickerContact {
    id: uuid::Uuid,
    /// The server's `ContactResponse` carries a precomputed `full_name`;
    /// fall back to first/last when an older payload omits it.
    #[serde(default)]
    full_name: String,
    #[serde(default)]
    first_name: String,
    #[serde(default)]
    last_name: String,
    /// The contact's current primary company. The caller passes this
    /// through `onselect` so a flow like "Add Existing" can warn before
    /// moving the contact away from a different company.
    #[serde(default)]
    company_id: Option<uuid::Uuid>,
    #[serde(default)]
    company_name: Option<String>,
    #[serde(default)]
    email: Option<String>,
}

impl PickerContact {
    // SPEC-5.16.4
    fn display_name(&self) -> String {
        let name = self.full_name.trim();
        if !name.is_empty() {
            return name.to_string();
        }
        format!("{} {}", self.first_name, self.last_name)
            .trim()
            .to_string()
    }
}

#[derive(Clone, Debug, Deserialize)]
struct PickerPage {
    data: Vec<PickerContact>,
}

#[derive(Props, Clone, PartialEq)]
pub struct ContactPickerProps {
    /// Currently selected contact name (or empty if none selected).
    pub value: String,
    /// Optional currently selected id. When `Some` the picker renders
    /// as a "selected chip with a Change button" instead of the search
    /// dropdown - matches the Company/Asset picker shape.
    pub selected_id: Option<String>,
    /// Field label rendered above the input.
    #[props(default = String::from("Contact"))]
    pub label: String,
    /// Mark the underlying input required.
    #[props(default)]
    pub required: bool,
    /// When `Some`, scope the search to this company's contacts via the
    /// server's `company_id` filter.
    #[props(default)]
    pub company_filter: Option<String>,
    /// Fires once when the user picks a row. Receives `(id, name)`.
    pub onselect: EventHandler<(String, String)>,
    /// Secondary selection callback for flows that need the picked
    /// contact's current company (e.g. Add Existing's move-or-cancel
    /// prompt). Fires alongside `onselect`. `None` on both company
    /// fields means the server did not carry them for this row.
    #[props(default)]
    pub onselect_with_company: Option<ContactPickerCompanyHandler>,
    /// Fires when the user clears the selection (Change button).
    pub onclear: EventHandler<()>,
    /// Opt-in inline "+ Create new contact" affordance.
    /// Mirrors the same flag on `CompanyPicker`. When `true`, an empty
    /// or no-match dropdown shows a "+ Create" button that opens an
    /// inline modal with a minimal first / last / email form. On
    /// successful POST, the new row is auto-selected via `onselect` so
    /// the parent form lands with the newly-created contact already
    /// picked. Defaults off so parents that intentionally only attach
    /// existing contacts stay unchanged.
    #[props(default)]
    pub allow_inline_create: bool,
}

/// Subset of the server's `ContactResponse` the inline-create modal
/// reads back. We only consume `id` and the name fields to feed
/// `onselect` after a successful POST; serde drops everything else.
#[derive(Clone, Debug, Deserialize)]
struct CreatedContact {
    id: uuid::Uuid,
    #[serde(default)]
    full_name: String,
    #[serde(default)]
    first_name: String,
    #[serde(default)]
    last_name: String,
}

impl CreatedContact {
    // SPEC-5.16.14: the same name rule applies to the created contact.
    fn display_name(&self) -> String {
        let full = self.full_name.trim();
        if !full.is_empty() {
            return full.to_string();
        }
        format!("{} {}", self.first_name, self.last_name)
            .trim()
            .to_string()
    }
}

/// The company scope a parent handed the picker.
#[derive(Debug, PartialEq)]
enum CompanyFilter {
    None,
    Company(uuid::Uuid),
    /// Present, but not a UUID: neither the search nor the create can use it.
    Invalid,
}

/// What the search and the create show when the company scope is unusable.
const INVALID_COMPANY_FILTER: &str =
    "This list is scoped to a company that could not be identified. Refresh the page and try again.";

fn classify_company_filter(raw: Option<&str>) -> CompanyFilter {
    match raw.map(str::trim).filter(|c| !c.is_empty()) {
        None => CompanyFilter::None,
        Some(c) => match uuid::Uuid::parse_str(c) {
            Ok(id) => CompanyFilter::Company(id),
            Err(e) => {
                tracing::warn!("contact picker company filter {c:?} is not a uuid: {e}");
                CompanyFilter::Invalid
            }
        },
    }
}

/// Pure duplicate-match key for the `ContactPicker` create guard: match
/// a row only when BOTH its display name and its email line up with the
/// typed values. Contacts share names freely across companies, so a
/// name-only match silently reuses an unrelated row. Email is trimmed
/// and lower-cased on both sides; a row with no email cannot match.
/// SPEC-5.16.12.
fn find_contact_match_in_rows(
    full_name: &str,
    typed_email: &str,
    rows: &[PickerContact],
) -> Option<usize> {
    let typed = typed_email.trim();
    if typed.is_empty() {
        return None;
    }
    let typed = typed.to_ascii_lowercase();
    let names: Vec<String> = rows.iter().map(PickerContact::display_name).collect();
    let candidate = find_match_in_rows(full_name, &names, |n| n.as_str())?;
    let row_email = rows[candidate]
        .email
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_ascii_lowercase)?;
    (row_email == typed).then_some(candidate)
}

#[component]
pub fn ContactPicker(props: ContactPickerProps) -> Element {
    let mut query = use_signal(String::new);
    // Open / highlight state and the shared keyboard contract.
    // The field has to end up holding a contact, so Enter takes the
    // first match when the user has not arrowed onto one.
    // SPEC-5.16.6
    let mut nav = use_dropdown_nav("contact-picker").enter_takes_first_match();
    let mut editing = use_signal(|| false);
    // Inline-create modal state. Same shape as the
    // CompanyPicker's. `new_first`/`new_last` seed the form when opened
    // (we split the typed query into first/last on a single space so a
    // user who typed "Jane Doe" lands on a pre-filled form).
    let allow_inline_create = props.allow_inline_create;
    let mut show_create_modal = use_signal(|| false);
    let mut new_first = use_signal(String::new);
    let mut new_last = use_signal(String::new);
    let mut new_email = use_signal(String::new);
    let mut creating = use_signal(|| false);
    let mut create_error = use_signal(String::new);

    let company_filter = props.company_filter.clone();
    // Resolve the create scope to a Copy value out here, so the
    // create closure captures nothing but Copy state and both the Create button
    // and the modal's Enter key can hold one. A filter that is not a UUID says
    // so rather than silently creating an unattached contact.
    // SPEC-5.16.13
    //
    // Only the log said so. The search still sent the bad id and
    // the create dropped it, making an unattached contact with nothing on
    // screen. Now both fail visibly: the search shows its failure banner and
    // the create refuses with an error in the dialog.
    let company_filter_state = classify_company_filter(props.company_filter.as_deref());
    let company_uuid_for_create = match &company_filter_state {
        CompanyFilter::Company(id) => Some(*id),
        _ => None,
    };
    let company_filter_invalid = matches!(company_filter_state, CompanyFilter::Invalid);
    // Read the query signal INSIDE the use_resource closure so Dioxus
    // subscribes the resource to it and re-fetches on every keystroke
    // (same pattern as the Company/Asset pickers).
    let query_text = query.read().trim().to_string();
    // Debounce the resource's dependency so a burst of keystrokes
    // fires one request per pause in typing rather than one per keystroke.
    // SPEC-5.16.2
    let query_debounced = crate::hooks::use_debounced_signal(query, 300);
    let results = use_resource(move || {
        let company_filter = company_filter.clone();
        async move {
            let _gen = crate::hooks::fetch::active_tenant_generation();
            let _gen_c = crate::hooks::fetch::active_contacts_generation();
            let q = query_debounced.read().trim().to_string();
            // Require at least one typed character before firing, so a
            // user who tabs into the picker and tabs back out does not
            // trigger a cross-company list of every contact in the
            // tenant on first focus.
            if q.is_empty() {
                return Ok(Vec::new());
            }
            // SPEC-5.16.1
            let mut path = format!(
                "/contacts/contacts?per_page=20&q={}",
                urlencoding_minimal(&q)
            );
            match classify_company_filter(company_filter.as_deref()) {
                CompanyFilter::Company(cid) => {
                    path.push_str(&format!("&company_id={cid}"));
                }
                CompanyFilter::Invalid => {
                    return Err(INVALID_COMPANY_FILTER.to_string());
                }
                CompanyFilter::None => {}
            }
            // Keep the failure. `.ok()` here made a failed search
            // indistinguishable from "still loading", so the panel sat on
            // "Searching…" forever with nothing logged.
            crate::hooks::fetch::api::get_authed::<PickerPage>(&path)
                .await
                .map(|p| p.data)
                // SPEC-5.16.3
                .inspect_err(|e| tracing::warn!("contact search failed: {e}"))
        }
    });

    // Chip view: parent supplied a selected_id and the user is not in
    // inline-edit mode. Change swaps to search mode locally without a
    // server round trip.
    if let Some(_id) = &props.selected_id {
        // SPEC-5.16.7
        if !editing() {
            let name = props.value.clone();
            let onclear = props.onclear;
            // Drop the raw UUID secondary line. See the
            // CompanyPicker fix in the same change for context.
            return rsx! {
                div { class: "space-y-1",
                    label { class: "block text-sm font-medium text-content",
                        "{props.label}"
                        if props.required {
                            span { class: "text-red-500 dark:text-red-400 ml-0.5", "*" }
                        }
                    }
                    div {
                        class: "flex items-center justify-between border border-line rounded-md px-3 py-2 bg-app",
                        div { class: "min-w-0",
                            p { class: "text-sm font-medium text-content truncate", "{name}" }
                        }
                        // The AssetPicker contract. Change only swaps to search mode
                        // locally; it used to fire `onclear` too, and the
                        // ticket-detail editor's `onclear` PUTs the contact
                        // away, so merely opening the search detached it.
                        // Removing the association is its own Unassign.
                        div { class: "flex items-center gap-1 shrink-0 ml-2",
                            Button {
                                variant: ButtonVariant::Link,
                                size: ButtonSize::Small,
                                onclick: move |_| {
                                    query.set(String::new());
                                    editing.set(true);
                                    nav.open();
                                },
                                "Change"
                            }
                            button {
                                r#type: "button",
                                class: "text-xs text-muted hover:text-red-600 dark:hover:text-red-400 px-2 py-1",
                                onclick: move |_| {
                                    onclear.call(());
                                    query.set(String::new());
                                },
                                "Unassign"
                            }
                        }
                    }
                }
            };
        }
    }

    let snap = results.read_unchecked();
    let onselect = props.onselect;
    // The navigable rows. The inline create action is the last
    // one, so Down reaches it, and it only counts while a result list is
    // actually rendered (not under "Searching…" or the failure banner).
    let rows: Vec<PickerContact> = match &*snap {
        Some(Ok(rows)) => rows.clone(),
        _ => Vec::new(),
    };
    let loaded = matches!(&*snap, Some(Ok(_)));
    // The debounce has not caught up to the latest keystroke: `rows` is
    // still the OLD query's result set. Offering the create row here would
    // let a fast typist hit Create on a row that is about to be replaced by
    // a real match the server just hasn't answered yet, so the create
    // action stays hidden until the row set matches what was typed.
    let stale = query_text != query_debounced.read().trim();
    // With nothing matching the typed text, the create action is
    // row 0, which is what makes Enter on a no-match query start a new contact.
    // SPEC-5.16.8
    let list = NavRows::new(rows.len(), allow_inline_create && loaded && !stale);
    let rows_for_keys = rows.clone();
    let query_for_keys = query_text.clone();
    // The click path at the row's `onclick` calls `onselect_with_company`
    // alongside `onselect` so flows like Add Existing can prompt before
    // silently re-pointing a contact at a different company. The
    // keyboard commit path (Enter / Tab, through `nav.keydown`) used to
    // skip that callback and produced a silent PUT. Clone the handler
    // here so the inner `move` closure can mirror the click behaviour.
    // SPEC-5.16.5, SPEC-5.16.6: both commit paths share the same signal set.
    let onselect_with_company = props.onselect_with_company.clone();
    rsx! {
        div { class: "relative space-y-1",
            // Combobox seam. The handlers live on this wrapper
            // rather than on the shared `Input`, where keydown
            // from the focused input bubbles up to them.
            div {
                role: "combobox",
                aria_expanded: nav.expanded(),
                aria_controls: nav.panel_id(),
                aria_activedescendant: nav.active_descendant(),
                onfocusin: move |_| nav.open(),
                onclick: move |_| nav.open(),
                onkeydown: move |e: KeyboardEvent| {
                    let rows = rows_for_keys.clone();
                    let seed = query_for_keys.clone();
                    let onselect_with_company = onselect_with_company.clone();
                    nav.keydown(&e, list.len, move |index| {
                        match rows.get(index) {
                            // SPEC-5.16.5
                            Some(row) => {
                                let name = row.display_name();
                                let id_str = row.id.to_string();
                                onselect.call((id_str.clone(), name.clone()));
                                if let Some(cb) = onselect_with_company.as_ref() {
                                    cb.call((
                                        id_str,
                                        name.clone(),
                                        row.company_id,
                                        row.company_name.clone(),
                                    ));
                                }
                                editing.set(false);
                                query.set(name);
                            }
                            // Past the last result row: the inline create action.
                            // SPEC-5.16.9
                            None => {
                                seed_create_form(&seed, &mut new_first, &mut new_last);
                                new_email.set(String::new());
                                create_error.set(String::new());
                                show_create_modal.set(true);
                            }
                        }
                    });
                },
                Input {
                    // SPEC-5.16.6
                    name: "contact_search",
                    label: props.label,
                    placeholder: "Search contacts…",
                    required: props.required,
                    value: query.read().clone(),
                    oninput: move |e: FormEvent| {
                        query.set(e.value());
                        nav.open_fresh();
                    },
                }
            }
            if nav.is_open() {
                // Transparent full-viewport backdrop dismisses the
                // dropdown on click-outside; sits below it (z-10 vs z-20)
                // so the rows stay clickable.
                div {
                    class: "fixed inset-0 z-10",
                    onclick: move |_| {
                        nav.close();
                        editing.set(false);
                    },
                }
                div {
                    id: nav.panel_id(),
                    role: "listbox",
                    class: "dropdown-panel absolute z-20 left-0 right-0 mt-1 max-h-72 overflow-y-auto",
                    match &*snap {
                        None => rsx! {
                            div { class: "px-3 py-2 text-sm text-muted", "Searching…" }
                        },
                        // A failed search is its own state, distinct
                        // from "Searching…" and "No matches."
                        // It takes the shared banner (paired hues,
                        // role="alert"); `m-1` keeps its border off the
                        // dropdown's own edge.
                        // SPEC-5.16.3
                        Some(Err(_)) => rsx! {
                            ErrorBanner { class: "m-1", "Could not search. Try again." }
                        },
                        Some(Ok(_)) => rsx! {
                            if rows.is_empty() {
                                div { class: "px-3 py-2 text-sm text-muted",
                                    if query_text.is_empty() {
                                        // Empty-query state: the resource short-circuits before
                                        // the fetch, so the panel now prompts the user rather
                                        // than showing a pre-loaded, often cross-company list.
                                        if matches!(company_filter_state, CompanyFilter::Company(_)) {
                                            "Type to search this company's contacts."
                                        } else {
                                            "Type to search contacts."
                                        }
                                    } else {
                                        "No matches."
                                    }
                                }
                            } else {
                                // `role="none"` so the rows stay the
                                // listbox panel's own options.
                                ul { class: "py-1", role: "none",
                                    for (index , row) in rows.iter().enumerate() {
                                        {
                                            let id_str = row.id.to_string();
                                            let key = id_str.clone();
                                            let name = row.display_name();
                                            // SPEC-5.16.4
                                            let company = row
                                                .company_name
                                                .clone()
                                                .filter(|s| !s.trim().is_empty());
                                            let row_company_id = row.company_id;
                                            let row_company_name = company.clone();
                                            let email = row
                                                .email
                                                .clone()
                                                .filter(|s| !s.trim().is_empty());
                                            let id_for_click = id_str.clone();
                                            let name_for_click = name.clone();
                                            rsx! {
                                                li {
                                                    key: "{key}",
                                                    id: nav.row_id(index),
                                                    role: "option",
                                                    aria_selected: nav.row_selected(index),
                                                    button {
                                                        r#type: "button",
                                                        // Out of the tab order, so Tab
                                                        // commits and moves to the next field
                                                        // instead of walking into the list.
                                                        tabindex: "-1",
                                                        class: nav.row_class(index, "w-full text-left px-3 py-2 text-sm hover:bg-surface-2"),
                                                        onclick: move |_| {
                                                            onselect.call((id_for_click.clone(), name_for_click.clone()));
                                                            if let Some(cb) = props.onselect_with_company.as_ref() {
                                                                cb.call((
                                                                    id_for_click.clone(),
                                                                    name_for_click.clone(),
                                                                    row_company_id,
                                                                    row_company_name.clone(),
                                                                ));
                                                            }
                                                            nav.close();
                                                            editing.set(false);
                                                            query.set(name_for_click.clone());
                                                        },
                                                        span { class: "font-medium", "{name}" }
                                                        if let Some(c) = company {
                                                            span { class: "ml-2 text-xs text-muted", "{c}" }
                                                        }
                                                        if let Some(e) = email {
                                                            span { class: "ml-2 text-xs text-subtle", "{e}" }
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                            // Inline create affordance. Opt-in per
                            // parent so contact-picker call sites that should
                            // only attach existing contacts stay unchanged. It
                            // sits below the matches so a user searching for a
                            // similar-name contact who is not actually in the
                            // list can still create one without leaving the form.
                            // Visually distinct Create band (gap + top
                            // border + muted background + leading icon) so a
                            // fat-finger click on the bottom match can't bleed
                            // into Create.
                            // It is the last navigable row, reachable
                            // by Down and committed by Enter / Tab.
                            // SPEC-5.16.8
                            if let Some(index) = list.create_index {
                                {
                                    let query_for_seed = query_text.clone();
                                    rsx! {
                                        div { class: "mt-1 border-t border-line",
                                            button {
                                                r#type: "button",
                                                tabindex: "-1",
                                                id: nav.row_id(index),
                                                role: "option",
                                                aria_selected: nav.row_selected(index),
                                                class: nav.row_class(index, "flex w-full items-center gap-1.5 text-left px-3 py-2 text-sm bg-surface-2/50 text-accent hover:bg-accent-50 dark:hover:bg-accent-900/30"),
                                                onclick: move |_| {
                                                    seed_create_form(&query_for_seed, &mut new_first, &mut new_last);
                                                    new_email.set(String::new());
                                                    create_error.set(String::new());
                                                    nav.close();
                                                    show_create_modal.set(true);
                                                },
                                                PlusIcon { size: IconSize::Small }
                                                if query_text.is_empty() {
                                                    "Create new contact"
                                                } else {
                                                    {
                                                        let q = query_text.clone();
                                                        rsx! { "Create \"{q}\"" }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        },
                    }
                }
            }
            // Inline New Contact modal. Renders unconditionally
            // (Modal's `open=false` returns rsx!{} anyway) so the parent
            // doesn't need its own modal plumbing.
            if allow_inline_create {
                {
                    let mut results_resource = results;
                    // Takes `()` rather than the click event, so the
                    // Create button and the modal's Enter key run the same
                    // action. Every capture is Copy, so both handlers get one.
                    let mut on_create = move |_: ()| {
                        let first = new_first.read().trim().to_string();
                        let last = new_last.read().trim().to_string();
                        // SPEC-5.16.11
                        if first.is_empty() || last.is_empty() {
                            create_error.set("First and last name are required.".to_string());
                            return;
                        }
                        if creating() {
                            return;
                        }
                        // Never create an unattached contact
                        // because the scope the parent passed was unusable.
                        if company_filter_invalid {
                            create_error.set(INVALID_COMPANY_FILTER.to_string());
                            return;
                        }
                        // Duplicate-save guard: the typed first + last name
                        // may already exactly match (modulo case, punctuation
                        // and whitespace) a contact the search already
                        // loaded, so hand that one back through `onselect`
                        // instead of POSTing a second row with the same name.
                        // Contacts, unlike companies, are not tenant-unique
                        // by name: two "Jane Doe" rows can exist at
                        // different companies with different emails. Fold
                        // the typed email into the match key (mirroring
                        // `DuplicateCandidate::duplicate_key` on the full
                        // ContactForm) so a name-only coincidence no longer
                        // silently reuses an unrelated row. An empty typed
                        // email, or no company filter (the Tickets form
                        // starts here before the technician picks a
                        // Company), falls through to a normal create.
                        // SPEC-5.16.12: name alone cannot disambiguate.
                        let email_v = new_email.read().trim().to_string();
                        let can_silent_select =
                            !email_v.is_empty() && company_uuid_for_create.is_some();
                        if can_silent_select {
                            if let Some(Ok(current_rows)) = &*results_resource.read_unchecked() {
                                let full_name = format!("{first} {last}");
                                if let Some(index) =
                                    find_contact_match_in_rows(&full_name, &email_v, current_rows)
                                {
                                    let row = &current_rows[index];
                                    let name = row.display_name();
                                    onselect.call((row.id.to_string(), name.clone()));
                                    editing.set(false);
                                    query.set(name);
                                    new_first.set(String::new());
                                    new_last.set(String::new());
                                    new_email.set(String::new());
                                    create_error.set(String::new());
                                    show_create_modal.set(false);
                                    return;
                                }
                            }
                        }
                        creating.set(true);
                        create_error.set(String::new());
                        let cid = company_uuid_for_create;
                        spawn(async move {
                            #[cfg(feature = "app")]
                            {
                                // SPEC-5.16.12
                                let mut body = serde_json::Map::new();
                                body.insert("first_name".into(), serde_json::json!(first));
                                body.insert("last_name".into(), serde_json::json!(last));
                                if !email_v.is_empty() {
                                    body.insert("email".into(), serde_json::json!(email_v));
                                }
                                // Inherit the picker's company scope when the
                                // parent passed one (e.g. the New Ticket form
                                // scopes contacts to the picked company), so
                                // the new contact lands attached to that
                                // company without an extra step.
                                if let Some(uuid) = cid {
                                    body.insert("company_id".into(), serde_json::json!(uuid));
                                }
                                let body = serde_json::Value::Object(body);
                                match crate::hooks::fetch::api::post_authed::<CreatedContact, _>(
                                    "/contacts/contacts",
                                    &body,
                                )
                                .await
                                {
                                    Ok(created) => {
                                        let id_str = created.id.to_string();
                                        let name = created.display_name();
                                        results_resource.restart();
                                        onselect.call((id_str, name.clone()));
                                        query.set(name);
                                        new_first.set(String::new());
                                        new_last.set(String::new());
                                        new_email.set(String::new());
                                        show_create_modal.set(false);
                                    }
                                    // SPEC-5.16.14
                                    Err(err) => {
                                        // Logged as well as shown.
                                        tracing::warn!("contact picker could not create {first:?} {last:?}: {err}");
                                        create_error.set(format!(
                                            "Could not create contact: {err}"
                                        ));
                                    }
                                }
                            }
                            creating.set(false);
                        });
                    };
                    rsx! {
                        Modal {
                            open: show_create_modal(),
                            // SPEC-5.16.10
                            title: "Create new contact".to_string(),
                            size: ModalSize::Medium,
                            onclose: move |_| {
                                if !creating() {
                                    show_create_modal.set(false);
                                }
                            },
                            footer: rsx! {
                                Button {
                                    variant: ButtonVariant::Secondary,
                                    onclick: move |_| {
                                        if !creating() {
                                            show_create_modal.set(false);
                                        }
                                    },
                                    "Cancel"
                                }
                                Button {
                                    variant: ButtonVariant::Primary,
                                    loading: creating(),
                                    onclick: move |_| on_create(()),
                                    "Create"
                                }
                            },
                            div {
                                class: "space-y-3",
                                // Enter from any field in the modal
                                // creates, so the name typed into the picker is
                                // committed without tabbing to the button.
                                // SPEC-5.16.15
                                onkeydown: submit_on_enter(move || on_create(())),
                                if !create_error.read().is_empty() {
                                    p { class: "text-sm text-red-600 dark:text-red-400",
                                        "{create_error}"
                                    }
                                }
                                div { class: "grid grid-cols-1 gap-3 sm:grid-cols-2",
                                    Input {
                                        name: "new_contact_first",
                                        label: "First name",
                                        required: true,
                                        // The modal opens with this
                                        // already prefilled from the typed
                                        // query, so it is where the caret
                                        // belongs.
                                        autofocus: true,
                                        value: new_first.read().clone(),
                                        oninput: move |e: FormEvent| new_first.set(e.value()),
                                    }
                                    Input {
                                        name: "new_contact_last",
                                        label: "Last name",
                                        required: true,
                                        value: new_last.read().clone(),
                                        oninput: move |e: FormEvent| new_last.set(e.value()),
                                    }
                                }
                                Input {
                                    name: "new_contact_email",
                                    label: "Email (optional)",
                                    r#type: "email".to_string(),
                                    value: new_email.read().clone(),
                                    oninput: move |e: FormEvent| new_email.set(e.value()),
                                }
                                p { class: "text-xs text-muted",
                                    "Creates the contact with the default contact type. Edit phone, mobile, title, and other fields from the contact detail page."
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

/// Split a typed search query into first / last name guesses so the
/// inline-create modal opens with a pre-filled form when the user
/// invokes it after typing.
// SPEC-5.16.9
fn seed_create_form(query: &str, first: &mut Signal<String>, last: &mut Signal<String>) {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        first.set(String::new());
        last.set(String::new());
        return;
    }
    if let Some((f, l)) = trimmed.split_once(char::is_whitespace) {
        first.set(f.trim().to_string());
        last.set(l.trim().to_string());
    } else {
        first.set(trimmed.to_string());
        last.set(String::new());
    }
}

#[cfg(test)]
mod tests {
    /// This file up to the test module, so a needle below cannot match itself.
    fn component_source() -> &'static str {
        include_str!("contact_picker.rs")
            .split("#[cfg(test)]")
            .next()
            .unwrap()
    }

    /// Enter in the create modal runs the SAME action as the Create
    /// button, so the name typed into the picker is committed without tab
    /// counting. What the handler does with the key is covered by
    /// `submit_on_enter` in `form.rs`; what is decided here is that both
    /// controls call one `on_create`, and that the handler sits on the modal
    /// body rather than on a single field, so Enter commits from the first,
    /// last or email field alike. The modal only exists inside a mounted
    /// picker with a live search resource, which the host test harness cannot
    /// render, so the wiring is asserted where it is written.
    #[test]
    fn the_create_button_and_enter_run_one_create_action() {
        let src = component_source();
        assert_eq!(
            src.matches("on_create(())").count(),
            2,
            "exactly two callers: the Create button and the modal's Enter key"
        );
        assert!(
            src.contains("onclick: move |_| on_create(()),"),
            "the Create button runs it"
        );
        assert!(
            src.contains("onkeydown: submit_on_enter(move || on_create(())),"),
            "and so does Enter, through the shared handler"
        );

        let body = src
            .find(r#"class: "space-y-3","#)
            .expect("the modal body is the `space-y-3` div");
        let keydown = src
            .find("onkeydown: submit_on_enter")
            .expect("the Enter handler is wired");
        let email = src
            .find(r#"name: "new_contact_email","#)
            .expect("the modal's last field");
        assert!(
            body < keydown && keydown < email,
            "the handler belongs to the modal BODY, so Enter commits from any \
             field in it, not only the one it was attached to"
        );
    }

    /// Both commit paths call `onselect_with_company` so the keyboard
    /// commit (Enter / Tab, SPEC-5.16.6) raises the same move-vs-cancel
    /// prompt the mouse path does. A single-site wiring would re-point
    /// an existing contact to a different company with no warning
    /// (regression: contact_picker Enter commit skips the move prompt).
    #[test]
    fn both_commit_paths_call_onselect_with_company() {
        let src = component_source();
        let calls = src.matches("onselect_with_company").count();
        // One in `pub struct ContactPickerProps`, one in the pub-type
        // doc comment, one in the click handler, one in the local
        // clone for the keydown closure, one inside the keydown
        // closure's `let onselect_with_company = ... .clone()`, and one
        // inside the inner `if let Some(cb)` branch. Reducing the keydown
        // branch back to a single callback (the regression this guards)
        // drops two references at once.
        assert!(
            calls >= 5,
            "onselect_with_company must be referenced from both the click \
             and keydown commit paths, got {calls}"
        );
        let keydown_block_start = src
            .find("onkeydown: move |e: KeyboardEvent|")
            .expect("the keydown handler is defined");
        let keydown_block_end = keydown_block_start
            + src[keydown_block_start..]
                .find("onfocusin: move")
                .or_else(|| src[keydown_block_start..].find("onclear"))
                .unwrap_or(src.len() - keydown_block_start);
        let keydown_block = &src[keydown_block_start..keydown_block_end];
        assert!(
            keydown_block.contains("onselect_with_company"),
            "the keyboard commit path must raise the same move prompt the mouse path does"
        );
    }

    /// And the field the modal opens on is the first prefilled one, so the
    /// caret lands on the name rather than on the dialog panel.
    #[test]
    fn the_prefilled_first_name_field_is_the_one_that_takes_focus() {
        let src = component_source();
        assert_eq!(
            src.matches("autofocus: true,").count(),
            1,
            "one field takes focus, and it is the prefilled first name"
        );
        let field = src
            .find(r#"name: "new_contact_first","#)
            .expect("the modal's first field");
        let focus = src.find("autofocus: true,").expect("it autofocuses");
        let next = src
            .find(r#"value: new_first.read().clone(),"#)
            .expect("the field binds the seeded name");
        assert!(
            field < focus && focus < next,
            "the autofocus belongs to new_contact_first"
        );
    }
}

/// A bad company scope fails visibly, Change leaves the
/// association alone, and a failed create is logged.
#[cfg(test)]
mod company_scope_tests {
    use super::{classify_company_filter, CompanyFilter};

    #[test]
    fn the_company_scope_is_none_a_company_or_invalid() {
        assert_eq!(classify_company_filter(None), CompanyFilter::None);
        assert_eq!(classify_company_filter(Some("  ")), CompanyFilter::None);
        let id = uuid::Uuid::from_u128(9);
        assert_eq!(
            classify_company_filter(Some(&id.to_string())),
            CompanyFilter::Company(id)
        );
        assert_eq!(
            classify_company_filter(Some("acme")),
            CompanyFilter::Invalid
        );
    }

    fn code() -> String {
        let src = include_str!("contact_picker.rs");
        src[..src.find("mod company_scope_tests").unwrap()]
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    }

    #[test]
    fn an_invalid_scope_neither_searches_unscoped_nor_creates_unattached() {
        let code = code();
        assert!(code.contains(
            "CompanyFilter::Invalid => { return Err(INVALID_COMPANY_FILTER.to_string()); }"
        ));
        assert!(code.contains("if company_filter_invalid { create_error.set(INVALID_COMPANY_FILTER.to_string()); return; }"));
    }

    #[test]
    fn change_does_not_clear_and_unassign_does() {
        let code = code();
        let change = code.find("\"Change\"").expect("Change");
        let before = &code[..change];
        let change_click = before.rfind("onclick:").expect("its handler");
        assert!(
            !before[change_click..].contains("onclear.call"),
            "Change must not fire onclear"
        );
        let unassign = code.find("\"Unassign\"").expect("Unassign");
        assert!(code[change..unassign].contains("onclear.call(());"));
    }

    #[test]
    fn a_failed_create_is_logged() {
        assert!(code().contains("contact picker could not create {first:?} {last:?}: {err}"));
    }
}

/// The create row disappears while the debounce has not caught up, and
/// `on_create` checks for an existing exact match before POSTing.
#[cfg(test)]
mod duplicate_save_guard_tests {
    fn code() -> String {
        include_str!("contact_picker.rs")
            .split("#[cfg(test)]")
            .next()
            .unwrap()
            .to_string()
    }

    #[test]
    fn the_create_row_is_gated_off_while_the_query_is_stale() {
        let code = code();
        assert!(
            code.contains("NavRows::new(rows.len(), allow_inline_create && loaded && !stale)"),
            "create_index must be None whenever the debounced query has not \
             caught up to what was typed"
        );
    }

    #[test]
    fn on_create_checks_for_an_existing_match_before_posting() {
        let code = code();
        let guard = code
            .find("find_contact_match_in_rows(&full_name, &email_v, current_rows)")
            .expect("on_create calls the name+email dup guard");
        let creating = code
            .find("creating.set(true);")
            .expect("on_create flips creating before the POST");
        assert!(
            guard < creating,
            "the duplicate check must run before the POST is issued"
        );
    }

    /// The silent-select branch is gated on BOTH a typed email and a
    /// chosen company scope: name is not enough to disambiguate, and a
    /// New Ticket form starting with no company picked has no scope to
    /// trust the match against either.
    /// SPEC-5.16.12.
    #[test]
    fn on_create_gates_silent_select_on_email_and_company_scope() {
        let code = code();
        let gate = code
            .find("let can_silent_select =")
            .expect("on_create derives a silent-select gate");
        let email_check = code[gate..]
            .find("!email_v.is_empty()")
            .expect("gate reads the typed email");
        let company_check = code[gate..]
            .find("company_uuid_for_create.is_some()")
            .expect("gate reads the picker's company scope");
        let branch = code[gate..]
            .find("if can_silent_select {")
            .expect("gate drives a conditional silent-select branch");
        assert!(
            email_check < branch && company_check < branch,
            "the gate is read before the silent-select branch runs"
        );
    }

    use super::{find_contact_match_in_rows, PickerContact};

    fn make_row(id: u128, first: &str, last: &str, email: Option<&str>) -> PickerContact {
        PickerContact {
            id: uuid::Uuid::from_u128(id),
            full_name: format!("{first} {last}"),
            first_name: first.to_string(),
            last_name: last.to_string(),
            company_id: None,
            company_name: None,
            email: email.map(str::to_string),
        }
    }

    /// Two "Jane Doe" rows live at different companies with different
    /// emails. The technician types a third email that matches neither
    /// of them. `find_contact_match_in_rows` MUST return None so
    /// `on_create` falls through to a POST, not a silent select on the
    /// wrong party.
    #[test]
    fn same_name_different_emails_do_not_silently_select() {
        let rows = vec![
            make_row(1, "Jane", "Doe", Some("jane@acme.example")),
            make_row(2, "Jane", "Doe", Some("jane.doe@globex.example")),
        ];
        assert_eq!(
            find_contact_match_in_rows("Jane Doe", "jane@new.example", &rows),
            None
        );
    }

    /// An exact name + email match reuses the row. The server unique
    /// constraint on (company_id, email) already keeps a tenant from
    /// growing two copies of a real contact, so a silent select here
    /// mirrors the authoritative key.
    #[test]
    fn same_name_and_email_select_the_row() {
        let rows = vec![
            make_row(1, "Jane", "Doe", Some("jane@acme.example")),
            make_row(2, "Jane", "Doe", Some("jane.doe@globex.example")),
        ];
        assert_eq!(
            find_contact_match_in_rows("Jane Doe", "JANE@acme.example", &rows),
            Some(0)
        );
    }

    /// An empty typed email cannot disambiguate, so no row matches.
    #[test]
    fn an_empty_typed_email_never_matches() {
        let rows = vec![make_row(1, "Jane", "Doe", Some("jane@acme.example"))];
        assert_eq!(find_contact_match_in_rows("Jane Doe", "", &rows), None);
        assert_eq!(find_contact_match_in_rows("Jane Doe", "   ", &rows), None);
    }

    /// A row with no email on file cannot be the one silently selected
    /// either, because the key cannot be compared.
    #[test]
    fn a_row_with_no_email_cannot_be_silently_selected() {
        let rows = vec![make_row(1, "Jane", "Doe", None)];
        assert_eq!(
            find_contact_match_in_rows("Jane Doe", "jane@acme.example", &rows),
            None
        );
    }
}
