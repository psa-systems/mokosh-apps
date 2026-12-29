//! Credit notes: the server's correction path,
//! given a UI.
//!
//! An issued invoice cannot be edited, because the customer holds a copy. A
//! credit note is the only correction the product offers, and until this
//! module it was reachable only by calling the API directly. Three pieces:
//!
//! - the list (`/credit-notes`) and the detail (`/credit-notes/:id`), routed
//!   pages beside the invoice pages;
//! - [`CreditNoteFormModal`], the create form, mounted from the invoice detail
//!   in `billing.rs`, because a credit note is always about one invoice and
//!   the server refuses one without;
//! - the cards the invoice detail shows: the credit notes raised against it.
//!
//! Conventions follow `billing.rs`: page-local `Deserialize` structs with
//! `#[serde(default)]` on every field, money as the server's decimal strings
//! rendered through `format_money_str`, and every rule the server enforces
//! mirrored in the form so it reads as a field error rather than a 400.
//! [`credit_note_math`] holds the arithmetic as pure functions, because the
//! host-side `cargo test --lib` has no browser to drive the form with.
//!
//! The create form also collects a `product_id` per line, but
//! only when the invoice is delegated to QuickBooks (`requires_product_id`),
//! because that provider's dispatch resolves each credited line to an
//! `ItemRef` it refuses the call without. Every other credit
//! note's form is unchanged.

use dioxus::prelude::*;
use rust_decimal::Decimal;
use serde::Deserialize;
use std::str::FromStr;

use crate::components::{
    credit_note_status_badge, use_page_title, Badge, Button, ButtonSize, ButtonVariant, Card,
    DataTable, ErrorBanner, LinkButton, Modal, ModalSize, PageHeader, PickedProduct, ProductPicker,
    Select, SelectOption, Table, TableBody, TableCell, TableEmpty, TableHead, TableHeader,
    TableLoading, TableRow,
};
use crate::utils::money::format_money_str;
use crate::utils::{FormGuard, Paginated, Rule};
use crate::Route;

/// Rows per page for the list.
// SPEC-10.35.10
const PER_PAGE: usize = 25;

/// `CreditNoteResponse`. `lines` is `Some` on `GET /credit-notes/{id}` and
/// `None` on the list rollup, like the invoice.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub(crate) struct RemoteCreditNote {
    pub(crate) id: uuid::Uuid,
    #[serde(default)]
    pub(crate) credit_note_number: String,
    /// The provider that issued this credit note, when the
    /// tenant delegated invoicing, mirroring
    /// `InvoiceDetail::external_provider`. `None` is "Mokosh issued it".
    #[serde(default)]
    pub(crate) external_provider: Option<String>,
    /// The number the CUSTOMER has, same convention as
    /// `InvoiceDetail::external_number`.
    #[serde(default)]
    pub(crate) external_number: Option<String>,
    #[serde(default)]
    pub(crate) company_id: Option<uuid::Uuid>,
    #[serde(default)]
    pub(crate) company_name: Option<String>,
    #[serde(default)]
    pub(crate) invoice_id: Option<uuid::Uuid>,
    #[serde(default)]
    pub(crate) invoice_number: Option<String>,
    #[serde(default)]
    pub(crate) status: String,
    #[serde(default)]
    pub(crate) issue_date: Option<String>,
    #[serde(default)]
    pub(crate) reason: String,
    #[serde(default)]
    pub(crate) subtotal: String,
    #[serde(default)]
    pub(crate) tax_amount: String,
    #[serde(default)]
    pub(crate) total: String,
    #[serde(default)]
    pub(crate) currency: Option<String>,
    #[serde(default)]
    pub(crate) notes: Option<String>,
    #[serde(default)]
    pub(crate) voided_at: Option<String>,
    #[serde(default)]
    pub(crate) lines: Option<Vec<RemoteCreditNoteLine>>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub(crate) struct RemoteCreditNoteLine {
    pub(crate) id: uuid::Uuid,
    #[serde(default)]
    pub(crate) description: String,
    #[serde(default)]
    pub(crate) quantity: String,
    #[serde(default)]
    pub(crate) unit_price: String,
    #[serde(default)]
    pub(crate) total: String,
    /// The catalog product this line credits, when one named
    /// it. Required by the server only on the QuickBooks-delegated path;
    /// `None` on every other credit note.
    #[serde(default)]
    pub(crate) product_id: Option<uuid::Uuid>,
}

/// The slice of `InvoiceResponse` the credit-note detail needs: enough to say
/// what was credited against what, and what is left owing now.
#[derive(Clone, Debug, PartialEq, Deserialize)]
struct RemoteInvoiceBalance {
    #[serde(default)]
    invoice_number: String,
    #[serde(default)]
    status: String,
    #[serde(default)]
    total: String,
    #[serde(default)]
    amount_paid: String,
    #[serde(default)]
    amount_credited: String,
    #[serde(default)]
    balance_due: String,
}

// SPEC-10.36.6
/// Fetch the credit notes raised against one invoice, or `None` when the read
/// failed. An empty list on error let the invoice page say "No
/// credit notes" about an invoice whose notes it never read; the caller now
/// renders the failure.
pub(crate) async fn load_invoice_credit_notes(invoice_id: &str) -> Option<Vec<RemoteCreditNote>> {
    let path = format!("/credit-notes?invoice_id={invoice_id}");
    crate::hooks::fetch::api::get_all_authed::<RemoteCreditNote>(&path)
        .await
        .inspect_err(|e| tracing::error!("credit note load failed for invoice {invoice_id}: {e}"))
        .ok()
}

// ============================================================================
// Arithmetic, kept pure so it can be tested off-web
// ============================================================================

/// The rules the server enforces in `create_credit_note`, mirrored here so the
/// form can refuse before the request is sent. Every function takes the
/// decimal strings the fields hold and answers with the same message shape
/// the field would show.
pub(crate) mod credit_note_math {
    use rust_decimal::Decimal;
    use std::str::FromStr;

    /// What can still be credited: the invoice total less what is already
    /// credited. Deliberately NOT less what has been paid, matching the
    /// server: a paid invoice can be credited in full, which is exactly the
    /// case where the customer is owed money back. `None` when either number
    /// does not parse, which the caller reports rather than treating as zero.
    pub(crate) fn remaining_to_credit(
        invoice_total: &str,
        amount_credited: &str,
    ) -> Option<Decimal> {
        // SPEC-10.36.1
        let total = Decimal::from_str(invoice_total.trim()).ok()?;
        let credited = Decimal::from_str(amount_credited.trim()).ok()?;
        Some((total - credited).max(Decimal::ZERO))
    }

    /// A line's amount, or `None` when either field is not a positive number.
    /// Strictly positive on both, as the server requires: the document as a
    /// whole is the credit, so a negative or zero line inside it is a charge
    /// hidden in a credit.
    pub(crate) fn line_amount(quantity: &str, unit_price: &str) -> Option<Decimal> {
        // SPEC-10.36.2
        let qty = Decimal::from_str(quantity.trim()).ok()?;
        let price = Decimal::from_str(unit_price.trim()).ok()?;
        if qty <= Decimal::ZERO || price <= Decimal::ZERO {
            return None;
        }
        Some(qty * price)
    }

    /// Subtotal over lines that parse. A line that does not parse contributes
    /// nothing here and is reported on its own field by the form.
    pub(crate) fn subtotal(lines: &[(String, String)]) -> Decimal {
        // SPEC-10.36.3
        lines.iter().filter_map(|(q, p)| line_amount(q, p)).sum()
    }

    /// The tax field: blank is zero, anything else must parse and not be
    /// negative. `Err` carries the message the field shows.
    pub(crate) fn tax(raw: &str) -> Result<Decimal, String> {
        // SPEC-10.36.4
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Ok(Decimal::ZERO);
        }
        let value = Decimal::from_str(trimmed).map_err(|_| "Tax must be a number".to_string())?;
        if value < Decimal::ZERO {
            return Err("Tax cannot be negative".to_string());
        }
        Ok(value)
    }

    /// Why the document as a whole cannot be sent, if it cannot. The two
    /// document-level rules the server has beyond the per-field ones: a
    /// credit note must credit something, and not more than is left.
    pub(crate) fn document_error(total: Decimal, remaining: Decimal) -> Option<String> {
        // SPEC-10.36.5
        if total <= Decimal::ZERO {
            return Some("A credit note must credit something: add at least one line with a positive amount.".to_string());
        }
        if total > remaining {
            return Some(format!(
                "This credit note comes to {} but only {} is left to credit on this invoice.",
                crate::utils::money::format_money(total),
                crate::utils::money::format_money(remaining)
            ));
        }
        None
    }
}

// ============================================================================
// List
// ============================================================================

/// Credit note list page. GET `/credit-notes` with an optional status filter,
/// server-paginated. Finance-gated like every billing page.
#[component]
pub fn CreditNoteListPage() -> Element {
    let auth = crate::hooks::use_auth();
    let has_finance = auth
        .read()
        .user
        .as_ref()
        .map(|u| u.role.can_manage_billing())
        .unwrap_or(false);

    // SPEC-10.35.1
    use_page_title("Credit Notes");
    if !has_finance {
        return rsx! { crate::pages::billing::NoFinancePermission { title: "Credit Notes" } };
    }

    rsx! { CreditNoteListBody {} }
}

#[component]
fn CreditNoteListBody() -> Element {
    let mut status_filter = use_signal(String::new);
    let mut page = use_signal(|| 1usize);

    // SPEC-10.35.3
    let status_options = vec![
        SelectOption::new("", "All Statuses"),
        SelectOption::new("issued", "Issued"),
        SelectOption::new("void", "Void"),
    ];

    let status_text = status_filter.read().clone();
    let current_page = (*page.read()).max(1);

    let status_for_resource = status_text.clone();
    let notes_resource = use_resource(move || {
        let status = status_for_resource.clone();
        async move {
            let _gen = crate::hooks::fetch::active_tenant_generation();
            // Subscribe to reachability so the list auto-refetches
            // the instant the server comes back.
            let _reachable = crate::hooks::use_server_reachable();
            // SPEC-10.35.2: a missing token returns None here with no log.
            // A missing token is a load failure with a log line,
            // like every other one in this list.
            let Some(token) = crate::hooks::fetch::api::current_access_token() else {
                tracing::error!("credit note list load failed: no access token");
                return None;
            };
            let mut path = format!("/credit-notes?page={current_page}&per_page={PER_PAGE}");
            if !status.is_empty() {
                path.push_str(&format!("&status={status}"));
            }
            crate::hooks::fetch::api::get_with_auth::<Paginated<RemoteCreditNote>>(&path, &token)
                .await
                .inspect_err(|e| tracing::error!("credit note list load failed: {e}"))
                .ok()
        }
    });

    let snap = notes_resource.read_unchecked();
    let is_loading = snap.is_none();
    let fetch_failed = matches!(*snap, Some(None));
    let (rows, total): (Vec<RemoteCreditNote>, u64) = match &*snap {
        Some(Some(resp)) => (resp.data.clone(), resp.meta.total),
        _ => (Vec::new(), 0),
    };

    // SPEC-10.35.9
    // A failed load while the server is flagged down is an outage,
    // not an empty list.
    let reachable = crate::hooks::use_server_reachable();
    if fetch_failed && !reachable {
        return rsx! {
            crate::components::ContentUnavailable { title: "Credit Notes".to_string() }
        };
    }

    let filtered = !status_text.is_empty();

    rsx! {
        PageHeader {
            title: "Credit Notes",
            // SPEC-10.35.4
            subtitle: "Corrections issued against sent invoices",
            actions: rsx! {
                LinkButton {
                    to: Route::InvoiceList {}, variant: ButtonVariant::Secondary, "Invoices" }
            },
        }

        // No "New credit note" here on purpose: a credit note is raised from
        // the invoice it corrects, on that invoice's page, because the server
        // refuses one without an invoice and choosing the invoice is the form.
        p { class: "mb-4 text-sm text-muted",
            "To raise a credit note, open the sent invoice it corrects and choose Create Credit Note."
        }

        Card { class: "mb-4",
            div { class: "grid grid-cols-1 gap-4 sm:grid-cols-3",
                Select {
                    name: "credit_note_status",
                    label: "Status",
                    options: status_options,
                    value: status_text.clone(),
                    onchange: move |e: FormEvent| {
                        status_filter.set(e.value());
                        page.set(1);
                    },
                }
            }
        }

        if fetch_failed {
            ErrorBanner { class: "mb-3", "Could not load credit notes. Refresh the page to retry." }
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
                        // SPEC-10.35.5
                        TableHeader { "Number" }
                        TableHeader { "Invoice" }
                        TableHeader { "Date" }
                        TableHeader { "Reason" }
                        TableHeader { class: "text-right", "Total" }
                        TableHeader { "Status" }
                    }
                }
                if is_loading {
                    // SPEC-10.35.8
                    TableLoading { columns: 6, rows: 5 }
                } else if rows.is_empty() {
                    if filtered {
                        TableEmpty {
                            columns: 6,
                            message: "No credit notes match this filter.".to_string(),
                        }
                    } else {
                        TableEmpty {
                            columns: 6,
                            title: "No credit notes yet".to_string(),
                            description: "A credit note corrects an invoice that has already been sent. Open that invoice to raise one.".to_string(),
                            actions: rsx! {
                                LinkButton {
                                    to: Route::InvoiceList {}, variant: ButtonVariant::Primary, "Go to Invoices" }
                            },
                        }
                    }
                } else {
                    TableBody {
                        for note in rows.iter().cloned() {
                            CreditNoteRow { key: "{note.id}", note }
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn CreditNoteRow(note: RemoteCreditNote) -> Element {
    let (status_variant, status_label) = credit_note_status_badge(&note.status);
    let navigator = use_navigator();
    let id = note.id.to_string();
    let id_for_click = id.clone();
    let invoice_id = note.invoice_id.map(|i| i.to_string());
    let invoice_number = note.invoice_number.clone().unwrap_or_default();
    let date = note.issue_date.clone().unwrap_or_default();
    // SPEC-10.35.6
    let reason = one_line(&note.reason, 80);
    let total = format_money_str(&note.total);

    rsx! {
        TableRow {
            clickable: true,
            onclick: move |_| { navigator.push(Route::CreditNoteDetail { id: id_for_click.clone() }); },
            TableCell {
                Link {
                    to: Route::CreditNoteDetail { id: id.clone() },
                    class: "font-medium text-accent hover:opacity-90",
                    "{note.credit_note_number}"
                }
            }
            TableCell {
                if let Some(iid) = invoice_id.clone() {
                    Link {
                        to: Route::InvoiceDetail { id: iid },
                        class: "text-accent hover:opacity-90",
                        // SPEC-10.35.7
                        // Stop the row navigation so the click lands on the
                        // invoice rather than the credit note.
                        onclick: move |e: MouseEvent| e.stop_propagation(),
                        if invoice_number.is_empty() { "View invoice" } else { "{invoice_number}" }
                    }
                } else {
                    span { class: "text-subtle", "-" }
                }
            }
            TableCell {
                if date.is_empty() {
                    span { class: "text-subtle", "-" }
                } else {
                    time { datetime: "{date}", "{date}" }
                }
            }
            TableCell { class: "max-w-xs",
                span { class: "block truncate", title: "{note.reason}", "{reason}" }
            }
            TableCell { class: "text-right font-medium", "{total}" }
            TableCell { Badge { variant: status_variant, "{status_label}" } }
        }
    }
}

/// `voided_at` as the server sends it (RFC 3339), in the user's own format
/// and zone; the raw string if it does not parse.
fn format_voided_at(raw: &str) -> String {
    match chrono::DateTime::parse_from_rfc3339(raw) {
        Ok(dt) => {
            crate::utils::datetime::format_user_datetime(dt.with_timezone(&chrono::Utc), None)
        }
        Err(_) => raw.to_string(),
    }
}

/// Customer-facing copy constants for the credit-note surface.
/// Lifted out of their rsx! sites so `copy_style_tests` can pin the single-
/// statement MSP-voice shape without a Dioxus render. Each is one statement;
/// no "stays on record and cannot be reinstated" assertion restates the
/// badge's own meaning. See `docs/copy-style.md`.
// SPEC-10.36.7
pub(crate) const VOID_CONFIRM_MESSAGE: &str =
    "Void this credit note? The invoice's balance due goes back up by the credited amount.";
pub(crate) const VOID_BUTTON_TOOLTIP: &str =
    "Voids this credit note and keeps it on record. The invoice's balance due goes back up.";
pub(crate) const VOIDED_NOTE: &str =
    "Voided. The credited amount no longer counts against the invoice.";
pub(crate) const ISSUED_LOCKED_NOTE: &str =
    "Issued and locked. To correct it, void it and raise another.";

/// The first line of a reason, cut to `max` characters for a table cell. The
/// full text is on the cell's `title` and on the detail page.
fn one_line(text: &str, max: usize) -> String {
    // SPEC-10.35.6
    let first = text.lines().next().unwrap_or("").trim();
    if first.chars().count() <= max {
        return first.to_string();
    }
    let cut: String = first.chars().take(max).collect();
    // This cut-off reason is truncated data, ended with three
    // ASCII dots. It is not a rule for UI copy, which uses the U+2026 glyph
    // the ellipsis guard enforces.
    format!("{}...", cut.trim_end())
}

// ============================================================================
// Detail
// ============================================================================

#[derive(Props, Clone, PartialEq)]
pub struct CreditNoteDetailPageProps {
    pub id: String,
}

/// Credit note detail. GET `/credit-notes/{id}` with lines, plus the invoice
/// it corrects so the balance it changed is on the same page.
#[component]
pub fn CreditNoteDetailPage(props: CreditNoteDetailPageProps) -> Element {
    let auth = crate::hooks::use_auth();
    let has_finance = auth
        .read()
        .user
        .as_ref()
        .map(|u| u.role.can_manage_billing())
        .unwrap_or(false);
    // SPEC-10.37.1
    use_page_title("Credit Note");
    if !has_finance {
        return rsx! { crate::pages::billing::NoFinancePermission { title: "Credit Note" } };
    }
    rsx! { CreditNoteDetailBody { id: props.id.clone() } }
}

#[component]
fn CreditNoteDetailBody(id: String) -> Element {
    let id_for_resource = id.clone();
    let mut note_resource = use_resource(move || {
        let id = id_for_resource.clone();
        async move {
            let _gen = crate::hooks::fetch::active_tenant_generation();
            let _reachable = crate::hooks::use_server_reachable();
            crate::hooks::fetch::api::get_authed::<RemoteCreditNote>(&format!("/credit-notes/{id}"))
                .await
                .inspect_err(|e| tracing::error!("credit note detail load failed for {id}: {e}"))
                .ok()
        }
    });

    let snap = note_resource.read_unchecked();
    let note = match &*snap {
        Some(Some(n)) => Some(n.clone()),
        _ => None,
    };
    let invoice_id = note
        .as_ref()
        .and_then(|n| n.invoice_id)
        .map(|i| i.to_string())
        .unwrap_or_default();

    // The corrected invoice, fetched once the note says which one. Restarted
    // alongside the note after a void, so the balance on this page moves.
    // SPEC-10.37.2
    let mut invoice_resource = use_resource(move || {
        // Read note_resource here, inside this resource's own closure, so
        // Dioxus's dependency tracker attaches this resource's subscription
        // to it directly (the same reason active_tenant_generation() is read
        // here rather than above): a read outside this closure subscribes
        // the component to a re-render, not this resource to a re-fetch.
        let invoice_id = match &*note_resource.read_unchecked() {
            Some(Some(n)) => n.invoice_id.map(|i| i.to_string()).unwrap_or_default(),
            _ => String::new(),
        };
        async move {
            if invoice_id.is_empty() {
                return None;
            }
            let _gen = crate::hooks::fetch::active_tenant_generation();
            crate::hooks::fetch::api::get_authed::<RemoteInvoiceBalance>(&format!(
                "/invoices/{invoice_id}"
            ))
            .await
            .inspect_err(|e| {
                tracing::error!("credit note invoice balance load failed for {invoice_id}: {e}")
            })
            .ok()
        }
    });

    let mut busy = use_signal(|| false);
    let mut action_error = use_signal(String::new);
    let mut confirming_void = use_signal(|| false);
    let reachable = crate::hooks::use_server_reachable();
    let can_mutate = crate::hooks::use_can_mutate();
    let can_write = crate::hooks::use_auth().read().can_write();

    // SPEC-10.37.3
    let header_title = match &note {
        Some(n) => format!("Credit Note {}", n.credit_note_number),
        None => "Credit Note".to_string(),
    };
    use_page_title(&header_title);
    // Issued by a provider rather than by Mokosh, same
    // convention as the invoice detail page.
    let delegated_by = note
        .as_ref()
        .and_then(|n| n.external_provider.clone())
        .filter(|p| !p.trim().is_empty());
    let external_number = note
        .as_ref()
        .and_then(|n| n.external_number.clone())
        .filter(|n| !n.trim().is_empty());

    let status = note.as_ref().map(|n| n.status.clone()).unwrap_or_default();
    // Parse against the shared `CreditNoteStatus` vocabulary; an
    // unknown value falls to "not issued", so a mismatched client / server
    // version does not flip "void" into "issued".
    // SPEC-10.37.5
    let is_issued = matches!(
        mokosh_types::billing::CreditNoteStatus::from_str(&status),
        Some(mokosh_types::billing::CreditNoteStatus::Issued)
    );

    let id_for_void = id.clone();
    let on_confirm_void = move |_: ()| {
        if *busy.read() {
            return;
        }
        busy.set(true);
        action_error.set(String::new());
        // SPEC-10.37.8
        let path = format!("/credit-notes/{id_for_void}/void");
        spawn(async move {
            #[cfg(feature = "app")]
            {
                match crate::hooks::fetch::api::post_authed::<serde_json::Value, _>(
                    &path,
                    &serde_json::json!({}),
                )
                .await
                {
                    Ok(_) => {
                        crate::hooks::toast::push_toast(
                            crate::components::AlertType::Success,
                            "Credit note voided",
                        );
                        note_resource.restart();
                        invoice_resource.restart();
                    }
                    Err(err) => action_error.set(format!("Could not void credit note: {err}")),
                }
            }
            busy.set(false);
            confirming_void.set(false);
        });
    };

    let fetch_failed = matches!(*snap, Some(None));
    if fetch_failed && !reachable {
        return rsx! {
            crate::components::ContentUnavailable { title: "Credit Note".to_string() }
        };
    }

    let act_err = action_error.read().clone();
    let invoice_snap = invoice_resource.read_unchecked();
    // With an invoice to load, `Some(None)` is a failed read; it
    // used to read "Loading the invoice" for good.
    let invoice_failed = matches!(&*invoice_snap, Some(None));
    let invoice = match &*invoice_snap {
        Some(Some(inv)) => Some(inv.clone()),
        _ => None,
    };

    rsx! {
        crate::components::ConfirmDialog {
            open: confirming_void(),
            // SPEC-10.37.7
            title: "Void credit note".to_string(),
            // One short question. The side-effect ("balance due
            // goes back up") is the point and stays; the "kept on record
            // and cannot be reinstated" assertion is the restatement the
            // style doc removes. See docs/copy-style.md.
            message: VOID_CONFIRM_MESSAGE.to_string(),
            confirm_text: "Void".to_string(),
            cancel_text: "Cancel".to_string(),
            destructive: true,
            loading: *busy.read(),
            onconfirm: on_confirm_void,
            oncancel: move |_| {
                if !*busy.read() {
                    confirming_void.set(false);
                }
            },
        }
        PageHeader {
            title: "{header_title}",
            subtitle: crate::pages::billing::issued_elsewhere_line(delegated_by.as_deref(), external_number.as_deref()),
            breadcrumbs: rsx! {
                crate::components::Breadcrumbs {
                    items: crate::components::detail_breadcrumbs("Credit Notes", Route::CreditNoteList {}, &header_title),
                }
            },
            actions: rsx! {
                // The shared download control. A credit note is
                // stored at creation and never changes, so this is always the
                // document as issued.
                if let Some(n) = note.as_ref() {
                    crate::components::DownloadButton {
                        // SPEC-10.37.4
                        path: format!("/credit-notes/{id}/pdf"),
                        fallback_name: format!("{}.pdf", n.credit_note_number),
                        what: "the credit note PDF".to_string(),
                        title: "The credit note as it was issued. It was stored when it was created and never changes.".to_string(),
                    }
                }
                if is_issued {
                    Button {
                        variant: ButtonVariant::Danger,
                        loading: *busy.read(),
                        // Block voiding while the server is down or the caller is ReadOnly.
                        disabled: !can_mutate || !can_write,
                        title: if can_mutate {
                            VOID_BUTTON_TOOLTIP.to_string()
                        } else {
                            "Can't void while the server is unreachable".to_string()
                        },
                        onclick: move |_| {
                            if !*busy.read() {
                                confirming_void.set(true);
                            }
                        },
                        "Void"
                    }
                }
            },
        }

        // A credit note is issued or voided, never edited, for the reason the
        // invoice it corrects has no edit: the customer holds a copy of both.
        if let Some(n) = note.as_ref() {
            div {
                class: "mb-3 text-xs text-muted bg-surface-2 border border-line rounded-md px-3 py-2",
                // SPEC-10.37.6
                // One statement per state in the MSP's voice.
                // "Kept on record" and "cannot be reinstated" are
                // explanatory assertions the style doc removes; the
                // badge handles the status itself.
                if matches!(
                    mokosh_types::billing::CreditNoteStatus::from_str(&n.status),
                    Some(mokosh_types::billing::CreditNoteStatus::Void)
                ) {
                    "{VOIDED_NOTE}"
                } else {
                    "{ISSUED_LOCKED_NOTE}"
                }
            }
        }

        if !act_err.is_empty() {
            ErrorBanner { class: "mb-3", "{act_err}" }
        }

        match &*snap {
            None => rsx! { crate::components::DetailSkeleton {} },
            // SPEC-10.37.9
            Some(None) => rsx! {
                Card {
                    div { class: "py-8 text-center",
                        ErrorBanner { class: "mb-3", "Could not load credit note." }
                        Link {
                            to: Route::CreditNoteList {},
                            class: "text-sm text-accent hover:opacity-90",
                            "Back to credit notes"
                        }
                    }
                }
            },
            Some(Some(n)) => {
                let (status_variant, status_label) = credit_note_status_badge(&n.status);
                let lines = n.lines.clone().unwrap_or_default();
                let currency = n.currency.clone().unwrap_or_default();
                let notes = n.notes.clone().unwrap_or_default();
                let issue_date = n.issue_date.clone().unwrap_or_default();
                let voided_at = n.voided_at.clone().unwrap_or_default();
                let subtotal = format_money_str(&n.subtotal);
                let tax_amount = format_money_str(&n.tax_amount);
                let total = format_money_str(&n.total);
                let company_id = n.company_id.map(|c| c.to_string());
                // SPEC-10.37.13
                let company_name = n
                    .company_name
                    .clone()
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| "View company".to_string());
                let invoice_number = n
                    .invoice_number
                    .clone()
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| "View invoice".to_string());
                rsx! {
                    div { class: "grid grid-cols-1 @5xl:grid-cols-3 gap-6",
                        div { class: "@5xl:col-span-2",
                            Card {
                                // SPEC-10.37.10
                                div { class: "flex justify-between mb-8",
                                    div {
                                        // card-heading-allow: the printed document's own title, not the card's label
                                        h2 { class: "text-2xl font-bold text-content", "CREDIT NOTE" }
                                        p { class: "text-muted", "{n.credit_note_number}" }
                                    }
                                    div { class: "text-right",
                                        div { class: "mb-2",
                                            span { class: "text-sm text-muted", "Issue Date: " }
                                            span { class: "font-medium",
                                                if issue_date.is_empty() { "-" } else { time { datetime: "{issue_date}", "{issue_date}" } }
                                            }
                                        }
                                        if !invoice_id.is_empty() {
                                            div {
                                                span { class: "text-sm text-muted", "Corrects: " }
                                                Link {
                                                    to: Route::InvoiceDetail { id: invoice_id.clone() },
                                                    class: "font-medium text-accent hover:opacity-90",
                                                    "{invoice_number}"
                                                }
                                            }
                                        }
                                    }
                                }

                                div { class: "mb-6 text-sm",
                                    h3 { class: "font-medium text-muted mb-1", "Reason" }
                                    p { class: "text-content whitespace-pre-line", "{n.reason}" }
                                }

                                Table {
                                    TableHead {
                                        TableRow {
                                            TableHeader { "Description" }
                                            TableHeader { class: "text-right", "Qty" }
                                            TableHeader { class: "text-right", "Unit Price" }
                                            TableHeader { class: "text-right", "Amount" }
                                        }
                                    }
                                    if lines.is_empty() {
                                        TableEmpty { columns: 4, message: "This credit note has no line items.".to_string() }
                                    } else {
                                        TableBody {
                                            for line in lines.iter().cloned() {
                                                TableRow { key: "{line.id}",
                                                    TableCell { "{line.description}" }
                                                    TableCell { class: "text-right", "{line.quantity}" }
                                                    TableCell { class: "text-right", "{format_money_str(&line.unit_price)}" }
                                                    TableCell { class: "text-right font-medium", "{format_money_str(&line.total)}" }
                                                }
                                            }
                                        }
                                    }
                                }

                                div { class: "mt-8 border-t border-line pt-4",
                                    div { class: "flex justify-end",
                                        div { class: "w-64 space-y-2",
                                            div { class: "flex justify-between",
                                                span { class: "text-muted", "Subtotal" }
                                                span { "{subtotal}" }
                                            }
                                            div { class: "flex justify-between",
                                                span { class: "text-muted", "Tax" }
                                                span { "{tax_amount}" }
                                            }
                                            div { class: "flex justify-between text-lg font-bold pt-2 border-t border-line",
                                                span { "Total credited" }
                                                span { "{total}" }
                                            }
                                        }
                                    }
                                }

                                if !notes.is_empty() {
                                    div { class: "mt-6 text-sm",
                                        h3 { class: "font-medium text-muted mb-1", "Notes" }
                                        p { class: "text-content whitespace-pre-line", "{notes}" }
                                    }
                                }
                            }
                        }

                        div { class: "space-y-6",
                            Card { title: "Status",
                                div { class: "space-y-4",
                                    div { class: "flex justify-between items-center",
                                        span { class: "text-muted", "Status" }
                                        Badge { variant: status_variant, "{status_label}" }
                                    }
                                    div { class: "flex justify-between",
                                        span { class: "text-muted", "Total credited" }
                                        span { class: "text-lg font-bold", "{total}" }
                                    }
                                    // SPEC-10.37.11
                                    if !voided_at.is_empty() {
                                        div { class: "flex justify-between",
                                            span { class: "text-muted", "Voided" }
                                            time { class: "font-medium", datetime: "{voided_at}", "{format_voided_at(&voided_at)}" }
                                        }
                                    }
                                }
                            }

                            // SPEC-10.37.12: a failed invoice load also shows "Loading".
                            // The invoice's balance, on this page, so a void
                            // is seen to do something.
                            Card { title: "Invoice",
                                if let Some(inv) = invoice.as_ref() {
                                    {
                                        let (inv_variant, inv_label) = crate::components::invoice_status_badge(&inv.status);
                                        rsx! {
                                            div { class: "space-y-4",
                                                div { class: "flex justify-between items-center",
                                                    span { class: "text-muted", "Invoice" }
                                                    Link {
                                                        to: Route::InvoiceDetail { id: invoice_id.clone() },
                                                        class: "font-medium text-accent hover:opacity-90",
                                                        "{inv.invoice_number}"
                                                    }
                                                }
                                                div { class: "flex justify-between items-center",
                                                    span { class: "text-muted", "Status" }
                                                    Badge { variant: inv_variant, "{inv_label}" }
                                                }
                                                div { class: "flex justify-between",
                                                    span { class: "text-muted", "Total" }
                                                    span { class: "font-medium", "{format_money_str(&inv.total)}" }
                                                }
                                                div { class: "flex justify-between",
                                                    span { class: "text-muted", "Paid" }
                                                    span { class: "font-medium", "{format_money_str(&inv.amount_paid)}" }
                                                }
                                                div { class: "flex justify-between",
                                                    span { class: "text-muted", "Credited" }
                                                    span { class: "font-medium", "{format_money_str(&inv.amount_credited)}" }
                                                }
                                                div { class: "flex justify-between",
                                                    span { class: "text-muted", "Balance Due" }
                                                    span { class: "text-lg font-bold", "{format_money_str(&inv.balance_due)}" }
                                                }
                                            }
                                        }
                                    }
                                } else if invoice_id.is_empty() {
                                    p { class: "text-sm text-muted", "This credit note is not linked to an invoice." }
                                } else if invoice_failed {
                                    p { class: "text-sm text-red-600 dark:text-red-400", "Could not load the invoice." }
                                } else {
                                    p { class: "text-sm text-muted", "Loading the invoice\u{2026}" }
                                }
                            }

                            Card { title: "Details",
                                dl { class: "space-y-3 text-sm",
                                    if !currency.is_empty() {
                                        div { class: "flex justify-between",
                                            dt { class: "text-muted", "Currency" }
                                            dd { "{currency}" }
                                        }
                                    }
                                    if let Some(cid) = company_id.clone() {
                                        div { class: "flex justify-between",
                                            dt { class: "text-muted", "Company" }
                                            dd {
                                                Link {
                                                    to: Route::CompanyDetail { id: cid.clone() },
                                                    class: "text-accent hover:opacity-90",
                                                    "{company_name}"
                                                }
                                            }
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

// ============================================================================
// Create
// ============================================================================

/// Whether every line of the credit note being created must name a
/// product: true only when the invoice is delegated to QuickBooks, which
/// resolves each credited line to an `ItemRef` it refuses the call
/// without (`invoice_issuer_dispatch.rs`'s
/// `issue_credit_note_in_provider`). A Mokosh-local or Xero-delegated
/// invoice needs none, so its form stays exactly as it was.
fn requires_product_id(invoice_provider: &str) -> bool {
    // SPEC-10.36.8
    invoice_provider.trim() == "quickbooks"
}

/// One line's JSON for the `POST /credit-notes` body. Pulled out of the
/// save handler so the QuickBooks-delegated path is exercised without a
/// browser, the way `bills.rs`'s `category_id` tests exercise its line
/// body.
fn credit_line_json(
    description: &str,
    quantity: &str,
    unit_price: &str,
    product_id: Option<&str>,
    sort_order: i32,
) -> serde_json::Value {
    // SPEC-10.36.9
    serde_json::json!({
        "line_type": "service",
        "product_id": product_id,
        "description": description,
        "quantity": quantity,
        "unit_price": unit_price,
        "sort_order": sort_order,
    })
}

#[derive(Clone, Debug, Default, PartialEq)]
struct CreditLine {
    description: String,
    quantity: String,
    unit_price: String,
    /// The catalog product this line credits, and its name
    /// for the picker's chip. Collected only when `requires_product_id`
    /// says the invoice is QuickBooks-delegated; `None`
    /// otherwise, same as every other credit note's lines.
    product_id: Option<String>,
    product_name: String,
    description_err: String,
    quantity_err: String,
    unit_price_err: String,
    product_err: String,
}

#[derive(Props, Clone, PartialEq)]
pub struct CreditNoteFormModalProps {
    /// The invoice being corrected.
    pub invoice_id: String,
    pub invoice_number: String,
    /// The invoice's decimal strings, as the server sent them.
    pub invoice_total: String,
    pub amount_credited: String,
    /// The invoice's `external_provider` ("quickbooks",
    /// "xero", or empty for Mokosh-issued). Gates the product picker: a
    /// QuickBooks-delegated invoice's lines must each name a product;
    /// every other invoice's form is unchanged.
    #[props(default)]
    pub invoice_provider: String,
    pub onclose: EventHandler<()>,
    /// Fires with the new credit note's id.
    pub oncreated: EventHandler<String>,
}

/// The create form. POST `/credit-notes`, issued the moment it is created:
/// there is no draft state, which is why the button says Issue rather than
/// Save.
#[component]
pub fn CreditNoteFormModal(props: CreditNoteFormModalProps) -> Element {
    let mut reason = use_signal(String::new);
    let mut issue_date = use_signal(String::new);
    let mut tax_amount = use_signal(String::new);
    let mut notes = use_signal(String::new);
    // SPEC-10.38.2
    let mut lines = use_signal(|| vec![CreditLine::default()]);
    let mut saving = use_signal(|| false);
    let mut error = use_signal(String::new);
    let mut reason_err = use_signal(String::new);
    let mut tax_err = use_signal(String::new);
    let can_mutate = crate::hooks::use_can_mutate();
    let can_write = crate::hooks::use_auth().read().can_write();

    let onclose = props.onclose;
    let oncreated = props.oncreated;

    // Everything below re-derives from the signals on each render, so the
    // remaining amount and the live total track the fields as they are typed.
    let remaining =
        credit_note_math::remaining_to_credit(&props.invoice_total, &props.amount_credited);
    let line_pairs: Vec<(String, String)> = lines
        .read()
        .iter()
        .map(|l| (l.quantity.clone(), l.unit_price.clone()))
        .collect();
    let live_subtotal = credit_note_math::subtotal(&line_pairs);
    let live_tax = credit_note_math::tax(&tax_amount.read()).unwrap_or(Decimal::ZERO);
    let live_total = live_subtotal + live_tax;
    // SPEC-10.38.3
    let remaining_label = remaining
        .map(crate::utils::money::format_money)
        .unwrap_or_else(|| "unknown".to_string());
    let over_cap = remaining.map(|r| live_total > r).unwrap_or(false);
    // Gates the product picker and its required-ness. Mirrors
    // the server's own conditional requirement so a
    // Mokosh-local or Xero-delegated invoice's form is unchanged.
    let requires_product = requires_product_id(&props.invoice_provider);

    let invoice_id = props.invoice_id.clone();
    // SPEC-10.38.10
    let handle_save = move |_| {
        if *saving.read() {
            return;
        }
        error.set(String::new());

        let mut guard = FormGuard::new();
        let reason_v = reason.read().trim().to_string();
        // SPEC-10.38.4
        reason_err.set(guard.field(
            "credit_note_reason",
            &reason_v,
            "Reason",
            &[Rule::Required, Rule::MaxLen(2000)],
        ));

        let tax_v = tax_amount.read().trim().to_string();
        // SPEC-10.38.5
        let tax = match credit_note_math::tax(&tax_v) {
            Ok(t) => {
                tax_err.set(String::new());
                t
            }
            Err(msg) => {
                tax_err.set(msg);
                guard.note_invalid(Some("credit_note_tax"));
                Decimal::ZERO
            }
        };

        // Per-line rules, each reported on its own field. Strictly positive
        // on quantity and unit price, which is the server's rule and tighter
        // than the invoice editor's.
        let snapshot = lines.read().clone();
        let mut lines_json = Vec::with_capacity(snapshot.len());
        let mut subtotal = Decimal::ZERO;
        for (idx, line) in snapshot.iter().enumerate() {
            let description = line.description.trim().to_string();
            let quantity = line.quantity.trim().to_string();
            let unit_price = line.unit_price.trim().to_string();
            let description_err = guard.field(
                &format!("credit_line_description_{idx}"),
                &description,
                "Description",
                &[Rule::Required, Rule::MaxLen(1000)],
            );
            let quantity_err = positive_field(
                &mut guard,
                &format!("credit_line_quantity_{idx}"),
                &quantity,
                "Quantity",
            );
            let unit_price_err = positive_field(
                &mut guard,
                &format!("credit_line_unit_price_{idx}"),
                &unit_price,
                "Unit price",
            );
            let product_id = line.product_id.clone();
            // Only a QuickBooks-delegated invoice refuses a
            // line with no product; every other line is
            // unchanged. `note_invalid(None)` because the picker has no
            // per-index DOM id to focus, same as the empty-lines check
            // below.
            // SPEC-10.38.6
            let product_err = if requires_product
                && product_id
                    .as_deref()
                    .map(str::trim)
                    .unwrap_or("")
                    .is_empty()
            {
                guard.note_invalid(None);
                "Choose the product this line credits: QuickBooks requires one on every \
                 credit-note line."
                    .to_string()
            } else {
                String::new()
            };
            {
                let mut w = lines.write();
                w[idx].description_err = description_err;
                w[idx].quantity_err = quantity_err;
                w[idx].unit_price_err = unit_price_err;
                w[idx].product_err = product_err;
            }
            if let Some(amount) = credit_note_math::line_amount(&quantity, &unit_price) {
                subtotal += amount;
            }
            lines_json.push(credit_line_json(
                &description,
                &quantity,
                &unit_price,
                product_id.as_deref(),
                idx as i32,
            ));
        }
        // SPEC-10.38.7
        if snapshot.is_empty() {
            error.set("Add at least one line: a credit note must credit something.".to_string());
            return;
        }
        if guard.blocked() {
            return;
        }
        // SPEC-10.38.8
        if let Some(remaining) = remaining {
            if let Some(msg) = credit_note_math::document_error(subtotal + tax, remaining) {
                error.set(msg);
                return;
            }
        }

        let issue_date_v = issue_date.read().trim().to_string();
        let notes_v = notes.read().trim().to_string();
        // SPEC-10.38.9
        let mut body = serde_json::json!({
            "invoice_id": invoice_id,
            "reason": reason_v,
            "lines": lines_json,
        });
        if !issue_date_v.is_empty() {
            body["issue_date"] = serde_json::Value::String(issue_date_v);
        }
        if !tax_v.is_empty() {
            body["tax_amount"] = serde_json::Value::String(tax_v);
        }
        if !notes_v.is_empty() {
            body["notes"] = serde_json::Value::String(notes_v);
        }

        saving.set(true);
        spawn(async move {
            #[cfg(feature = "app")]
            {
                match crate::hooks::fetch::api::post_authed::<RemoteCreditNote, _>(
                    "/credit-notes",
                    &body,
                )
                .await
                {
                    Ok(created) => {
                        crate::hooks::toast::push_toast(
                            crate::components::AlertType::Success,
                            format!("Credit note {} issued", created.credit_note_number),
                        );
                        oncreated.call(created.id.to_string());
                    }
                    Err(err) => error.set(format!("Could not issue credit note: {err}")),
                }
            }
            saving.set(false);
        });
    };

    let footer = rsx! {
        div { class: "flex-1" }
        Button {
            variant: ButtonVariant::Secondary,
            // SPEC-10.38.1: Cancel is inert while the POST is in flight.
            onclick: move |_| {
                if !*saving.read() {
                    onclose.call(());
                }
            },
            disabled: *saving.read(),
            "Cancel"
        }
        Button {
            variant: ButtonVariant::Primary,
            loading: *saving.read(),
            // Block the save while the server is unreachable or the caller is ReadOnly.
            disabled: !can_mutate || !can_write,
            title: (!can_mutate).then(|| "Can't issue a credit note while the server is unreachable".to_string()),
            onclick: handle_save,
            "Issue Credit Note"
        }
    };

    rsx! {
        Modal {
            open: true,
            // SPEC-10.38.1
            title: format!("Credit Note for Invoice {}", props.invoice_number),
            size: ModalSize::Large,
            // SPEC-10.38.1: backdrop and Esc are inert during save.
            onclose: move |_| {
                if !*saving.read() {
                    onclose.call(());
                }
            },
            footer,
            div { class: "space-y-4",
                if !error.read().is_empty() {
                    ErrorBanner { "{error.read()}" }
                }
                p { class: "text-sm text-muted",
                    // One statement. The Create button already
                    // names the issuance step and the amount field already
                    // says it reduces what the customer owes; the
                    // whole-balance side-effect stays because it is not
                    // obvious.
                    "Crediting the whole balance voids the invoice."
                }
                crate::components::Textarea {
                    name: "credit_note_reason",
                    label: "Reason",
                    placeholder: "Why you are correcting this invoice",
                    required: true,
                    rows: 3,
                    rules: vec![Rule::Required, Rule::MaxLen(2000)],
                    error: reason_err(),
                    value: reason.read().clone(),
                    oninput: move |e: FormEvent| {
                        reason_err.set(String::new());
                        reason.set(e.value());
                    },
                }
                div {
                    div { class: "flex items-center justify-between mb-3",
                        h3 { class: "text-sm font-medium text-content", "Lines to credit" }
                        Button {
                            variant: ButtonVariant::Secondary,
                            size: ButtonSize::Small,
                            onclick: move |_| {
                                lines.write().push(CreditLine::default());
                            },
                            "Add line"
                        }
                    }
                    p { class: "mb-3 text-xs text-subtle",
                        "Enter the amount to credit as a positive number."
                    }
                    // QuickBooks resolves each credited line to
                    // the item it sold, so this is the only path that needs
                    // a product on every line.
                    if requires_product {
                        p { class: "mb-3 text-xs text-subtle",
                            "This invoice is issued through QuickBooks, so every line must name the product it credits."
                        }
                    }
                    if lines.read().is_empty() {
                        p { class: "text-sm text-muted",
                            "No lines. Add at least one before issuing."
                        }
                    }
                    div { class: "space-y-3",
                        for (idx , line) in lines.read().clone().into_iter().enumerate() {
                            div {
                                key: "{idx}",
                                class: "space-y-2 rounded-md border border-line p-3",
                                if requires_product {
                                    div {
                                        ProductPicker {
                                            value: line.product_name.clone(),
                                            selected_id: line.product_id.clone(),
                                            label: "Product",
                                            required: true,
                                            placeholder: "Search the price list\u{2026}",
                                            onselect: move |picked: PickedProduct| {
                                                let mut w = lines.write();
                                                w[idx].product_id = Some(picked.id.clone());
                                                w[idx].product_name = picked.name.clone();
                                                w[idx].product_err = String::new();
                                            },
                                            onclear: move |_| {
                                                let mut w = lines.write();
                                                w[idx].product_id = None;
                                                w[idx].product_name = String::new();
                                            },
                                        }
                                        if !line.product_err.is_empty() {
                                            p { class: "mt-1 text-xs text-red-600 dark:text-red-400",
                                                "{line.product_err}"
                                            }
                                        }
                                    }
                                }
                                div {
                                class: "grid grid-cols-1 gap-3 sm:grid-cols-[1fr_90px_120px_auto] sm:items-end",
                                crate::components::Input {
                                    name: "credit_line_description_{idx}",
                                    label: "Description",
                                    required: true,
                                    maxlength: 1000,
                                    placeholder: "What is being credited",
                                    rules: vec![Rule::Required],
                                    error: line.description_err.clone(),
                                    value: line.description.clone(),
                                    oninput: move |e: FormEvent| {
                                        let mut w = lines.write();
                                        w[idx].description = e.value();
                                        w[idx].description_err = String::new();
                                    },
                                }
                                crate::components::Input {
                                    name: "credit_line_quantity_{idx}",
                                    label: "Qty",
                                    r#type: "number",
                                    required: true,
                                    step: "0.01".to_string(),
                                    min: "0.01".to_string(),
                                    placeholder: "Qty",
                                    error: line.quantity_err.clone(),
                                    value: line.quantity.clone(),
                                    oninput: move |e: FormEvent| {
                                        let mut w = lines.write();
                                        w[idx].quantity = e.value();
                                        w[idx].quantity_err = String::new();
                                    },
                                }
                                crate::components::Input {
                                    name: "credit_line_unit_price_{idx}",
                                    label: "Unit Price",
                                    r#type: "number",
                                    required: true,
                                    step: "0.01".to_string(),
                                    min: "0.01".to_string(),
                                    placeholder: "0.00",
                                    error: line.unit_price_err.clone(),
                                    value: line.unit_price.clone(),
                                    oninput: move |e: FormEvent| {
                                        let mut w = lines.write();
                                        w[idx].unit_price = e.value();
                                        w[idx].unit_price_err = String::new();
                                    },
                                }
                                Button {
                                    variant: ButtonVariant::Ghost,
                                    onclick: move |_| {
                                        // SPEC-10.38.11
                                        lines.write().remove(idx);
                                    },
                                    "Remove"
                                }
                                }
                            }
                        }
                    }
                }
                div { class: "grid grid-cols-1 gap-4 sm:grid-cols-2",
                    crate::components::Input {
                        name: "credit_note_tax",
                        label: "Tax",
                        r#type: "number",
                        step: "0.01".to_string(),
                        min: "0".to_string(),
                        placeholder: "0.00",
                        help: "Optional. The tax you are crediting back.",
                        error: tax_err(),
                        value: tax_amount.read().clone(),
                        oninput: move |e: FormEvent| {
                            tax_err.set(String::new());
                            tax_amount.set(e.value());
                        },
                    }
                    crate::components::DateField {
                        name: "credit_note_issue_date",
                        label: "Issue Date",
                        help: "Defaults to today.",
                        value: issue_date.read().clone(),
                        oninput: move |e: FormEvent| issue_date.set(e.value()),
                    }
                }
                crate::components::Textarea {
                    name: "credit_note_notes",
                    label: "Notes",
                    placeholder: "Optional",
                    rows: 2,
                    value: notes.read().clone(),
                    oninput: move |e: FormEvent| notes.set(e.value()),
                }

                // The cap, beside the live total, so the operator sees the
                // ceiling before pressing Issue rather than in a 400.
                div { class: "border-t border-line pt-4",
                    div { class: "flex justify-end",
                        div { class: "w-72 space-y-2 text-sm",
                            div { class: "flex justify-between",
                                span { class: "text-muted", "Subtotal" }
                                span { "{crate::utils::money::format_money(live_subtotal)}" }
                            }
                            div { class: "flex justify-between",
                                span { class: "text-muted", "Tax" }
                                span { "{crate::utils::money::format_money(live_tax)}" }
                            }
                            div { class: "flex justify-between font-bold pt-2 border-t border-line",
                                span { "Total to credit" }
                                span { class: if over_cap { "text-red-600 dark:text-red-400" } else { "" },
                                    "{crate::utils::money::format_money(live_total)}"
                                }
                            }
                            div { class: "flex justify-between",
                                span { class: "text-muted", "Left on this invoice" }
                                span { "{remaining_label}" }
                            }
                            if over_cap {
                                p { class: "text-xs text-red-600 dark:text-red-400",
                                    "That is more than is left on this invoice."
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

/// A line's quantity or unit price: required, a number, and strictly
/// positive. Reported on the field and blocking the submit, through the same
/// guard as the other fields so the first invalid one is focused.
fn positive_field(guard: &mut FormGuard, id: &str, value: &str, label: &str) -> String {
    // SPEC-10.38.4
    let base = guard.field(
        id,
        value,
        label,
        &[
            Rule::Required,
            Rule::Number {
                min: None,
                max: None,
                max_decimals: None,
            },
        ],
    );
    if !base.is_empty() {
        return base;
    }
    match Decimal::from_str(value) {
        Ok(v) if v > Decimal::ZERO => String::new(),
        _ => {
            guard.note_invalid(Some(id));
            format!("{label} must be greater than zero")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::credit_note_math::*;
    use super::one_line;
    use super::{credit_line_json, requires_product_id};
    use rust_decimal::Decimal;
    use std::str::FromStr;

    fn d(s: &str) -> Decimal {
        Decimal::from_str(s).unwrap()
    }

    /// The server's cap is total minus credited and ignores what was paid: a
    /// paid invoice can still be credited in full.
    #[test]
    fn remaining_ignores_what_was_paid() {
        assert_eq!(remaining_to_credit("100.00", "0"), Some(d("100.00")));
        assert_eq!(remaining_to_credit("100.00", "30.00"), Some(d("70.00")));
        assert_eq!(remaining_to_credit("100.00", "100.00"), Some(Decimal::ZERO));
        // Over-credited cannot happen server-side, but a stale page could
        // show it; clamp rather than offer a negative cap.
        assert_eq!(remaining_to_credit("100.00", "120.00"), Some(Decimal::ZERO));
        assert_eq!(remaining_to_credit("", "0"), None);
        assert_eq!(remaining_to_credit("abc", "0"), None);
    }

    /// Both factors strictly positive, the server's rule: a zero or negative
    /// line is a charge hidden inside a credit.
    #[test]
    fn a_line_must_be_strictly_positive_on_both_sides() {
        assert_eq!(line_amount("2", "10.50"), Some(d("21.00")));
        assert_eq!(line_amount("0", "10"), None);
        assert_eq!(line_amount("1", "0"), None);
        assert_eq!(line_amount("-1", "10"), None);
        assert_eq!(line_amount("1", "-10"), None);
        assert_eq!(line_amount("", "10"), None);
        assert_eq!(line_amount("x", "10"), None);
    }

    #[test]
    fn subtotal_skips_lines_that_do_not_parse() {
        let lines = vec![
            ("1".to_string(), "10".to_string()),
            ("".to_string(), "10".to_string()),
            ("2".to_string(), "2.25".to_string()),
        ];
        assert_eq!(subtotal(&lines), d("14.50"));
    }

    #[test]
    fn tax_is_blank_or_a_non_negative_number() {
        assert_eq!(tax(""), Ok(Decimal::ZERO));
        assert_eq!(tax("  "), Ok(Decimal::ZERO));
        assert_eq!(tax("1.50"), Ok(d("1.50")));
        assert_eq!(tax("0"), Ok(Decimal::ZERO));
        assert!(tax("-1").is_err());
        assert!(tax("abc").is_err());
    }

    /// The two document-level rules: credit something, and not more than is
    /// left. Exactly the remaining amount is allowed, because that is how an
    /// invoice is voided by credit.
    #[test]
    fn the_document_must_credit_something_and_not_more_than_is_left() {
        assert!(document_error(Decimal::ZERO, d("100")).is_some());
        assert!(document_error(d("-5"), d("100")).is_some());
        assert!(document_error(d("100"), d("100")).is_none());
        assert!(document_error(d("50"), d("100")).is_none());
        let over = document_error(d("100.01"), d("100")).expect("over the cap");
        assert!(over.contains("left to credit"), "{over}");
    }

    #[test]
    fn a_reason_is_cut_to_one_line_for_the_table() {
        assert_eq!(one_line("short", 80), "short");
        assert_eq!(one_line("first line\nsecond", 80), "first line");
        let long = "a".repeat(100);
        let cut = one_line(&long, 80);
        // 80 chars of body + "..." suffix = 83.
        assert_eq!(cut.chars().count(), 83);
        assert!(cut.ends_with("..."));
    }

    /// Only the QuickBooks-delegated path needs a product per
    /// line; a Mokosh-local or Xero-delegated invoice does not.
    #[test]
    fn only_quickbooks_requires_a_product_per_line() {
        assert!(requires_product_id("quickbooks"));
        assert!(!requires_product_id("xero"));
        assert!(!requires_product_id(""));
    }

    /// The line-building path the QuickBooks dispatch depends
    /// on. A picked product's id reaches the request body under
    /// `product_id`, the way `bills.rs`'s `category_id` tests assert its
    /// field.
    #[test]
    fn a_picked_product_id_reaches_the_line_body() {
        let body = credit_line_json(
            "Widget",
            "1",
            "10.00",
            Some("11111111-1111-1111-1111-111111111111"),
            0,
        );
        assert_eq!(body["product_id"], "11111111-1111-1111-1111-111111111111");
        assert_eq!(body["description"], "Widget");
    }

    /// A line built with no product sends `null`, which is the shape a
    /// Mokosh-local or Xero-delegated credit note keeps sending.
    #[test]
    fn a_line_with_no_product_sends_null() {
        let body = credit_line_json("Widget", "1", "10.00", None, 0);
        assert!(body["product_id"].is_null());
    }
}

#[cfg(test)]
mod copy_style_tests {
    //! The credit-note copy was rewritten in the MSP's voice, one statement
    //! per line. These pin the shape against the four strings
    //! lifted out of their rsx! sites as module constants, so a future edit
    //! that reintroduces a "cannot be reinstated" assertion or an em-dash
    //! fails fast rather than regressing the admin screen. See
    //! `docs/copy-style.md`.

    use super::{ISSUED_LOCKED_NOTE, VOIDED_NOTE, VOID_BUTTON_TOOLTIP, VOID_CONFIRM_MESSAGE};

    const COPY_STRINGS: &[(&str, &str)] = &[
        ("VOID_CONFIRM_MESSAGE", VOID_CONFIRM_MESSAGE),
        ("VOID_BUTTON_TOOLTIP", VOID_BUTTON_TOOLTIP),
        ("VOIDED_NOTE", VOIDED_NOTE),
        ("ISSUED_LOCKED_NOTE", ISSUED_LOCKED_NOTE),
    ];

    /// Each customer-facing string is ASCII only; the em-dash guard CI step
    /// enforces this at commit time, but a future `format!` that assembled
    /// non-ASCII at runtime would slip past that guard.
    #[test]
    fn credit_note_copy_is_ascii_only() {
        for (name, s) in COPY_STRINGS {
            assert!(s.is_ascii(), "{name}: non-ASCII character: {s:?}");
        }
    }

    /// Each string is one short statement under the 160-char soft ceiling.
    /// The pre-rewrite copy pushed 180+ with the "stays on record and
    /// cannot be reinstated" restatement; a regression hits this guard.
    #[test]
    fn credit_note_copy_is_one_short_statement() {
        for (name, s) in COPY_STRINGS {
            assert!(
                s.len() <= 160,
                "{name} is longer than one short statement ({} chars): {s}",
                s.len()
            );
        }
    }

    /// The specific restatement fragments the first rewrite deleted; a
    /// future edit cannot bring them back without this test failing.
    #[test]
    fn credit_note_copy_carries_no_removed_assertions() {
        const REMOVED: &[&str] = &[
            "cannot be reinstated",
            "stays on record as it was",
            "kept on record and",
        ];
        for (name, s) in COPY_STRINGS {
            for fragment in REMOVED {
                assert!(
                    !s.contains(fragment),
                    "{name} brings back the removed assertion {fragment:?}: {s}"
                );
            }
        }
    }

    /// The void messages speak as the MSP ("we did X") rather than as the
    /// system ("the system did X"); the voided-badge note names the
    /// consequence directly.
    #[test]
    fn credit_note_copy_speaks_as_the_msp() {
        for (name, s) in COPY_STRINGS {
            for third_person in ["the system", "was voided by", "was issued by"] {
                assert!(
                    !s.to_ascii_lowercase().contains(third_person),
                    "{name} reads as the system speaking, not the MSP: {s}"
                );
            }
        }
    }
}

/// The credit-note findings from the specification pass.
#[cfg(test)]
mod credit_note_tests {
    fn head() -> &'static str {
        let src = include_str!("credit_notes.rs");
        &src[..src.find("mod credit_note_tests").expect("this module")]
    }

    #[test]
    fn a_missing_token_is_logged() {
        assert!(
            head().contains(r#"tracing::error!("credit note list load failed: no access token");"#)
        );
    }

    /// Finding 6 is not a defect: UI copy uses the U+2026 glyph repo-wide
    /// (the ellipsis guard). What contradicted it was a comment that stated
    /// the excerpt's three-dot suffix as a rule for all customer copy.
    #[test]
    fn the_excerpt_comment_does_not_claim_a_copy_rule() {
        let head = head();
        assert!(!head.contains("ASCII only in customer-facing copy"));
        assert!(head.contains(r#""Loading the invoice\u{2026}""#));
    }

    /// "Loading the invoice" stayed up for good when the read failed.
    #[test]
    fn a_failed_invoice_read_is_said() {
        let head = head();
        let failed = head
            .find("} else if invoice_failed {")
            .expect("the failure branch");
        let loading = head
            .find(r#""Loading the invoice\u{2026}""#)
            .expect("the loading line");
        assert!(failed < loading);
        assert!(head.contains("Could not load the invoice."));
    }

    /// An invoice page could not tell "no credit notes" from a failed read.
    #[test]
    fn the_invoice_credit_notes_read_keeps_its_failure() {
        assert!(head().contains(
            "pub(crate) async fn load_invoice_credit_notes(invoice_id: &str) -> Option<Vec<RemoteCreditNote>> {"
        ));
        let billing = include_str!("billing.rs");
        assert!(billing.contains("Could not load the credit notes for this invoice."));
    }

    #[test]
    fn the_comment_counts_its_statements() {
        assert!(!head().contains("three independent statements"));
    }
}

#[cfg(test)]
mod readonly_gate_tests {
    /// the Void button in `CreditNoteDetailBody` and the
    /// Issue Credit Note submit in `CreditNoteFormModal` must each gate
    /// on `can_write` in addition to `can_mutate`, so a ReadOnly caller
    /// sees them disabled even while the server is reachable. Slices
    /// off this module's own source first, since it quotes the exact
    /// pattern it checks for.
    fn code() -> String {
        let src = include_str!("credit_notes.rs");
        let end = src.find("mod readonly_gate_tests").unwrap();
        src[..end].split_whitespace().collect::<Vec<_>>().join(" ")
    }

    #[test]
    fn readonly_role_disables_void_and_issue_controls() {
        let code = code();
        assert_eq!(
            code.matches("let can_write = crate::hooks::use_auth().read().can_write();")
                .count(),
            2,
            "CreditNoteDetailBody and CreditNoteFormModal must each read can_write"
        );
        assert_eq!(
            code.matches("disabled: !can_mutate || !can_write,").count(),
            2,
            "the Void button and the Issue Credit Note submit must \
             combine can_mutate with can_write"
        );
    }

    /// Renders `CreditNoteFormModal`'s Issue Credit Note button for a real
    /// `ReadOnly` fixture and asserts the `disabled` attribute actually
    /// lands in the output. The Void button in `CreditNoteDetailBody` is
    /// not covered here: it only renders once its note resource resolves
    /// and `is_issued` is true, which this harness cannot drive without a
    /// live backend, so that control stays on the source-pattern check above.
    mod credit_note_form_modal_render_tests {
        use super::super::CreditNoteFormModal;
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
                CreditNoteFormModal {
                    invoice_id: "33333333-3333-3333-3333-333333333333".to_string(),
                    invoice_number: "INV-1".to_string(),
                    invoice_total: "100.00".to_string(),
                    amount_credited: "0.00".to_string(),
                    onclose: move |_| {},
                    oncreated: move |_: String| {},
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
        fn readonly_caller_sees_issue_button_disabled() {
            let out = render(UserRole::ReadOnly);
            assert!(
                out.contains("disabled=\"true\""),
                "a ReadOnly caller must see the Issue Credit Note button rendered \
                 disabled; got: {out}"
            );
        }

        #[test]
        fn write_capable_caller_sees_issue_button_enabled() {
            let out = render(UserRole::Admin);
            assert!(
                !out.contains("disabled=\"true\""),
                "an Admin caller (server reachable) must not see the Issue Credit \
                 Note button disabled; got: {out}"
            );
        }
    }
}
