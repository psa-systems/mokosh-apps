//! Quote pages, wired to the mokosh-server `/quotes` endpoints.
//! Patterns (resource +
//! `active_tenant_generation`, loading / empty / error states,
//! `serde`-typed request bodies, the minimal query-string encoder)
//! mirror `src/pages/contracts.rs`.
//!
//! SPEC-13.2.5: every status-gated affordance in this file derives from
//! `crate::modules::quotes::status`, never a locally re-derived rule.
//!
//! Two server rules shape the whole UI, and both are mirrored in
//! `modules::quotes::status` rather than re-derived here:
//!
//!   * **Totals are server-computed** from the line items. The editor
//!     shows a running total as a preview only; whatever comes back from
//!     the save is what is displayed afterwards.
//!   * **A quote freezes as it advances.** Content is editable only in
//!     `draft` / `rejected`, and each action is offered only in the state
//!     the server accepts it in, so the UI never presents a control that
//!     would come back 409.
//!
//! Finance-gated to match the server's `RequireBilling` + `RequireFinance`
//! pair, the same gate `contracts` and `billing` use.
//!
//! SPEC-13.7.6: calls `GET /quotes`, `GET /quotes/{id}`, `POST /quotes`,
//! `PUT /quotes/{id}`, `DELETE /quotes/{id}`, `POST /quotes/{id}/accept`,
//! `POST /quotes/{id}/decline`, `POST /quotes/{id}/send`,
//! `POST /quotes/{id}/convert`, `GET /quotes/{id}/delivery-options`,
//! `GET /quotes/{id}/pdf` and `GET /contacts/companies`.

use dioxus::prelude::*;
use rust_decimal::Decimal;
use serde::Deserialize;
use uuid::Uuid;

use crate::components::{
    use_page_title, Badge, BadgeVariant, Button, ButtonSize, ButtonVariant, Card, ConfirmDialog, DataTable,
    ErrorBanner, IconSize, Input, LinkButton, MailIcon, Modal, ModalSize, PageHeader, PlusIcon,
    SearchInput, Select, SelectOption, Table, TableBody, TableCell, TableEmpty, TableHead,
    TableHeader, TableLoading, TableRow, Textarea,
};
use crate::hooks::use_can_mutate;
use crate::modules::quotes::{
    status, ConvertQuoteRequest, CreateQuoteRequest, QuoteLineRequest, QuoteResponse,
    UpdateQuoteRequest,
};
use crate::utils::money::format_money;
use crate::utils::sort_keys::COMPANIES_BY_NAME_SORT;
use crate::utils::url::urlencoding_minimal;
use crate::utils::validation::Rule;
use crate::utils::{FormGuard, Paginated};
use crate::Route;

const PER_PAGE: usize = 25;

/// True when the signed-in user holds a finance role, matching the
/// server's `RequireFinance` guard on every quote route. Mirrors the
/// identical helper in `contracts.rs`.
fn use_can_manage_billing() -> bool {
    let auth = crate::hooks::use_auth();
    let state = auth.read();
    state
        .user
        .as_ref()
        .map(|u| u.role.can_manage_billing())
        .unwrap_or(false)
}

// SPEC-13.2.5: the quote-status vocabulary's badge variants.
/// Colour for a status tag. The split is deliberate: internal workflow
/// states are neutral/blue, the client's own decisions are green / red,
/// and `converted` is purple because it is the end of the quote's life
/// rather than another pending step.
fn quote_status_variant(status: &str) -> BadgeVariant {
    match status {
        "draft" => BadgeVariant::Gray,
        "submitted" => BadgeVariant::Yellow,
        "approved" => BadgeVariant::Blue,
        "rejected" => BadgeVariant::Red,
        "sent" => BadgeVariant::Orange,
        "accepted" => BadgeVariant::Green,
        "declined" => BadgeVariant::Red,
        "expired" => BadgeVariant::Gray,
        "converted" => BadgeVariant::Purple,
        "cancelled" => BadgeVariant::Gray,
        _ => BadgeVariant::Gray,
    }
}

/// One-line explanation of what a status means, shown on the detail page.
/// `approved` and `accepted` are a word apart but mean completely
/// different things (we cleared it to go out vs the customer signed), so
/// the UI says which is which rather than relying on the label alone.
fn status_explainer(status: &str) -> &'static str {
    match status {
        "draft" => "Still being worked up. Editable.",
        "submitted" => "Waiting on internal approval. Content is locked.",
        "approved" => "Cleared internally. Not yet sent to your customer.",
        "rejected" => "Turned down internally. Editable again.",
        "sent" => "With the client, awaiting their decision.",
        "accepted" => "Your customer signed off. Ready to convert to a project.",
        "declined" => "The client turned it down.",
        "expired" => "Passed its valid-until date without a decision.",
        "converted" => "Became a project.",
        "cancelled" => "Withdrawn.",
        _ => "",
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
struct CompanyOption {
    id: Uuid,
    #[serde(default)]
    name: String,
}

// SPEC-13.4.2: the body text a non-contact session lacking billing
// access or `quotes:read` sees.
/// The finance gate, rendered as the same `PermissionRequired` empty
/// state every other billing surface uses. The server's quote routes are
/// `RequireBilling` + `RequireFinance`, so without this a non-finance
/// role sees a generic "could not load" banner for what is actually a
/// permanent permission boundary.
fn permission_required() -> Element {
    rsx! {
        crate::components::PermissionRequired {
            title: "Quotes".to_string(),
            body: "Quotes are restricted to administrator and finance roles. Ask an administrator to grant you access."
                .to_string(),
        }
    }
}

#[component]
pub fn QuoteListPage() -> Element {
    use_page_title("Quotes");
    // A contact with `quotes:read` reaches the list too.
    // `use_capability` returns true for staff and platform sessions
    // unconditionally, so the pre-pivot behaviour is preserved: only
    // roles WITHOUT `quotes:read` (a non-finance staff role, no contact
    // cap) still land on the `PermissionRequired` splash.
    let contact_can_read = crate::hooks::capabilities::use_capability("quotes:read");
    if !use_can_manage_billing() && !contact_can_read {
        // A customer is refused for a different reason than a
        // technician and needs different words. The staff copy tells them to
        // ask an administrator about finance roles; a customer has neither,
        // and the person who can change this is the MSP they hired.
        if crate::hooks::fetch::api::has_contact_session() {
            return rsx! {
                crate::components::PortalAccessRequired {
                    title: "Quotes".to_string(),
                    area: crate::components::QUOTES,
                }
            };
        }
        return permission_required();
    }

    // Mount the data body only past the permission gate so its
    // fetch hooks run unconditionally within it (and never fire for a
    // non-finance role, preserving the pre-fix behaviour).
    rsx! { QuoteListBody {} }
}

#[component]
fn QuoteListBody() -> Element {
    // Resolve once for the whole row list, not once per row's
    // "created" cell.
    let tz = crate::utils::datetime::user_timezone();
    let pref = crate::utils::datetime::user_format_pref();
    // mokosh-contact-login prompt 006: the "New Quote" CTA is
    // Staff-only. Contact-facing accept/decline lives on the quote page
    // (`CustomerQuoteView`), not this list.
    let staff_only =
        crate::hooks::capabilities::use_capability(crate::hooks::capabilities::STAFF_ONLY);
    let mut company_filter =
        use_signal(|| crate::utils::url::current_query_param("company_id").unwrap_or_default());
    let mut status_filter = use_signal(String::new);
    // Free-text search; the server accepts `q` on `QuoteFilter`,
    // matching quote number and company name. Same shape as the
    // invoice search.
    let mut search = use_signal(|| crate::utils::url::current_query_param("q").unwrap_or_default());
    // Debounce the search dependency so a burst of keystrokes
    // fires one full-page refetch per pause in typing rather than one per
    // keystroke, matching the pattern on every other list page (e.g.
    // `tickets.rs`).
    // SPEC-13.6.1: debounce the free-text search 300ms after the last
    // keystroke before refetching.
    let search_debounced = crate::hooks::use_debounced_signal(search, 300);
    let mut page = use_signal(|| 1usize);

    // SPEC-13.2.5: the quote-status vocabulary.
    let status_options = vec![
        SelectOption::new("", "All Statuses"),
        SelectOption::new("draft", "Draft"),
        SelectOption::new("submitted", "Submitted"),
        SelectOption::new("approved", "Approved"),
        SelectOption::new("rejected", "Rejected"),
        SelectOption::new("sent", "Sent"),
        SelectOption::new("accepted", "Accepted"),
        SelectOption::new("declined", "Declined"),
        SelectOption::new("expired", "Expired"),
        SelectOption::new("converted", "Converted"),
        SelectOption::new("cancelled", "Cancelled"),
    ];

    // NOT narrowed to active. This is the quotes LIST filter; an
    // archived company's quotes still exist, and being able to look at them is
    // what archiving-instead-of-deleting is for.
    // SPEC-13.6.3: read inside the async closure so a tenant switch
    // invalidates and reruns this fetch.
    let companies_resource = use_resource(move || async move {
        let _gen = crate::hooks::fetch::active_tenant_generation();
        // The dropdown shows its placeholder alone for a tenant with no
        // companies AND for a failed read, so each says which it is.
        match crate::hooks::fetch::api::get_all_authed::<CompanyOption>(&format!(
            "/contacts/companies?{COMPANIES_BY_NAME_SORT}"
        ))
        .await
        {
            Ok(rows) => {
                if rows.is_empty() {
                    tracing::info!(
                        "quote company filter load succeeded and this tenant has no companies"
                    );
                }
                Some(rows)
            }
            Err(e) => {
                tracing::error!(
                    "quote company filter load failed, the dropdown will be empty: {e}"
                );
                None
            }
        }
    });
    let company_options = {
        let mut opts = vec![SelectOption::new("", "All Companies")];
        if let Some(Some(rows)) = &*companies_resource.read_unchecked() {
            for c in rows {
                opts.push(SelectOption::new(c.id.to_string(), c.name.clone()));
            }
        }
        opts
    };

    let company_text = company_filter.read().clone();
    let status_text = status_filter.read().clone();
    let search_text = search.read().trim().to_string();
    let current_page = (*page.read()).max(1);

    let company_for_resource = company_text.clone();
    let status_for_resource = status_text.clone();
    let search_for_resource = search_debounced.read().trim().to_string();
    // SPEC-13.1.11: lists quotes from `GET /quotes` with company, status
    // and free-text filters. SPEC-13.6.3: `active_tenant_generation()` is
    // read inside the async closure, not outside it.
    let quotes_resource = use_resource(move || {
        let company = company_for_resource.clone();
        let status = status_for_resource.clone();
        let q = search_for_resource.clone();
        async move {
            let _gen = crate::hooks::fetch::active_tenant_generation();
            let _reachable = crate::hooks::use_server_reachable();
            // Allow either staff or contact bearer; server
            // scopes to `contact.company_id` for the contact plane.
            if crate::hooks::fetch::api::current_access_token().is_none()
                && !crate::hooks::fetch::api::has_contact_session()
            {
                return None;
            }
            let mut path = format!("/quotes?page={current_page}&per_page={PER_PAGE}");
            if !company.is_empty() {
                path.push_str(&format!("&company_id={}", urlencoding_minimal(&company)));
            }
            if !status.is_empty() {
                path.push_str(&format!("&status={}", urlencoding_minimal(&status)));
            }
            if !q.is_empty() {
                path.push_str(&format!("&q={}", urlencoding_minimal(&q)));
            }
            // SPEC-13.5.13: log the list fetch's own failure.
            crate::hooks::fetch::api::get_authed_any::<Paginated<QuoteResponse>>(&path)
                .await
                .inspect_err(|e| tracing::error!("quote list load failed: {e}"))
                .ok()
        }
    });

    let snapshot = quotes_resource.read_unchecked();
    let is_loading = snapshot.is_none();
    let fetch_failed = matches!(*snapshot, Some(None));
    let (page_rows, total): (Vec<QuoteResponse>, u64) = match &*snapshot {
        Some(Some(resp)) => (resp.data.clone(), resp.meta.total),
        _ => (Vec::new(), 0),
    };
    let has_filters =
        !company_text.is_empty() || !status_text.is_empty() || !search_text.is_empty();

    // SPEC-13.5.13: a full-page unavailable state when the list fetch
    // fails and the server is unreachable.
    let reachable = crate::hooks::use_server_reachable();
    if fetch_failed && !reachable {
        return rsx! {
            crate::components::ContentUnavailable { title: "Quotes".to_string() }
        };
    }

    rsx! {
        PageHeader {
            title: "Quotes",
            subtitle: "Scope and price work, get it signed off, turn it into a project",
            actions: rsx! {
                if staff_only {
                    LinkButton {
                        to: Route::QuoteNew {},
                            variant: ButtonVariant::Primary,
                            PlusIcon { size: IconSize::Small, class: "mr-2".to_string() }
                            "New Quote"
                        }
                }
            },
        }

        Card { class: "mb-6",
            div { class: "flex flex-col sm:flex-row gap-4",
                div { class: "flex-1",
                    // SPEC-13.6.1: reset the current page to 1 on any
                    // change to the search text (and, below, to a filter).
                    SearchInput {
                        value: search.read().clone(),
                        placeholder: "Search quotes…",
                        oninput: move |e: FormEvent| {
                            search.set(e.value());
                            page.set(1);
                        },
                    }
                }
                div { class: "flex-1",
                    Select {
                        name: "company",
                        options: company_options,
                        value: company_filter.read().clone(),
                        onchange: move |e: FormEvent| {
                            company_filter.set(e.value());
                            page.set(1);
                        },
                    }
                }
                Select {
                    name: "status",
                    options: status_options,
                    value: status_filter.read().clone(),
                    onchange: move |e: FormEvent| {
                        status_filter.set(e.value());
                        page.set(1);
                    },
                }
            }
        }

        // SPEC-13.5.13: the list fetch's failure banner while the server
        // is still reachable.
        if fetch_failed {
            ErrorBanner { class: "mb-3", "Could not load quotes. Refresh the page to retry." }
        }

        DataTable {
            loading: is_loading,
            total_items: total as usize,
            current_page,
            per_page: PER_PAGE,
            columns: 6,
            onpagechange: move |p| page.set(p),
            Table {
                TableHead {
                    TableRow {
                        TableHeader { "Quote" }
                        TableHeader { "Client" }
                        TableHeader { "Total" }
                        TableHeader { "Valid until" }
                        TableHeader { "Status" }
                        TableHeader { "Created" }
                    }
                }
                if is_loading {
                    TableLoading { columns: 6, rows: 5 }
                } else if page_rows.is_empty() {
                    if has_filters {
                        TableEmpty {
                            columns: 6,
                            title: "No quotes match your filters".to_string(),
                            description: "Adjust the filters above, or clear them to see every quote again."
                                .to_string(),
                            actions: rsx! {
                                Button {
                                    variant: ButtonVariant::Secondary,
                                    onclick: move |_| {
                                        company_filter.set(String::new());
                                        status_filter.set(String::new());
                                    },
                                    "Clear filters"
                                }
                            },
                        }
                    } else {
                        TableEmpty {
                            columns: 6,
                            title: "No quotes yet".to_string(),
                            description: "Create a quote to scope and price work before it starts."
                                .to_string(),
                            actions: rsx! {
                                if staff_only {
                                    LinkButton {
                                        to: Route::QuoteNew {},
                                            variant: ButtonVariant::Primary,
                                            PlusIcon { size: IconSize::Small, class: "mr-2".to_string() }
                                            "New Quote"
                                        }
                                }
                            },
                        }
                    }
                } else {
                    TableBody {
                        for quote in page_rows.iter().cloned() {
                            QuoteRow {
                                key: "{quote.id}",
                                id: quote.id.to_string(),
                                number: quote
                                    .quote_number
                                    .clone()
                                    .unwrap_or_else(|| "-".to_string()),
                                title: quote.title.clone(),
                                company: quote
                                    .company_name
                                    .clone()
                                    .unwrap_or_else(|| "-".to_string()),
                                total: format_money(quote.total),
                                valid_until: quote
                                    .valid_until
                                    .map(|d| d.format("%b %-d, %Y").to_string())
                                    .unwrap_or_else(|| "No expiry".to_string()),
                                valid_until_iso: quote
                                    .valid_until
                                    .map(|d| d.to_string())
                                    .unwrap_or_default(),
                                status: quote.status.clone(),
                                created: crate::utils::datetime::fmt_user_dt_in(
                                    quote.created_at,
                                    pref.as_deref(),
                                    tz,
                                    Some("%b %-d, %Y"),
                                ),
                                created_iso: quote.created_at.to_rfc3339(),
                            }
                        }
                    }
                }
            }
        }
    }
}

#[derive(Props, Clone, PartialEq)]
struct QuoteRowProps {
    id: String,
    number: String,
    title: String,
    company: String,
    total: String,
    valid_until: String,
    valid_until_iso: String,
    status: String,
    created: String,
    created_iso: String,
}

#[component]
fn QuoteRow(props: QuoteRowProps) -> Element {
    let navigator = use_navigator();
    let id = props.id.clone();
    rsx! {
        TableRow {
            clickable: true,
            onclick: move |_| {
                navigator.push(Route::QuoteDetail { id: id.clone() });
            },
            TableCell {
                // The row's `onclick` is on the `tr`, which is not
                // focusable, so this Link is the keyboard path to the quote.
                // Every other list row that navigates already had one; this was
                // the only one that did not.
                Link {
                    to: Route::QuoteDetail { id: props.id.clone() },
                    class: "block hover:underline",
                    div { class: "font-medium", "{props.number}" }
                    div { class: "text-xs text-subtle", "{props.title}" }
                }
            }
            TableCell { "{props.company}" }
            TableCell { class: "font-medium", "{props.total}" }
            TableCell {
                if props.valid_until_iso.is_empty() {
                    "{props.valid_until}"
                } else {
                    time { datetime: "{props.valid_until_iso}", "{props.valid_until}" }
                }
            }
            TableCell {
                Badge { variant: quote_status_variant(&props.status), "{status::label(&props.status)}" }
            }
            TableCell { class: "text-subtle", time { datetime: "{props.created_iso}", "{props.created}" } }
        }
    }
}

// ============================================================================
// Detail
// ============================================================================

/// The quote page serves three callers, and before this it served
/// one.
///
/// Staff with billing access get the lifecycle page, unchanged. A portal
/// contact holding `quotes:read` gets [`CustomerQuoteView`]: what they are
/// agreeing to, and Accept or Decline while it waits on them. A contact
/// without it gets the portal's explained state with Ask for access.
///
/// Before this the page returned the staff permission screen for anyone
/// without billing access, which is every contact. A Billing Contact, whose
/// built-in role carries `quotes:read` and `quotes:accept`, reached the quote
/// list, clicked a quote, and was told quotes are "restricted to administrator
/// and finance roles" - untrue of them, and a hard stop on the sign-off flow
/// the server implements and the quote email advertises. `QuoteListBody` said
/// "Contact-facing accept/decline lives in the detail body"; nothing did.
// SPEC-13.1.11, SPEC-13.4.2: chooses the staff lifecycle view,
// `CustomerQuoteView` or `PortalAccessRequired`/`PermissionRequired` per
// session type and capability.
#[component]
pub fn QuoteDetailPage(id: String) -> Element {
    use_page_title("Quote");
    let staff_billing = use_can_manage_billing();
    let contact_can_read = crate::hooks::capabilities::use_capability("quotes:read");
    if staff_billing && !crate::hooks::fetch::api::has_contact_session() {
        // Mount the data body only past the permission gate so its
        // fetch hooks run unconditionally within it.
        return rsx! { QuoteDetailBody { id } };
    }
    if crate::hooks::fetch::api::has_contact_session() {
        if contact_can_read {
            return rsx! { CustomerQuoteView { id } };
        }
        return rsx! {
            crate::components::PortalAccessRequired {
                title: "Quote".to_string(),
                area: crate::components::QUOTES,
            }
        };
    }
    permission_required()
}

/// `POST /quotes/{id}/accept` and `/decline`. The server's
/// `QuoteDecisionBody` takes an optional note for either; typed rather than a
/// `json!` literal so the field name agrees with the server by construction.
#[derive(Debug, serde::Serialize)]
struct QuoteDecisionBody {
    #[serde(skip_serializing_if = "Option::is_none")]
    notes: Option<String>,
}

/// What the confirm step says before a decision is sent.
///
/// A decision is final from the customer's side - the server records it and
/// the quote leaves `sent` - so the sentence says what they are agreeing to,
/// in money, before they press. Declining asks why, because the MSP's next
/// move (revise, or let it go) depends on the answer.
pub(crate) fn customer_decision_prompt(accept: bool, number: &str, total: &str) -> String {
    if accept {
        format!("Accept quote {number} for {total}? Your acceptance is sent to your provider and cannot be changed here afterwards.")
    } else {
        format!("Decline quote {number}? Your provider is told, and you can say why below.")
    }
}

/// The Details row for how a quote reached the
/// customer, covering the three delivery methods plus the no-record case.
/// `None` on a draft (no `sent_at`); `Some("Delivery not recorded")` on a
/// sent quote from before the method was tracked. Mirrors
/// `crate::pages::billing::sent_line` exactly, on the same four
/// fields.
pub(crate) fn sent_line(
    delivery_method: Option<&str>,
    delivery_note: Option<&str>,
    delivered_by_name: Option<&str>,
    sent_at: Option<&str>,
) -> Option<String> {
    crate::pages::billing::sent_line(delivery_method, delivery_note, delivered_by_name, sent_at)
}

/// One method's slot in the Send dialog, from `GET
/// /quotes/{id}/delivery-options`. Mirrors `crate::pages::billing`'s own
/// `DeliveryOption` / `find_delivery_option`.
pub(crate) use crate::pages::billing::{find_delivery_option, DeliveryOptionsResponse};

/// The line under the title, which tells the customer whether the
/// next move is theirs.
pub(crate) fn customer_quote_status_line(status: &str, valid_until: Option<&str>) -> String {
    match (status, valid_until) {
        ("sent", Some(date)) => format!("Waiting for your decision. Valid until {date}."),
        ("sent", None) => "Waiting for your decision.".to_string(),
        ("accepted", _) => "You accepted this quote.".to_string(),
        ("declined", _) => "You declined this quote.".to_string(),
        ("expired", _) => "This quote has expired. Ask your provider for a new one.".to_string(),
        ("converted", _) => "You accepted this quote and the work has started.".to_string(),
        (other, _) => format!("Status: {}", status::label(other)),
    }
}

/// The customer's view of one quote.
#[component]
fn CustomerQuoteView(id: String) -> Element {
    let can_decide = crate::hooks::capabilities::use_capability("quotes:accept");
    let can_mutate = use_can_mutate();
    let mut version = use_signal(|| 0u32);
    let id_for_fetch = id.clone();
    // SPEC-13.5.14: log the customer quote load's own failure.
    let quote_resource = use_resource(move || {
        let qid = id_for_fetch.clone();
        async move {
            let _v = version.read();
            crate::hooks::fetch::api::get_authed_any::<QuoteResponse>(&format!("/quotes/{qid}"))
                .await
                .inspect_err(|e| tracing::warn!("customer quote load failed for {qid}: {e}"))
                .ok()
        }
    });
    // Which decision is being confirmed: `Some(true)` accept, `Some(false)`
    // decline.
    let mut confirming = use_signal(|| None::<bool>);
    let mut decline_reason = use_signal(String::new);
    let mut deciding = use_signal(|| false);
    let mut decision_error = use_signal(String::new);

    let snapshot = quote_resource.read_unchecked();
    let Some(loaded) = &*snapshot else {
        return rsx! {
            PageHeader { title: "Quote" }
            Card { div { class: "py-8 text-center text-sm text-muted", "Loading quote…" } }
        };
    };
    let Some(quote) = loaded.clone() else {
        // The server answers a quote from another company, and one not yet
        // sent, with the same 404 so the portal never confirms it exists, and
        // this client cannot tell that apart from a failed request.
        // SPEC-13.5.14: the same message for every failure cause (not
        // found, not yours, network error) alike.
        return rsx! {
            PageHeader { title: "Quote" }
            Card {
                div { class: "py-8 text-center",
                    p { class: "text-sm text-muted", "This quote could not be loaded. It may not be available to your account." }
                }
            }
        };
    };
    drop(snapshot);

    let number = quote
        .quote_number
        .clone()
        .unwrap_or_else(|| "(unnumbered)".to_string());
    let total = format_money(quote.total);
    let subtotal = format_money(quote.subtotal);
    let tax = format_money(quote.tax_amount);
    let valid_until = quote.valid_until.map(|d| d.to_string());
    let status_line = customer_quote_status_line(&quote.status, valid_until.as_deref());
    // SPEC-13.1.13, SPEC-13.4.8: Accept/Decline render only while the
    // status allows a client decision AND the `quotes:accept` capability
    // is on.
    let awaiting = status::awaiting_client(&quote.status) && can_decide;
    let lines = quote.lines.clone().unwrap_or_default();
    let quote_id = quote.id;

    let accept_prompt = customer_decision_prompt(true, &number, &total);
    let decline_prompt = customer_decision_prompt(false, &number, &total);

    // SPEC-13.6.5: ignore a second submit while a prior decision is still
    // in flight.
    let mut decide = move |accept: bool| {
        if *deciding.read() {
            return;
        }
        deciding.set(true);
        decision_error.set(String::new());
        let notes = if accept {
            None
        } else {
            Some(decline_reason.read().trim().to_string()).filter(|n| !n.is_empty())
        };
        spawn(async move {
            // SPEC-13.8.1: compiles to a no-op, not a compile error, on a
            // build without the `app` feature.
            #[cfg(feature = "app")]
            {
                let action = if accept { "accept" } else { "decline" };
                match crate::hooks::fetch::api::post_authed_any_typed::<QuoteResponse, _>(
                    &format!("/quotes/{quote_id}/{action}"),
                    &QuoteDecisionBody { notes },
                )
                .await
                {
                    Ok(_) => {
                        confirming.set(None);
                        version.with_mut(|v| *v += 1);
                    }
                    // SPEC-13.5.14: report a failed decision without
                    // changing the quote's rendered status.
                    Err(err) => decision_error.set(format!(
                        "Your decision was not sent: {}",
                        err.user_message()
                    )),
                }
            }
            deciding.set(false);
        });
    };

    rsx! {
        PageHeader { title: "Quote {number}" }
        Card {
            title: quote.title.clone(),
            actions: rsx! {
                Badge { variant: quote_status_variant(&quote.status), "{status::label(&quote.status)}" }
            },
            div { class: "space-y-4",
                p { class: "text-sm text-muted", "{status_line}" }
                if let Some(summary) = quote.summary.clone().filter(|s| !s.trim().is_empty()) {
                    p { class: "text-sm text-content", "{summary}" }
                }
                if let Some(description) = quote.description.clone().filter(|s| !s.trim().is_empty()) {
                    p { class: "text-sm text-content whitespace-pre-line", "{description}" }
                }
                if !lines.is_empty() {
                    div { class: "overflow-x-auto",
                        Table {
                            TableHead {
                                TableRow {
                                    TableHeader { "Item" }
                                    TableHeader { "Qty" }
                                    TableHeader { "Unit price" }
                                    TableHeader { "Total" }
                                }
                            }
                            TableBody {
                                for line in lines {
                                    TableRow { key: "{line.id}",
                                        TableCell { "{line.description}" }
                                        TableCell { "{line.quantity}" }
                                        TableCell { {format_money(line.unit_price)} }
                                        TableCell { {format_money(line.total)} }
                                    }
                                }
                            }
                        }
                    }
                }
                div { class: "ml-auto max-w-xs space-y-1 text-sm",
                    div { class: "flex justify-between", span { class: "text-muted", "Subtotal" } span { "{subtotal}" } }
                    div { class: "flex justify-between", span { class: "text-muted", "Tax" } span { "{tax}" } }
                    div { class: "flex justify-between font-medium", span { "Total" } span { "{total}" } }
                }
                if awaiting {
                    div { class: "flex flex-wrap gap-2 border-t border-line pt-4",
                        // SPEC-13.4.9: disabled, with the unreachable-server
                        // tooltip, whenever `use_can_mutate()` reports the
                        // server unreachable.
                        Button {
                            variant: ButtonVariant::Primary,
                            disabled: !can_mutate || *deciding.read(),
                            title: (!can_mutate).then(|| "Can't send a decision while the server is unreachable".to_string()),
                            onclick: move |_| { decision_error.set(String::new()); confirming.set(Some(true)); },
                            "Accept quote"
                        }
                        Button {
                            variant: ButtonVariant::Secondary,
                            disabled: !can_mutate || *deciding.read(),
                            title: (!can_mutate).then(|| "Can't send a decision while the server is unreachable".to_string()),
                            onclick: move |_| { decision_error.set(String::new()); confirming.set(Some(false)); },
                            "Decline"
                        }
                    }
                }
            }
        }
        ConfirmDialog {
            open: *confirming.read() == Some(true),
            title: "Accept this quote".to_string(),
            message: accept_prompt,
            confirm_text: "Accept".to_string(),
            loading: *deciding.read(),
            error: decision_error.read().clone(),
            onconfirm: move |_| decide(true),
            oncancel: move |_| confirming.set(None),
        }
        ConfirmDialog {
            open: *confirming.read() == Some(false),
            title: "Decline this quote".to_string(),
            message: decline_prompt,
            confirm_text: "Decline".to_string(),
            destructive: true,
            loading: *deciding.read(),
            error: decision_error.read().clone(),
            body: rsx! {
                Textarea {
                    name: "quote_decline_reason",
                    label: "Why are you declining? (optional)",
                    rows: 3,
                    value: decline_reason.read().clone(),
                    oninput: move |e: FormEvent| decline_reason.set(e.value()),
                }
            },
            onconfirm: move |_| decide(false),
            oncancel: move |_| confirming.set(None),
        }
    }
}

#[component]
fn QuoteDetailBody(id: String) -> Element {
    // Resolve once for the whole render pass (Sent + Client
    // decided below), not once per timestamp.
    let tz = crate::utils::datetime::user_timezone();
    let pref = crate::utils::datetime::user_format_pref();
    // mokosh-contact-login prompt 006: all quote lifecycle controls
    // on this detail (Submit/Approve/Reject/Send/Convert/Cancel/Edit)
    // are staff-only. The customer's Accept/Decline is
    // `CustomerQuoteView`, which `QuoteDetailPage` routes a
    // contact session to instead of this body.
    let staff_only =
        crate::hooks::capabilities::use_capability(crate::hooks::capabilities::STAFF_ONLY);
    // The server exposes `GET /quotes/{id}/pdf` behind the
    // `quotes:download_pdf` cap. Staff / platform bypass unconditionally
    // through `use_capability`.
    // SPEC-13.1.13, SPEC-13.4.8: gates the PDF preview/download action,
    // bypassed unconditionally for a staff or platform session.
    let can_download_pdf = crate::hooks::capabilities::use_capability("quotes:download_pdf");
    let mut version = use_signal(|| 0u32);
    // Not `mut` locally: these are handed by value to the action helpers,
    // which take their own mutable binding.
    let action_error = use_signal(String::new);
    let busy = use_signal(|| false);
    let mut show_convert = use_signal(|| false);
    // Cancel quote is destructive and has no undo, so the button
    // only opens the dialog and the DELETE fires from `onconfirm`.
    let mut confirming_cancel = use_signal(|| false);
    // The Send dialog's local state. `send_method`
    // defaults to `email`; `send_note` is required when `send_method` ==
    // `other`. The confirm button is disabled until the state is valid.
    let mut confirming_send = use_signal(|| false);
    let mut send_method = use_signal(|| "email".to_string());
    let mut send_note = use_signal(String::new);

    // SPEC-13.6.3: `active_tenant_generation()` read inside the async
    // closure so a tenant switch invalidates and reruns this fetch.
    let id_for_fetch = id.clone();
    let quote_resource = use_resource(move || {
        let qid = id_for_fetch.clone();
        async move {
            let _gen = crate::hooks::fetch::active_tenant_generation();
            let _reachable = crate::hooks::use_server_reachable();
            let _v = version.read();
            crate::hooks::fetch::api::get_authed::<QuoteResponse>(&format!("/quotes/{qid}"))
                .await
                .inspect_err(|e| tracing::error!("quote detail load failed for {qid}: {e}"))
                .ok()
        }
    });

    // The Send dialog's per-method availability,
    // recipient and refusal reason, mirroring the invoice page. Reads
    // `quote_resource` so a restart of the quote restarts this too.
    let id_for_delivery = id.clone();
    let delivery_options_resource = use_resource(move || {
        let qid = id_for_delivery.clone();
        async move {
            if !staff_only {
                return None;
            }
            let _quote = quote_resource.read_unchecked().clone();
            let _gen = crate::hooks::fetch::active_tenant_generation();
            crate::hooks::fetch::api::get_authed::<DeliveryOptionsResponse>(&format!(
                "/quotes/{qid}/delivery-options"
            ))
            .await
            .inspect_err(|e| tracing::warn!("delivery options load failed for quote {qid}: {e}"))
            .ok()
        }
    });

    let snapshot = quote_resource.read_unchecked();
    let loading = snapshot.is_none();
    let quote: Option<QuoteResponse> = match &*snapshot {
        Some(Some(q)) => Some(q.clone()),
        _ => None,
    };
    let fetch_failed = matches!(*snapshot, Some(None));

    // Read this before the outage early return so every hook in
    // this component runs unconditionally; it only reads a global signal.
    let can_mutate = use_can_mutate();
    let can_write = crate::hooks::use_auth().read().can_write();

    if fetch_failed {
        return rsx! {
            crate::components::ContentUnavailable { title: "Quote".to_string() }
        };
    }

    rsx! {
        if loading {
            Card { p { class: "text-sm text-subtle italic", "Loading quote…" } }
        } else if let Some(q) = quote.clone() {
            {
                let st = q.status.clone();
                let quote_id = q.id.to_string();
                // Every control is gated on the same predicate the
                // server enforces, so a disabled button means "not in
                // this state" rather than "this might 409".
                // SPEC-13.1.14: content editing is offered only while the
                // status is one `status::allows_content_edit` accepts.
                let can_edit = status::allows_content_edit(&st) && can_mutate && can_write;
                // A quote still open for content edits renders
                // live, like a draft invoice, so its PDF previews rather
                // than downloads (`status::allows_content_edit` alone, not
                // gated on `can_mutate`: a read-only mirror still shows a
                // preview of a draft, it just cannot edit it).
                let previewable = status::allows_content_edit(&st);
                let header_title = q.quote_number.clone().unwrap_or_else(|| "Quote".to_string());
                rsx! {
                    PageHeader {
                        title: header_title.clone(),
                        subtitle: q.title.clone(),
                        // A route back to the list, matching
                        // ContractDetailPage. This replaces the "Back to Quotes"
                        // button that used to sit in the action cluster: the
                        // crumb is the same destination in the place every other
                        // detail page puts it, and the actions are left holding
                        // only verbs that act on the quote.
                        breadcrumbs: rsx! {
                            crate::components::Breadcrumbs {
                                items: crate::components::detail_breadcrumbs("Quotes", Route::QuoteList {}, &header_title),
                            }
                        },
                        actions: rsx! {
                            // SPEC-13.1.13: the PDF preview/download action.
                            if can_download_pdf {
                                crate::components::DownloadButton {
                                    path: format!("/quotes/{}/pdf", q.id),
                                    fallback_name: format!("quote-{}.pdf", q.id),
                                    what: "the quote PDF".to_string(),
                                    label: if previewable { "Preview PDF".to_string() } else { "Download PDF".to_string() },
                                    preview: previewable,
                                }
                            }
                            if can_edit && staff_only {
                                LinkButton {
                                    to: Route::QuoteEdit { id: quote_id.clone() }, variant: ButtonVariant::Secondary, "Edit" }
                            }
                        },
                    }

                    if !action_error.read().is_empty() {
                        ErrorBanner { class: "mb-3", "{action_error}" }
                    }

                    // Split on main's container width, not the viewport: `lg:` ignores the
                    // sidebar rail, so a wide viewport with the sidebar expanded can still
                    // leave the 2/3 column too narrow for the line-items table.
                    div { class: "grid grid-cols-1 @5xl:grid-cols-3 gap-6",
                        div { class: "@5xl:col-span-2 space-y-6",
                            Card { title: "Scope",
                                div { class: "flex items-center gap-2 mb-3",
                                    Badge { variant: quote_status_variant(&st), "{status::label(&st)}" }
                                    span { class: "text-xs text-subtle", "{status_explainer(&st)}" }
                                }
                                if let Some(summary) = q.summary.clone().filter(|s| !s.is_empty()) {
                                    p { class: "text-sm font-medium mb-2", "{summary}" }
                                }
                                if let Some(desc) = q.description.clone().filter(|s| !s.is_empty()) {
                                    p { class: "text-sm whitespace-pre-wrap", "{desc}" }
                                } else {
                                    p { class: "text-sm text-subtle italic", "No scope description." }
                                }
                            }

                            Card { title: "Line items",
                                Table {
                                    TableHead {
                                        TableRow {
                                            TableHeader { "Description" }
                                            TableHeader { "Type" }
                                            TableHeader { "Qty" }
                                            TableHeader { "Unit price" }
                                            TableHeader { "Total" }
                                        }
                                    }
                                    TableBody {
                                        for line in q.lines.clone().unwrap_or_default() {
                                            TableRow { key: "{line.id}",
                                                TableCell { "{line.description}" }
                                                TableCell { class: "text-subtle", "{line.line_type}" }
                                                TableCell { "{line.quantity}" }
                                                TableCell { "{format_money(line.unit_price)}" }
                                                TableCell { class: "font-medium", "{format_money(line.total)}" }
                                            }
                                        }
                                    }
                                }
                                if q.lines.clone().unwrap_or_default().is_empty() {
                                    p { class: "text-sm text-subtle italic mt-2", "No line items on this quote." }
                                }
                                div { class: "mt-4 flex flex-col items-end gap-1 text-sm",
                                    div { "Subtotal: " span { class: "font-medium", "{format_money(q.subtotal)}" } }
                                    div { "Tax: " span { class: "font-medium", "{format_money(q.tax_amount)}" } }
                                    div { class: "text-base",
                                        "Total: " span { class: "font-semibold", "{format_money(q.total)}" }
                                    }
                                }
                            }

                            // Internal sign-off runs on the shared
                            // polymorphic approvals surface; this is the
                            // same component the ticket detail uses,
                            // pointed at the quote target.
                            // SPEC-13.1.12, SPEC-13.7.7: the embedded
                            // `ApprovalsSection` for internal sign-off.
                            crate::pages::tickets::ApprovalsSection {
                                entity_id: quote_id.clone(),
                                entity_segment: "quotes".to_string(),
                                entity_noun: "quote".to_string(),
                            }
                        }

                        div { class: "space-y-6",
                            Card { title: "Details",
                                dl { class: "space-y-2 text-sm",
                                    div { dt { class: "text-subtle", "Client" } dd { "{q.company_name.clone().unwrap_or_else(|| \"-\".to_string())}" } }
                                    div {
                                        dt { class: "text-subtle", "Valid until" }
                                        dd {
                                            if let Some(valid_until) = q.valid_until {
                                                time { datetime: "{valid_until}", "{valid_until.format(\"%b %-d, %Y\")}" }
                                            } else {
                                                "No expiry"
                                            }
                                        }
                                    }
                                    if let Some(sent_at_iso) = q.sent_at.map(|s| s.to_rfc3339()) {
                                        {
                                            let sent_at_display =
                                                crate::pages::billing::format_sent_date(Some(&sent_at_iso));
                                            if let Some(sent) = sent_line(
                                                q.delivery_method.as_deref(),
                                                q.delivery_note.as_deref(),
                                                q.delivered_by_name.as_deref(),
                                                sent_at_display.as_deref(),
                                            ) {
                                                rsx! {
                                                    div {
                                                        dt { class: "text-subtle", "Sent" }
                                                        dd { time { datetime: "{sent_at_iso}", "{sent}" } }
                                                    }
                                                }
                                            } else {
                                                rsx! {}
                                            }
                                        }
                                    }
                                    if let Some(decided) = q.decided_at {
                                        {
                                            let decided_iso = decided.to_rfc3339();
                                            let decided = crate::utils::datetime::fmt_user_dt_in(
                                                decided,
                                                pref.as_deref(),
                                                tz,
                                                Some("%b %-d, %Y"),
                                            );
                                            rsx! {
                                                div {
                                                    dt { class: "text-subtle", "Client decided" }
                                                    dd { time { datetime: "{decided_iso}", "{decided}" } }
                                                }
                                            }
                                        }
                                    }
                                    if let Some(notes) = q.decision_notes.clone().filter(|s| !s.is_empty()) {
                                        div { dt { class: "text-subtle", "Client notes" } dd { "{notes}" } }
                                    }
                                    // SPEC-13.7.7: a converted quote links
                                    // to the resulting project.
                                    if let Some(project_id) = q.converted_project_id {
                                        div {
                                            dt { class: "text-subtle", "Project" }
                                            dd {
                                                Link {
                                                    to: Route::ProjectDetail { id: project_id.to_string() },
                                                    class: "text-accent hover:underline",
                                                    "View project"
                                                }
                                            }
                                        }
                                    }
                                }
                            }

                            if staff_only {
                            // SPEC-13.1.12: offers only the subset of
                            // Submit, Approve, Reject, Send, Convert and
                            // Cancel that `status` currently allows.
                            Card { title: "Actions",
                                div { class: "flex flex-col gap-2",
                                    // SPEC-13.4.9: every lifecycle button
                                    // below is disabled whenever
                                    // `use_can_mutate()` reports the server
                                    // unreachable.
                                    if status::can_submit(&st) {
                                        Button {
                                            variant: ButtonVariant::Secondary,
                                            disabled: !can_mutate || *busy.read() || !can_write,
                                            onclick: {
                                                let qid = quote_id.clone();
                                                move |_| {
                                                    set_status(qid.clone(), "submitted", version, busy, action_error);
                                                }
                                            },
                                            "Submit for Approval"
                                        }
                                    }
                                    if status::can_approve(&st) {
                                        Button {
                                            variant: ButtonVariant::Primary,
                                            disabled: !can_mutate || *busy.read() || !can_write,
                                            onclick: {
                                                let qid = quote_id.clone();
                                                move |_| {
                                                    set_status(qid.clone(), "approved", version, busy, action_error);
                                                }
                                            },
                                            "Mark approved"
                                        }
                                        Button {
                                            variant: ButtonVariant::Secondary,
                                            disabled: !can_mutate || *busy.read() || !can_write,
                                            onclick: {
                                                let qid = quote_id.clone();
                                                move |_| {
                                                    set_status(qid.clone(), "rejected", version, busy, action_error);
                                                }
                                            },
                                            "Reject"
                                        }
                                    }
                                    if status::can_send(&st) {
                                        Button {
                                            variant: ButtonVariant::Primary,
                                            disabled: !can_mutate || *busy.read() || !can_write,
                                            onclick: move |_| confirming_send.set(true),
                                            MailIcon { size: IconSize::Small, class: "mr-2".to_string() }
                                            "Send to client"
                                        }
                                        // The context this page already holds. The
                                        // sign-off link is minted at send time, so it comes back
                                        // in `unresolved`.
                                        crate::components::EmailPreview {
                                            event_type: "quote.sent".to_string(),
                                            context: {
                                                let quote_id = q.id.to_string();
                                                let quote_number =
                                                    q.quote_number.clone().unwrap_or_default();
                                                let title = q.title.clone();
                                                let total = format_money(q.total);
                                                let company_name =
                                                    q.company_name.clone().unwrap_or_default();
                                                move || serde_json::json!({
                                                    "quote_id": quote_id.clone(),
                                                    "quote_number": quote_number.clone(),
                                                    "title": title.clone(),
                                                    "total": total.clone(),
                                                    "company_name": company_name.clone(),
                                                })
                                            },
                                        }
                                        p { class: "text-xs text-subtle",
                                            "Sending gives your customer the quote to accept or decline."
                                        }
                                        // Send dialog with
                                        // the method choice. Mirrors the invoice side.
                                        {
                                            let method = send_method.read().clone();
                                            let note = send_note.read().trim().to_string();
                                            // `None` (fetch
                                            // failed or has not loaded) leaves Email
                                            // selectable with no tooltip.
                                            let delivery_options = (*delivery_options_resource.read_unchecked())
                                                .clone()
                                                .flatten()
                                                .map(|r| r.methods);
                                            let email_option =
                                                find_delivery_option(delivery_options.as_deref(), "email").cloned();
                                            let email_unavailable =
                                                email_option.as_ref().is_some_and(|o| !o.available);
                                            let email_reason =
                                                email_option.as_ref().and_then(|o| o.reason.clone());
                                            // Name the real recipient when the server
                                            // sent one. A failed fetch / absent field keeps the
                                            // existing generic sentence, same fallback the
                                            // invoice page uses.
                                            let email_recipient = email_option
                                                .as_ref()
                                                .and_then(|o| o.recipient.clone())
                                                .map(|s| s.trim().to_string())
                                                .filter(|s| !s.is_empty());
                                            let email_help_text = match email_recipient.as_deref() {
                                                Some(r) => format!(
                                                    "Mokosh emails the sign-off link to {r}."
                                                ),
                                                None => "Mokosh emails the sign-off link to the billing contact.".to_string(),
                                            };
                                            let other_invalid = method == "other" && note.is_empty();
                                            // /api/v1-relative, so DownloadButton attaches the bearer.
                                            let pdf_api_path = format!("/quotes/{}/pdf", q.id);
                                            let pdf_fallback = format!("quote-{}.pdf", q.id);
                                            let qid = quote_id.clone();
                                            // SPEC-13.1.12: the send dialog.
                                            rsx! {
                                                crate::components::ConfirmDialog {
                                                    open: confirming_send(),
                                                    title: "Send quote".to_string(),
                                                    message: "Sending gives your customer the quote to accept or decline.".to_string(),
                                                    confirm_text: "Send".to_string(),
                                                    cancel_text: "Cancel".to_string(),
                                                    loading: *busy.read(),
                                                    confirm_disabled: other_invalid || (method == "email" && email_unavailable),
                                                    body: rsx! {
                                                        div { class: "space-y-3",
                                                            p { class: "text-sm font-medium text-content", "How is it being sent?" }
                                                            label {
                                                                class: "flex items-start gap-2 text-sm",
                                                                title: email_reason.clone().unwrap_or_default(),
                                                                input {
                                                                    r#type: "radio",
                                                                    name: "quote_send_method",
                                                                    value: "email",
                                                                    checked: method == "email",
                                                                    disabled: email_unavailable,
                                                                    title: email_reason.clone().unwrap_or_default(),
                                                                    onchange: move |_| send_method.set("email".to_string()),
                                                                }
                                                                span {
                                                                    span { class: "font-medium", "Email" }
                                                                    span { class: "block text-xs text-muted",
                                                                        "{email_help_text}"
                                                                    }
                                                                }
                                                            }
                                                            label { class: "flex items-start gap-2 text-sm",
                                                                input {
                                                                    r#type: "radio",
                                                                    name: "quote_send_method",
                                                                    value: "postal",
                                                                    checked: method == "postal",
                                                                    onchange: move |_| send_method.set("postal".to_string()),
                                                                }
                                                                span {
                                                                    span { class: "font-medium", "Postal mail" }
                                                                    span { class: "block text-xs text-muted",
                                                                        "Print the PDF and mail it. "
                                                                        crate::components::DownloadButton {
                                                                            path: pdf_api_path.clone(),
                                                                            fallback_name: pdf_fallback.clone(),
                                                                            what: "the quote PDF".to_string(),
                                                                            label: "Open PDF".to_string(),
                                                                            variant: ButtonVariant::Link,
                                                                            size: ButtonSize::Small,
                                                                            preview: true,
                                                                        }
                                                                    }
                                                                }
                                                            }
                                                            label { class: "flex items-start gap-2 text-sm",
                                                                input {
                                                                    r#type: "radio",
                                                                    name: "quote_send_method",
                                                                    value: "other",
                                                                    checked: method == "other",
                                                                    onchange: move |_| send_method.set("other".to_string()),
                                                                }
                                                                span {
                                                                    span { class: "font-medium", "Other" }
                                                                    span { class: "block text-xs text-muted",
                                                                        "Attach to a message, hand-deliver, etc."
                                                                    }
                                                                }
                                                            }
                                                            if method == "other" {
                                                                div { class: "space-y-1",
                                                                    label {
                                                                        r#for: "quote_send_note",
                                                                        class: "block text-xs font-medium text-content",
                                                                        "How was it delivered?"
                                                                    }
                                                                    textarea {
                                                                        id: "quote_send_note",
                                                                        rows: "3",
                                                                        class: "block w-full rounded-md border-line shadow-sm focus:border-accent focus:ring-accent bg-surface text-content sm:text-sm",
                                                                        placeholder: "e.g. Attached to an Outlook message",
                                                                        value: "{send_note.read()}",
                                                                        oninput: move |e: FormEvent| send_note.set(e.value()),
                                                                    }
                                                                    p { class: "text-xs text-muted", "Required." }
                                                                }
                                                            }
                                                        }
                                                    },
                                                    onconfirm: {
                                                        let qid = qid.clone();
                                                        // SPEC-13.6.5: ignore a second submit
                                                        // while a prior send is in flight.
                                                        move |_| {
                                                            if *busy.read() {
                                                                return;
                                                            }
                                                            let m = send_method.read().clone();
                                                            let n = (m == "other").then(|| send_note.read().trim().to_string());
                                                            if m == "other" && n.as_deref().map(str::is_empty).unwrap_or(true) {
                                                                return;
                                                            }
                                                            confirming_send.set(false);
                                                            send_quote(qid.clone(), m, n, version, busy, action_error);
                                                            send_method.set("email".to_string());
                                                            send_note.set(String::new());
                                                        }
                                                    },
                                                    oncancel: move |_| {
                                                        if !*busy.read() {
                                                            confirming_send.set(false);
                                                        }
                                                    },
                                                }
                                            }
                                        }
                                    }
                                    if status::awaiting_client(&st) {
                                        p { class: "text-xs text-subtle",
                                            "Waiting on the client. Their decision arrives through the portal."
                                        }
                                    }
                                    if status::can_convert(&st) {
                                        Button {
                                            variant: ButtonVariant::Primary,
                                            disabled: !can_mutate || *busy.read() || !can_write,
                                            onclick: move |_| show_convert.set(true),
                                            "Convert to project"
                                        }
                                    }
                                    if status::can_cancel(&st) {
                                        Button {
                                            variant: ButtonVariant::Danger,
                                            disabled: !can_mutate || *busy.read() || !can_write,
                                            onclick: move |_| confirming_cancel.set(true),
                                            "Cancel quote"
                                        }
                                        // The DELETE fires from `onconfirm` only.
                                        // SPEC-13.9.3: states that the customer can no
                                        // longer accept the quote and that cancelling
                                        // cannot be undone.
                                        crate::components::ConfirmDialog {
                                            open: confirming_cancel(),
                                            title: "Cancel quote".to_string(),
                                            message: format!("Cancel quote {header_title}? Your customer can no longer accept it and this cannot be undone."),
                                            confirm_text: "Cancel quote".to_string(),
                                            cancel_text: "Keep quote".to_string(),
                                            destructive: true,
                                            loading: *busy.read(),
                                            onconfirm: {
                                                let qid = quote_id.clone();
                                                // SPEC-13.6.5: ignore a second submit
                                                // while a prior cancel is in flight.
                                                move |_| {
                                                    if *busy.read() {
                                                        return;
                                                    }
                                                    confirming_cancel.set(false);
                                                    cancel_quote(qid.clone(), version, busy, action_error);
                                                }
                                            },
                                            oncancel: move |_| confirming_cancel.set(false),
                                        }
                                    }
                                }
                            }
                            }
                        }
                    }

                    // SPEC-13.1.12: the convert-to-project dialog.
                    ConvertQuoteModal {
                        open: *show_convert.read(),
                        quote_id: quote_id.clone(),
                        onclose: move |_| show_convert.set(false),
                        onconverted: move |_| {
                            show_convert.set(false);
                            version += 1;
                        },
                    }
                }
            }
        }
    }
}

/// PUT the quote's status. Used for the internal-workflow transitions
/// (`submitted` / `approved` / `rejected`); the client-owned statuses are
/// deliberately not reachable from here, matching the server.
fn set_status(
    quote_id: String,
    next: &'static str,
    mut version: Signal<u32>,
    mut busy: Signal<bool>,
    mut action_error: Signal<String>,
) {
    busy.set(true);
    action_error.set(String::new());
    spawn(async move {
        let body = UpdateQuoteRequest {
            status: Some(next.to_string()),
            ..Default::default()
        };
        match crate::hooks::fetch::api::put_authed::<QuoteResponse, _>(
            &format!("/quotes/{quote_id}"),
            &body,
        )
        .await
        {
            // SPEC-13.5.15: `set_status`'s own success toast and failure
            // message.
            Ok(_) => {
                crate::hooks::toast::push_toast(
                    crate::components::AlertType::Success,
                    "Quote updated",
                );
                version += 1;
            }
            Err(e) => action_error.set(format!("Could not update the quote: {e}")),
        }
        busy.set(false);
    });
}

fn send_quote(
    quote_id: String,
    method: String,
    note: Option<String>,
    mut version: Signal<u32>,
    mut busy: Signal<bool>,
    mut action_error: Signal<String>,
) {
    busy.set(true);
    action_error.set(String::new());
    spawn(async move {
        // The server reads `{ method, note }`. `note` is only
        // meaningful on `other`, where the client already required it.
        let body = match (method.as_str(), note.as_deref()) {
            ("other", Some(n)) => {
                serde_json::json!({ "method": "other", "note": n })
            }
            _ => serde_json::json!({ "method": method }),
        };
        match crate::hooks::fetch::api::post_authed::<QuoteResponse, _>(
            &format!("/quotes/{quote_id}/send"),
            &body,
        )
        .await
        {
            // SPEC-13.5.15: `send_quote`'s own, send-method-specific
            // success toast and failure message.
            Ok(_) => {
                let msg = match method.as_str() {
                    "email" => "Quote emailed to the client",
                    "postal" => "Quote recorded as sent by postal mail",
                    _ => "Quote recorded as sent",
                };
                crate::hooks::toast::push_toast(crate::components::AlertType::Success, msg);
                version += 1;
            }
            Err(e) => action_error.set(format!("Could not send the quote: {e}")),
        }
        busy.set(false);
    });
}

fn cancel_quote(
    quote_id: String,
    mut version: Signal<u32>,
    mut busy: Signal<bool>,
    mut action_error: Signal<String>,
) {
    busy.set(true);
    action_error.set(String::new());
    spawn(async move {
        // SPEC-13.5.15: `cancel_quote`'s own success toast and failure
        // message.
        match crate::hooks::fetch::api::delete_authed(&format!("/quotes/{quote_id}")).await {
            Ok(_) => {
                crate::hooks::toast::push_toast(
                    crate::components::AlertType::Success,
                    "Quote cancelled",
                );
                version += 1;
            }
            Err(e) => action_error.set(format!("Could not cancel the quote: {e}")),
        }
        busy.set(false);
    });
}

#[derive(Props, Clone, PartialEq)]
struct ConvertQuoteModalProps {
    open: bool,
    quote_id: String,
    onclose: EventHandler<()>,
    onconverted: EventHandler<()>,
}

/// Collects the fields a quote cannot supply (who runs the project, when,
/// how it bills) and posts the conversion. Name, scope, client, and
/// budget are intentionally not editable here: the server maps them from
/// the quote so the project cannot disagree with what the client signed.
#[component]
fn ConvertQuoteModal(props: ConvertQuoteModalProps) -> Element {
    let mut start_date = use_signal(String::new);
    let mut end_date = use_signal(String::new);
    let mut billing_method = use_signal(|| "fixed_price".to_string());
    let mut error = use_signal(String::new);
    let mut submitting = use_signal(|| false);

    let billing_options = vec![
        SelectOption::new("fixed_price", "Fixed price"),
        SelectOption::new("time_and_materials", "Time and materials"),
        SelectOption::new("not_billable", "Not billable"),
    ];

    let quote_id = props.quote_id.clone();
    let onconverted = props.onconverted;
    let on_submit = move |_| {
        let start = start_date.read().trim().to_string();
        let end = end_date.read().trim().to_string();
        let method = billing_method.read().clone();
        let qid = quote_id.clone();

        // Mirror the server's schema validation so an obviously-inverted
        // range never costs a round trip.
        // SPEC-13.5.16: reject a convert-to-project end date before its
        // start date.
        let mut guard = FormGuard::new();
        if !start.is_empty() && !end.is_empty() && end < start {
            error.set("Target end date cannot be before the start date.".to_string());
            guard.note_invalid(Some("target_end_date"));
        }
        if guard.blocked() {
            return;
        }

        submitting.set(true);
        error.set(String::new());
        spawn(async move {
            let body = ConvertQuoteRequest {
                project_manager_id: None,
                start_date: start.parse().ok(),
                target_end_date: end.parse().ok(),
                billing_method: Some(method),
            };
            match crate::hooks::fetch::api::post_authed::<QuoteResponse, _>(
                &format!("/quotes/{qid}/convert"),
                &body,
            )
            .await
            {
                // SPEC-13.5.15: `ConvertQuoteModal`'s own success toast and
                // failure message.
                Ok(_) => {
                    crate::hooks::toast::push_toast(
                        crate::components::AlertType::Success,
                        "Quote converted to a project",
                    );
                    onconverted.call(());
                }
                Err(e) => error.set(format!("Could not convert the quote: {e}")),
            }
            submitting.set(false);
        });
    };

    let onclose = props.onclose;
    rsx! {
        Modal {
            open: props.open,
            title: "Convert to project",
            size: ModalSize::Medium,
            onclose: move |_| onclose.call(()),
            footer: rsx! {
                Button {
                    variant: ButtonVariant::Secondary,
                    onclick: move |_| onclose.call(()),
                    "Cancel"
                }
                Button {
                    variant: ButtonVariant::Primary,
                    disabled: *submitting.read(),
                    onclick: on_submit,
                    "Convert"
                }
            },
            div { class: "space-y-4",
                p { class: "text-sm text-subtle",
                    "The project takes its name, scope, client, and budget from this quote. Set how it runs."
                }
                if !error.read().is_empty() {
                    p { class: "text-sm text-red-600 dark:text-red-400", "{error}" }
                }
                Input {
                    name: "start_date",
                    label: "Start date",
                    r#type: "date".to_string(),
                    value: start_date.read().clone(),
                    oninput: move |e: FormEvent| start_date.set(e.value()),
                }
                Input {
                    name: "target_end_date",
                    label: "Target end date",
                    r#type: "date".to_string(),
                    value: end_date.read().clone(),
                    oninput: move |e: FormEvent| end_date.set(e.value()),
                }
                Select {
                    name: "billing_method",
                    label: "Billing method",
                    options: billing_options,
                    value: billing_method.read().clone(),
                    onchange: move |e: FormEvent| billing_method.set(e.value()),
                }
            }
        }
    }
}

// ============================================================================
// Editor (create + edit share one form)
// ============================================================================

/// A line being edited. Held as strings because that is what the inputs
/// produce and what the server takes; parsing happens only for the
/// running-total preview.
#[derive(Clone, PartialEq, Default)]
struct DraftLine {
    line_type: String,
    description: String,
    quantity: String,
    unit_price: String,
}

impl DraftLine {
    fn new() -> Self {
        Self {
            line_type: "service".to_string(),
            description: String::new(),
            quantity: "1".to_string(),
            unit_price: "0".to_string(),
        }
    }

    /// Line total for the preview. Unparseable input contributes zero
    /// rather than erroring: the field is still being typed in, and the
    /// server recomputes the real figure on save anyway.
    fn preview_total(&self) -> Decimal {
        let q: Decimal = self.quantity.trim().parse().unwrap_or_default();
        let p: Decimal = self.unit_price.trim().parse().unwrap_or_default();
        q * p
    }

    /// A line the user has started (quantity or unit price filled) but left
    /// without a description is a required-field miss, not the untouched
    /// placeholder row, which is exempt. Both the submit guard and the
    /// payload filter below key off this, so they cannot diverge again.
    fn needs_description(&self) -> bool {
        self.description.trim().is_empty()
            && (!self.quantity.trim().is_empty() || !self.unit_price.trim().is_empty())
    }
}

#[component]
pub fn QuoteNewPage() -> Element {
    if !use_can_manage_billing() {
        return permission_required();
    }
    rsx! { QuoteEditor { quote_id: None } }
}

#[component]
pub fn QuoteEditPage(id: String) -> Element {
    if !use_can_manage_billing() {
        return permission_required();
    }
    rsx! { QuoteEditor { quote_id: Some(id) } }
}

#[derive(Props, Clone, PartialEq)]
struct QuoteEditorProps {
    quote_id: Option<String>,
}

#[component]
fn QuoteEditor(props: QuoteEditorProps) -> Element {
    let navigator = use_navigator();
    let editing = props.quote_id.clone();
    let is_edit = editing.is_some();
    // Cancel returns to what the user was editing, not to the list.
    let cancel_route = match &editing {
        Some(id) => Route::QuoteDetail { id: id.clone() },
        None => Route::QuoteList {},
    };
    let title = if is_edit { "Edit Quote" } else { "New Quote" };
    use_page_title(title);

    let mut company_id = use_signal(String::new);
    let mut company_name = use_signal(String::new);
    let mut title = use_signal(String::new);
    let mut summary = use_signal(String::new);
    let mut description = use_signal(String::new);
    let mut valid_until = use_signal(String::new);
    let mut tax_amount = use_signal(|| "0".to_string());
    let mut lines = use_signal(|| vec![DraftLine::new()]);
    let mut error = use_signal(String::new);
    let mut company_error = use_signal(String::new);
    // Field-level error signals so the submit guard can mark
    // each failing input inline instead of overwriting one shared banner.
    // `line_errors` is kept in lockstep with `lines` at every add/remove so
    // the index-to-slot mapping cannot drift.
    let mut title_error = use_signal(String::new);
    // SPEC-13.6.9: `lines` and `line_errors` are kept the same length on
    // every add, remove and submit-time resize.
    let mut line_errors = use_signal(|| vec![String::new()]);
    let mut submitting = use_signal(|| false);
    let mut loaded = use_signal(|| false);

    // On edit, seed the form from the server once.
    let id_for_load = editing.clone();
    let existing = use_resource(move || {
        let qid = id_for_load.clone();
        async move {
            let _gen = crate::hooks::fetch::active_tenant_generation();
            let qid = qid?;
            crate::hooks::fetch::api::get_authed::<QuoteResponse>(&format!("/quotes/{qid}"))
                .await
                .inspect_err(|e| tracing::error!("quote edit load failed for {qid}: {e}"))
                .ok()
        }
    });
    // SPEC-13.6.9: seed from the server exactly once per mount, guarded
    // by `loaded`, so a background refetch never overwrites in-progress
    // edits.
    if let Some(Some(q)) = &*existing.read_unchecked() {
        if !*loaded.read() {
            company_id.set(q.company_id.to_string());
            company_name.set(q.company_name.clone().unwrap_or_default());
            title.set(q.title.clone());
            summary.set(q.summary.clone().unwrap_or_default());
            description.set(q.description.clone().unwrap_or_default());
            valid_until.set(
                q.valid_until
                    .map(|d| d.format("%Y-%m-%d").to_string())
                    .unwrap_or_default(),
            );
            tax_amount.set(q.tax_amount.to_string());
            let seeded: Vec<DraftLine> = q
                .lines
                .clone()
                .unwrap_or_default()
                .into_iter()
                .map(|l| DraftLine {
                    line_type: l.line_type,
                    description: l.description,
                    quantity: l.quantity.to_string(),
                    unit_price: l.unit_price.to_string(),
                })
                .collect();
            if !seeded.is_empty() {
                // Resize `line_errors` to match the seeded
                // lines so the submit guard's per-line write by index
                // stays within bounds on edit.
                line_errors.set(vec![String::new(); seeded.len()]);
                lines.set(seeded);
            }
            loaded.set(true);
        }
    }

    // SPEC-13.2.5: the line-type vocabulary.
    let line_type_options = vec![
        SelectOption::new("service", "Service"),
        SelectOption::new("product", "Product"),
        SelectOption::new("labour", "Labour"),
        SelectOption::new("expense", "Expense"),
        SelectOption::new("adjustment", "Adjustment"),
        SelectOption::new("discount", "Discount"),
    ];

    // Running preview only. The server recomputes from the saved lines,
    // and what it returns is what the detail page shows.
    let subtotal_preview: Decimal = lines.read().iter().map(|l| l.preview_total()).sum();
    let tax_preview: Decimal = tax_amount.read().trim().parse().unwrap_or_default();
    let total_preview = subtotal_preview + tax_preview;

    let editing_for_submit = editing.clone();
    let on_submit = move |_| {
        let company = company_id.read().trim().to_string();
        let title_text = title.read().trim().to_string();
        let draft_lines = lines.read().clone();

        let mut guard = FormGuard::new();
        // Clear every error slot so a resubmit starts from a
        // clean canvas, then collect each miss as both an inline per-field
        // error AND a label in the top-of-form banner. The old shape set
        // one shared `error` string per failing check, which meant two
        // problems only reported the second one.
        company_error.set(String::new());
        title_error.set(String::new());
        line_errors.set(vec![String::new(); draft_lines.len()]);
        error.set(String::new());

        // SPEC-13.5.16: collect every field error (company, title, each
        // line's description) before blocking submit.
        let mut missing: Vec<String> = Vec::new();

        if company.is_empty() {
            company_error.set("Company is required.".to_string());
            missing.push("Company".to_string());
            guard.note_invalid(Some("company_id"));
        }
        if title_text.is_empty() {
            title_error.set("Title is required.".to_string());
            missing.push("Title".to_string());
            guard.note_invalid(Some("title"));
        }
        for (idx, l) in draft_lines.iter().enumerate() {
            // A line with an empty description AND an empty quantity AND an
            // empty unit price is a placeholder row that the user has not
            // touched: it is dropped on save and must not count as a
            // required-field miss.
            if l.needs_description() {
                if let Some(slot) = line_errors.write().get_mut(idx) {
                    *slot = "Description is required.".to_string();
                }
                missing.push(format!("Line {} description", idx + 1));
                guard.note_invalid(Some("lines"));
            }
        }

        if !missing.is_empty() {
            error.set(format!(
                "Please fill in the required field{}: {}.",
                if missing.len() == 1 { "" } else { "s" },
                missing.join(", "),
            ));
        }
        if guard.blocked() {
            return;
        }

        // SPEC-13.5.16: silently drop any line left entirely blank from
        // the submitted payload.
        let payload_lines: Vec<QuoteLineRequest> = draft_lines
            .iter()
            .enumerate()
            .filter(|(_, l)| !l.description.trim().is_empty())
            .map(|(i, l)| QuoteLineRequest {
                line_type: l.line_type.clone(),
                description: l.description.trim().to_string(),
                quantity: l.quantity.trim().to_string(),
                unit_price: l.unit_price.trim().to_string(),
                sort_order: i as i32,
            })
            .collect();

        let summary_text = summary.read().trim().to_string();
        let description_text = description.read().trim().to_string();
        let valid_text = valid_until.read().trim().to_string();
        let tax_text = tax_amount.read().trim().to_string();
        let editing_id = editing_for_submit.clone();

        submitting.set(true);
        spawn(async move {
            let result = match editing_id {
                Some(qid) => {
                    let body = UpdateQuoteRequest {
                        title: Some(title_text),
                        summary: Some(summary_text),
                        description: Some(description_text),
                        valid_until: valid_text.parse().ok(),
                        tax_amount: Some(quote_tax_for_save(&tax_text)),
                        lines: Some(payload_lines),
                        ..Default::default()
                    };
                    crate::hooks::fetch::api::put_authed::<QuoteResponse, _>(
                        &format!("/quotes/{qid}"),
                        &body,
                    )
                    .await
                }
                None => {
                    let Ok(company_uuid) = company.parse::<Uuid>() else {
                        error.set("Pick a company from the list.".to_string());
                        submitting.set(false);
                        return;
                    };
                    let body = CreateQuoteRequest {
                        company_id: company_uuid,
                        billing_contact_id: None,
                        title: title_text,
                        summary: (!summary_text.is_empty()).then_some(summary_text),
                        description: (!description_text.is_empty()).then_some(description_text),
                        valid_until: valid_text.parse().ok(),
                        tax_amount: Some(quote_tax_for_save(&tax_text)),
                        lines: payload_lines,
                    };
                    crate::hooks::fetch::api::post_authed::<QuoteResponse, _>("/quotes", &body)
                        .await
                }
            };
            match result {
                Ok(saved) => {
                    crate::hooks::toast::push_toast(
                        crate::components::AlertType::Success,
                        "Quote saved",
                    );
                    navigator.push(Route::QuoteDetail {
                        id: saved.id.to_string(),
                    });
                }
                Err(e) => error.set(format!("Could not save the quote: {e}")),
            }
            submitting.set(false);
        });
    };

    // The trail this screen never had. `cancel_route` above already
    // knew where "up" is - the quote being edited, else the list - which is
    // exactly what the middle crumb needs, so the two cannot disagree about
    // where this screen came from.
    let crumbs = {
        let mut items = vec![crate::components::BreadcrumbItem {
            label: "Quotes".to_string(),
            route: Some(Route::QuoteList {}),
        }];
        if let Some(id) = editing.clone() {
            items.push(crate::components::BreadcrumbItem {
                label: "Quote".to_string(),
                route: Some(Route::QuoteDetail { id }),
            });
            items.push(crate::components::BreadcrumbItem {
                label: "Edit".to_string(),
                route: None,
            });
        } else {
            items.push(crate::components::BreadcrumbItem {
                label: "New Quote".to_string(),
                route: None,
            });
        }
        items
    };

    rsx! {
        PageHeader {
            title: if is_edit { "Edit Quote" } else { "New Quote" },
            subtitle: "Scope the work and price it. Totals come from the line items.",
            breadcrumbs: rsx! {
                crate::components::Breadcrumbs { items: crumbs }
            },
        }

        if !error.read().is_empty() {
            ErrorBanner { class: "mb-3", "{error}" }
        }

        // SPEC-13.1.14: company (locked once created), title, summary,
        // description and valid-until date.
        Card { class: "mb-6", title: "Details",
            div { class: "grid grid-cols-1 sm:grid-cols-2 gap-4",
                div {
                    // The client cannot change after creation: the
                    // quote's identity as "for this customer" is what
                    // the portal scopes on.
                    if is_edit {
                        Input {
                            name: "company",
                            label: "Client",
                            value: company_name.read().clone(),
                            disabled: true,
                        }
                    } else {
                        crate::components::CompanyPicker {
                            value: company_name.read().clone(),
                            selected_id: (!company_id.read().is_empty())
                                .then(|| company_id.read().clone()),
                            required: true,
                            error: company_error.read().clone(),
                            onselect: move |(id, name): (String, String)| {
                                company_id.set(id);
                                company_name.set(name);
                                company_error.set(String::new());
                            },
                            onclear: move |_| {
                                company_id.set(String::new());
                                company_name.set(String::new());
                            },
                        }
                    }
                }
                Input {
                    name: "valid_until",
                    label: "Valid until",
                    r#type: "date".to_string(),
                    value: valid_until.read().clone(),
                    oninput: move |e: FormEvent| valid_until.set(e.value()),
                }
            }
            Input {
                name: "title",
                label: "Title",
                value: title.read().clone(),
                // `required: true` is what paints the `*` on
                // the label; `rules` continues to drive the per-field
                // blur-time validator the Input component already owns.
                required: true,
                rules: vec![Rule::Required, Rule::MaxLen(255)],
                maxlength: 255,
                error: title_error.read().clone(),
                oninput: move |e: FormEvent| {
                    title.set(e.value());
                    // Clear the submit-time banner note as soon as the
                    // user starts fixing the field.
                    if !title_error.read().is_empty() {
                        title_error.set(String::new());
                    }
                },
            }
            Input {
                name: "summary",
                label: "Summary",
                value: summary.read().clone(),
                rules: vec![Rule::MaxLen(2000)],
                oninput: move |e: FormEvent| summary.set(e.value()),
            }
            Textarea {
                name: "description",
                label: "Scope of work",
                rows: 6,
                value: description.read().clone(),
                oninput: move |e: FormEvent| description.set(e.value()),
            }
        }

        // SPEC-13.1.14: the repeating line-item editor (type,
        // description, quantity, unit price) and the tax amount field.
        Card { class: "mb-6", title: "Line items",
            div { class: "space-y-3",
                for (idx, line) in lines.read().clone().into_iter().enumerate() {
                    div { key: "{idx}", class: "grid grid-cols-1 md:grid-cols-12 gap-2 items-end",
                        div { class: "md:col-span-5",
                            Input {
                                name: "description-{idx}",
                                label: "Description",
                                value: line.description.clone(),
                                // A line is required to have a
                                // description once any other field on that
                                // line carries a value (the submit guard
                                // enforces this, so the `*` matches). The
                                // per-line inline error is pinned by the
                                // submit guard when it fires.
                                required: true,
                                rules: vec![Rule::Required],
                                error: line_errors
                                    .read()
                                    .get(idx)
                                    .cloned()
                                    .unwrap_or_default(),
                                oninput: move |e: FormEvent| {
                                    let mut current = lines.read().clone();
                                    if let Some(l) = current.get_mut(idx) {
                                        l.description = e.value();
                                    }
                                    lines.set(current);
                                    // Clear the submit-time inline error
                                    // once the user starts typing a value.
                                    let mut errs = line_errors.read().clone();
                                    if let Some(slot) = errs.get_mut(idx) {
                                        if !slot.is_empty() {
                                            *slot = String::new();
                                            line_errors.set(errs);
                                        }
                                    }
                                },
                            }
                        }
                        div { class: "md:col-span-2",
                            Select {
                                name: "line_type-{idx}",
                                label: "Type",
                                options: line_type_options.clone(),
                                value: line.line_type.clone(),
                                onchange: move |e: FormEvent| {
                                    let mut current = lines.read().clone();
                                    if let Some(l) = current.get_mut(idx) {
                                        l.line_type = e.value();
                                    }
                                    lines.set(current);
                                },
                            }
                        }
                        div { class: "md:col-span-2",
                            Input {
                                name: "quantity-{idx}",
                                label: "Qty",
                                r#type: "number".to_string(),
                                step: "0.01".to_string(),
                                value: line.quantity.clone(),
                                oninput: move |e: FormEvent| {
                                    let mut current = lines.read().clone();
                                    if let Some(l) = current.get_mut(idx) {
                                        l.quantity = e.value();
                                    }
                                    lines.set(current);
                                },
                            }
                        }
                        div { class: "md:col-span-2",
                            Input {
                                name: "unit_price-{idx}",
                                label: "Unit price",
                                r#type: "number".to_string(),
                                step: "0.01".to_string(),
                                value: line.unit_price.clone(),
                                oninput: move |e: FormEvent| {
                                    let mut current = lines.read().clone();
                                    if let Some(l) = current.get_mut(idx) {
                                        l.unit_price = e.value();
                                    }
                                    lines.set(current);
                                },
                            }
                        }
                        div { class: "md:col-span-1",
                            // SPEC-13.9.4: never allow removing a line
                            // down to zero; the guard below keeps exactly
                            // one line un-removable.
                            Button {
                                variant: ButtonVariant::Secondary,
                                onclick: move |_| {
                                    let mut current = lines.read().clone();
                                    if current.len() > 1 {
                                        current.remove(idx);
                                        lines.set(current);
                                        // Keep the per-line
                                        // error vector sized to the
                                        // lines vector so the submit
                                        // guard can index straight in.
                                        // SPEC-13.6.9: resize `line_errors`
                                        // in lockstep with `lines`.
                                        let mut errs = line_errors.read().clone();
                                        if idx < errs.len() {
                                            errs.remove(idx);
                                            line_errors.set(errs);
                                        }
                                    }
                                },
                                "Remove"
                            }
                        }
                    }
                }
            }
            div { class: "mt-3",
                Button {
                    variant: ButtonVariant::Secondary,
                    onclick: move |_| {
                        let mut current = lines.read().clone();
                        current.push(DraftLine::new());
                        lines.set(current);
                        // Match the new line with an empty
                        // error slot so an inline error later indexes
                        // against a slot that exists.
                        // SPEC-13.6.9: resize `line_errors` in lockstep
                        // with `lines`.
                        let mut errs = line_errors.read().clone();
                        errs.push(String::new());
                        line_errors.set(errs);
                    },
                    PlusIcon { size: IconSize::Small, class: "mr-2".to_string() }
                    "Add line"
                }
            }

            div { class: "mt-4 flex flex-col items-end gap-2 text-sm",
                div { class: "w-40",
                    Input {
                        name: "tax_amount",
                        label: "Tax",
                        r#type: "number".to_string(),
                        step: "0.01".to_string(),
                        value: tax_amount.read().clone(),
                        oninput: move |e: FormEvent| tax_amount.set(e.value()),
                    }
                }
                // Preview only: the server is the source of truth and
                // recomputes from the saved lines.
                div { "Subtotal: " span { class: "font-medium", "{format_money(subtotal_preview)}" } }
                div { class: "text-base",
                    "Total: " span { class: "font-semibold", "{format_money(total_preview)}" }
                }
                p { class: "text-xs text-subtle", "Calculated on save." }
            }
        }

        div { class: "flex justify-end space-x-3",
            LinkButton {
                to: cancel_route.clone(), variant: ButtonVariant::Secondary, "Cancel" }
            // SPEC-13.6.5: disabled while `submitting` is set, so a
            // second submit while the prior one is still in flight is
            // ignored.
            Button {
                variant: ButtonVariant::Primary,
                disabled: *submitting.read(),
                onclick: on_submit,
                "Save quote"
            }
        }
    }
}

// An empty Tax input previews as 0, so the save stores 0, not None (which
// the server treats as "no change" on update and as the issuer default on
// create). Any typed value stays as-is for the server to parse.
pub(super) fn quote_tax_for_save(input: &str) -> String {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        "0".to_string()
    } else {
        trimmed.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quote_tax_for_save_empties_to_zero() {
        assert_eq!(quote_tax_for_save(""), "0");
        assert_eq!(quote_tax_for_save("   "), "0");
    }

    #[test]
    fn quote_tax_for_save_passes_typed_value_through_trimmed() {
        assert_eq!(quote_tax_for_save("12.50"), "12.50");
        assert_eq!(quote_tax_for_save("  12.50 "), "12.50");
        assert_eq!(quote_tax_for_save("0"), "0");
    }

    #[test]
    fn status_variants_are_distinct_for_internal_and_client_outcomes() {
        // `approved` (we cleared it) and `accepted` (the client signed)
        // must not look the same, or the list is unreadable at a glance.
        assert_ne!(
            quote_status_variant("approved"),
            quote_status_variant("accepted")
        );
        assert_eq!(quote_status_variant("accepted"), BadgeVariant::Green);
        assert_eq!(quote_status_variant("converted"), BadgeVariant::Purple);
    }

    #[test]
    fn every_status_has_an_explainer() {
        for s in [
            "draft",
            "submitted",
            "approved",
            "rejected",
            "sent",
            "accepted",
            "declined",
            "expired",
            "converted",
            "cancelled",
        ] {
            assert!(!status_explainer(s).is_empty(), "{s} needs an explainer");
        }
    }

    #[test]
    fn draft_line_preview_tolerates_half_typed_input() {
        // The fields are strings mid-keystroke; a partial number must
        // contribute zero rather than panicking or erroring the form.
        let mut l = DraftLine::new();
        l.quantity = "2".into();
        l.unit_price = "500".into();
        assert_eq!(l.preview_total(), Decimal::from(1000));

        l.unit_price = "".into();
        assert_eq!(l.preview_total(), Decimal::ZERO);
        l.unit_price = "-".into();
        assert_eq!(l.preview_total(), Decimal::ZERO);
    }

    /// A line with only `unit_price` filled must be flagged as
    /// missing its description, the same as a line with only `quantity`
    /// filled. Before this fix, only the quantity-filled case was caught by
    /// the submit guard, so a price-only line fell through the guard and
    /// then the payload filter dropped it with no error shown.
    #[test]
    fn price_only_line_needs_a_description() {
        let mut l = DraftLine::new();
        l.quantity = "".into();
        l.unit_price = "100".into();
        assert!(l.needs_description());
    }

    #[test]
    fn quantity_only_line_still_needs_a_description() {
        let mut l = DraftLine::new();
        l.quantity = "2".into();
        l.unit_price = "".into();
        assert!(l.needs_description());
    }

    #[test]
    fn untouched_placeholder_line_does_not_need_a_description() {
        let mut l = DraftLine::new();
        l.quantity = "".into();
        l.unit_price = "".into();
        assert!(!l.needs_description());
    }

    #[test]
    fn line_with_a_description_does_not_need_one() {
        let mut l = DraftLine::new();
        l.description = "Consulting".into();
        l.quantity = "".into();
        l.unit_price = "100".into();
        assert!(!l.needs_description());
    }

    #[test]
    fn negative_lines_reduce_the_preview_total() {
        // A discount line is legitimate and must subtract.
        let mut l = DraftLine::new();
        l.unit_price = "-25".into();
        assert_eq!(l.preview_total(), Decimal::from(-25));
    }

    /// The quote PDF action goes through the shared
    /// `DownloadButton` (the same component the invoice detail page uses),
    /// not a hand-rolled fetch/preview/save flow, and its `preview` prop and
    /// label both read the same `previewable` flag so they cannot regress to
    /// disagreeing with each other. The tab-open/close and fetch-gate
    /// behavior this used to duplicate is covered by `download_button.rs`'s
    /// own tests now that there is only one copy of it.
    #[test]
    fn pdf_action_uses_the_shared_download_button_wired_to_previewable() {
        let page = include_str!("quotes.rs")
            .split("#[cfg(test)]")
            .next()
            .expect("the page has source before its tests");
        assert!(
            page.contains("let previewable = status::allows_content_edit(&st);"),
            "the preview decision must come from the server's own editability rule"
        );
        assert!(
            page.contains("crate::components::DownloadButton {"),
            "the quote PDF action must call the shared DownloadButton component"
        );
        assert!(
            page.contains(
                "label: if previewable { \"Preview PDF\".to_string() } else { \"Download PDF\".to_string() },"
            ),
            "the button's label must follow `previewable`"
        );
        assert!(
            page.contains("preview: previewable,"),
            "the DownloadButton's preview prop must follow the same `previewable` flag as the label"
        );
    }
}

/// What a customer reads on their own quote.
#[cfg(test)]
mod customer_quote_tests {
    use super::{customer_decision_prompt, customer_quote_status_line};

    /// Accepting names the quote and the money before the press, and says it
    /// is final, because the server records it and the quote leaves `sent`.
    #[test]
    fn accepting_says_what_is_agreed_to_and_that_it_is_final() {
        let prompt = customer_decision_prompt(true, "Q-0042", "$1,200.00");
        assert!(prompt.contains("Q-0042"), "{prompt}");
        assert!(prompt.contains("$1,200.00"), "{prompt}");
        assert!(prompt.contains("cannot be changed"), "{prompt}");
    }

    /// Declining invites a reason, because the MSP's next move depends on it.
    #[test]
    fn declining_invites_a_reason() {
        let prompt = customer_decision_prompt(false, "Q-0042", "$1,200.00");
        assert!(prompt.contains("Q-0042"), "{prompt}");
        assert!(prompt.contains("why"), "{prompt}");
    }

    /// The status line says whether the next move is the customer's, and
    /// names the deadline while there is one.
    #[test]
    fn the_status_line_says_whose_move_it_is() {
        assert_eq!(
            customer_quote_status_line("sent", Some("2026-10-01")),
            "Waiting for your decision. Valid until 2026-10-01."
        );
        assert_eq!(
            customer_quote_status_line("sent", None),
            "Waiting for your decision."
        );
        assert_eq!(
            customer_quote_status_line("accepted", None),
            "You accepted this quote."
        );
        assert!(customer_quote_status_line("expired", None).contains("new one"));
    }

    /// No status a customer can see reads as the internal approval stages,
    /// which are staff vocabulary: a customer only ever sees a sent quote or
    /// the outcome of one.
    #[test]
    fn a_decided_quote_never_says_it_is_waiting() {
        for status in ["accepted", "declined", "expired", "converted"] {
            let line = customer_quote_status_line(status, Some("2026-10-01"));
            assert!(!line.contains("Waiting"), "{status}: {line}");
        }
    }
}

#[cfg(test)]
mod quote_sent_line_tests {
    use super::sent_line;

    /// The quote page's Sent row covers the same four
    /// cases as the invoice page's, because it delegates to the same function.
    /// The date arrives pre-formatted; the shared tests under
    /// `crate::pages::billing::sent_line_tests` cover the formatter itself,
    /// including the late-UTC-evening timezone shift.
    #[test]
    fn email_names_the_method() {
        assert_eq!(
            sent_line(Some("email"), None, Some("Jamie Lee"), Some("Sep 02, 2026"),),
            Some("Emailed on Sep 02, 2026 by Jamie Lee".to_string())
        );
    }

    #[test]
    fn postal_names_the_method() {
        assert_eq!(
            sent_line(Some("postal"), None, None, Some("Sep 02, 2026")),
            Some("Mailed on Sep 02, 2026".to_string())
        );
    }

    #[test]
    fn other_carries_the_note() {
        assert_eq!(
            sent_line(
                Some("other"),
                Some("Handed to the client"),
                None,
                Some("Sep 02, 2026"),
            ),
            Some("Delivered: Handed to the client on Sep 02, 2026".to_string())
        );
    }

    #[test]
    fn no_recorded_method_says_so() {
        assert_eq!(
            sent_line(None, None, None, Some("Sep 02, 2026")),
            Some("Delivery not recorded".to_string())
        );
    }

    #[test]
    fn a_draft_renders_no_row() {
        assert_eq!(sent_line(None, None, None, None), None);
    }
}

#[cfg(test)]
mod readonly_gate_tests {
    /// every staff quote-lifecycle control in
    /// `QuoteDetailBody` must gate on `can_write` in addition to
    /// `can_mutate`, so a ReadOnly caller sees it disabled even while
    /// the server is reachable. The customer-facing Accept / Decline in
    /// `CustomerQuoteView` are a separate auth surface (no staff
    /// `AuthContext`) and are deliberately left untouched. Slices off
    /// this module's own source first, since it quotes the exact
    /// patterns it checks for.
    ///
    /// Unlike the header-level affordances on sibling settings pages,
    /// every one of these six controls renders only inside
    /// `else if let Some(q) = quote.clone()`, which needs
    /// `quote_resource` to resolve to a loaded quote first. A VirtualDom
    /// render harness with no server to answer the fetch either stalls
    /// on "Loading quote..." or lands on the `fetch_failed`
    /// `ContentUnavailable` branch, never the target branch, and this
    /// codebase has no HTTP mock seam to force the happy path. The grep
    /// check below is this file's only coverage for these six controls
    /// until such a seam exists.
    fn code() -> String {
        let src = include_str!("quotes.rs");
        let end = src.find("mod readonly_gate_tests").unwrap();
        src[..end].split_whitespace().collect::<Vec<_>>().join(" ")
    }

    #[test]
    fn readonly_role_disables_every_staff_lifecycle_control() {
        let code = code();
        assert_eq!(
            code.matches("let can_write = crate::hooks::use_auth().read().can_write();")
                .count(),
            1,
            "QuoteDetailBody must read can_write"
        );
        assert_eq!(
            code.matches("disabled: !can_mutate || *busy.read() || !can_write,")
                .count(),
            6,
            "Submit for Approval, Mark approved, Reject, Send to client, \
             Convert to project and Cancel quote must each combine \
             can_mutate with can_write"
        );
        assert_eq!(
            code.matches(
                "let can_edit = status::allows_content_edit(&st) && can_mutate && can_write;"
            )
            .count(),
            1,
            "the Edit link's can_edit predicate must also combine \
             can_mutate with can_write"
        );
    }
}
