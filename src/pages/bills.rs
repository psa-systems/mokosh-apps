//! The payables ledger.
//!
//! A bill is what the MSP owes a vendor: the opposite direction from an
//! invoice, with its own lifecycle (`draft -> approved -> paid`, or
//! `void`). The server has carried the whole thing since Phase B and
//! nothing called it, so no bill could be entered, and the delegation
//! the delegation feature shipped could not be exercised by a human at all.
//!
//! # Minor units, not decimal strings
//!
//! `bills` stores money in `i64` minor units, where `invoices` serialises a
//! decimal string. The form takes what a person types (`50.00`, `1.25`) and
//! converts; the conversion is a pure function with its own tests, because
//! a rounding slip here is a wrong number in somebody's ledger rather than
//! a cosmetic one.
//!
//! # What a delegated bill shows
//!
//! A bill the provider holds carries `external_provider` and
//! `external_bill_id`. The detail page shows both, because that pair is
//! what a reconciliation reads, and the list shows the provider alone: the
//! question there is "which of these are over there", not "what is their
//! id".
//!
//! # Why approve, void and record a payment, and nothing else
//!
//! Approve and void are the two status transitions the server mounts.
//! `paid` is reached by recording payments (`POST /bills/{id}/payments`,
//! until nothing remains, never by a button of its own. A bill
//! cannot be edited after creation, so the page offers no Edit.

use std::collections::HashMap;

/// The vendor a bill names, as shown, plus why when it is the
/// placeholder. "Unknown vendor" alone said nothing about whether the vendor
/// was deleted or the vendor list never loaded; the reason goes on the
/// placeholder where the person can read it.
fn vendor_label(
    names: &HashMap<uuid::Uuid, String>,
    id: uuid::Uuid,
    list_failed: bool,
) -> (String, Option<String>) {
    if let Some(name) = names.get(&id) {
        return (name.clone(), None);
    }
    let shown = "Unknown vendor";
    let why = if list_failed {
        "The vendor list could not be loaded.".to_string()
    } else {
        crate::utils::unresolved("bills.vendor", "vendor", Some(id), shown)
    };
    (shown.to_string(), Some(why))
}

use dioxus::prelude::*;
use serde::Deserialize;
use uuid::Uuid;

use crate::components::{
    use_page_title, Badge, BadgeVariant, Button, ButtonVariant, Card, ConfirmDialog, DataTable,
    ErrorBanner, IconSize, Modal, PageHeader, PlusIcon, Select, SelectOption, StatusBanner, Table,
    TableBody, TableCell, TableEmpty, TableHead, TableHeader, TableLoading, TableRow,
};
use crate::utils::money::format_money_minor;
use crate::utils::url::urlencoding_minimal;
use crate::utils::Paginated;
use crate::Route;

// SPEC-10.30.14
const PER_PAGE: usize = 25;

/// `Bill`, as `GET /bills` and `GET /bills/{id}` serve it.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct RemoteBill {
    pub id: Uuid,
    pub vendor_id: Uuid,
    #[serde(default)]
    pub bill_number: Option<String>,
    #[serde(default)]
    pub issue_date: String,
    #[serde(default)]
    pub due_date: Option<String>,
    #[serde(default)]
    pub currency: String,
    #[serde(default)]
    pub subtotal_minor: i64,
    #[serde(default)]
    pub tax_minor: i64,
    #[serde(default)]
    pub total_minor: i64,
    #[serde(default)]
    pub paid_minor: i64,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub notes: Option<String>,
    /// Who holds this bill, when it was delegated.
    #[serde(default)]
    pub external_provider: Option<String>,
    #[serde(default)]
    pub external_bill_id: Option<String>,
}

/// A deliberate subset of mokosh-server's `expenses::models::BillLine`
/// (`tenant_id`, `bill_id`, `position` and `created_at` are internal and
/// never shown). `asset_id`/`ticket_id` name what the line paid for,
/// added so a caller can state what a line paid for and read it
/// afterwards; `remote_bill_line_round_trips_a_server_fixture` below
/// decodes a fixture carrying the server's full field set so a future
/// field this struct is missing fails that test instead of silently
/// decoding away.
#[derive(Clone, Debug, PartialEq, Deserialize)]
struct RemoteBillLine {
    id: Uuid,
    #[serde(default)]
    category_id: Option<Uuid>,
    #[serde(default)]
    asset_id: Option<Uuid>,
    #[serde(default)]
    ticket_id: Option<Uuid>,
    #[serde(default)]
    description: String,
    #[serde(default)]
    quantity_hundredths: i64,
    #[serde(default)]
    unit_price_minor: i64,
    #[serde(default)]
    tax_minor: i64,
    #[serde(default)]
    total_minor: i64,
}

/// `BillWithLines`, which the server FLATTENS: the bill's own fields sit
/// at the top level with `lines` beside them, not under a `bill` key.
/// Without the flatten here the whole response fails to
/// deserialise and the detail page renders its skeleton forever.
#[derive(Clone, Debug, PartialEq, Deserialize)]
struct RemoteBillWithLines {
    #[serde(flatten)]
    bill: RemoteBill,
    #[serde(default)]
    lines: Vec<RemoteBillLine>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
struct NamedRow {
    id: Uuid,
    #[serde(default)]
    name: String,
    // Retired expense categories still appear in the list response so the
    // detail view can still render their name. Default true keeps older
    // server responses (without the field) in the picker.
    #[serde(default = "crate::utils::default_true")]
    is_active: bool,
}

/// A ticket, offered as a bill line's optional target. Tickets have no
/// single `name` field (see `RemoteTicket` in `tickets.rs`), so this
/// mirrors `time.rs`'s `TicketOption` rather than `NamedRow`.
#[derive(Clone, Debug, PartialEq, Deserialize)]
struct BillLineTicketOption {
    id: Uuid,
    #[serde(default)]
    ticket_number: String,
    #[serde(default)]
    title: String,
}

/// One row of `GET /bills/{id}/payments`. The
/// method is validated server-side against the CHECK set
/// (`check`, `credit_card`, `ach`, `wire`, `cash`, `other`), so the SPA
/// renders whatever came rather than branching on the string.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub(crate) struct RemoteBillPayment {
    pub id: Uuid,
    #[serde(default)]
    pub paid_on: String,
    #[serde(default)]
    pub amount_minor: i64,
    #[serde(default)]
    pub payment_method: String,
    #[serde(default)]
    pub reference: Option<String>,
    #[serde(default)]
    pub notes: Option<String>,
}

/// The list path for a page, a status and a search.
///
/// Each filter is sent only when it is set: the server reads `status` and
/// `q` and ignores neither, so a `status=` or `q=` left on every URL would
/// be a cache key per keystroke for no gain. Blank collapses to absent on
/// this side too, which is what the server does with whitespace.
pub(crate) fn list_path(page: usize, status: &str, q: &str) -> String {
    // SPEC-10.30.2, SPEC-10.30.3
    let mut path = format!("/bills?page={page}&per_page={PER_PAGE}");
    let status = status.trim();
    if !status.is_empty() {
        path.push_str(&format!("&status={status}"));
    }
    let q = q.trim();
    if !q.is_empty() {
        path.push_str(&format!("&q={}", urlencoding_minimal(q)));
    }
    path
}

/// What a person typed as money, in minor units.
///
/// Returns `None` for anything that is not a plain amount with at most two
/// decimals, so the form refuses it rather than truncating somebody's
/// third decimal into a number they did not enter.
pub(crate) fn minor_from_str(raw: &str) -> Option<i64> {
    scaled_from_str(raw, 2)
}

/// What a person typed as a quantity, in hundredths (so `1.25` is 125).
pub(crate) fn hundredths_from_str(raw: &str) -> Option<i64> {
    scaled_from_str(raw, 2)
}

/// Parse a decimal with at most `places` decimals into a scaled integer.
///
/// By hand rather than through `Decimal`: the only inputs are a text field
/// with `type="number"`, the only output is an `i64` the server stores, and
/// a parse that silently accepted `1.239` would put 123 in the ledger and
/// show 1.24 on the screen.
fn scaled_from_str(raw: &str, places: u32) -> Option<i64> {
    // SPEC-10.31.6, SPEC-10.31.7: refuse rather than round or truncate.
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let (sign, digits) = match trimmed.strip_prefix('-') {
        Some(rest) => (-1i64, rest),
        None => (1i64, trimmed),
    };
    let (whole, frac) = match digits.split_once('.') {
        Some((w, f)) => (w, f),
        None => (digits, ""),
    };
    if whole.is_empty() && frac.is_empty() {
        return None;
    }
    if !whole.chars().all(|c| c.is_ascii_digit()) || !frac.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    if frac.chars().count() > places as usize {
        return None;
    }
    let scale = 10i64.pow(places);
    let whole_v: i64 = if whole.is_empty() {
        0
    } else {
        whole.parse().ok()?
    };
    let mut frac_v: i64 = if frac.is_empty() {
        0
    } else {
        frac.parse().ok()?
    };
    // "5" in a two-decimal field is 50 hundredths, not 5.
    for _ in frac.chars().count()..places as usize {
        frac_v *= 10;
    }
    whole_v
        .checked_mul(scale)
        .and_then(|w| w.checked_add(frac_v))
        .map(|v| v * sign)
}

/// The four statuses the server's CHECK allows, with the label the picker
/// shows.
///
/// One list rather than a second copy inside the `Select`: a test asserts
/// `status_badge` gives each of these its own label, so the filter and the
/// column cannot drift apart.
pub(crate) const BILL_STATUSES: &[(&str, &str)] = &[
    // SPEC-10.31.5, SPEC-10.30.5
    ("draft", "Draft"),
    ("approved", "Approved"),
    ("paid", "Paid"),
    ("void", "Void"),
];

/// The badge for one of the four statuses the server's CHECK allows.
///
/// `paid` is green and `approved` is blue: approved is a commitment and
/// paid is a settled one, and a reader scanning the column wants to tell
/// what still needs money from what does not. An unknown status renders as
/// itself in gray rather than being hidden, because a status this build
/// does not know means the server is ahead of it.
pub(crate) fn status_badge(status: &str) -> (String, BadgeVariant) {
    // SPEC-10.31.1, SPEC-10.31.2
    match status {
        "draft" => ("Draft".to_string(), BadgeVariant::Gray),
        "approved" => ("Approved".to_string(), BadgeVariant::Blue),
        "paid" => ("Paid".to_string(), BadgeVariant::Green),
        "void" => ("Void".to_string(), BadgeVariant::Red),
        other => (other.to_string(), BadgeVariant::Gray),
    }
}

/// Which transitions the server accepts from this status.
///
/// `approve` is draft-only and `void` is draft or approved; a paid or void
/// bill is terminal. Pure, so the buttons and the tests read the same rule.
pub(crate) fn can_approve(status: &str) -> bool {
    // SPEC-10.31.3
    status == "draft"
}

pub(crate) fn can_void(status: &str) -> bool {
    // SPEC-10.31.3
    status == "draft" || status == "approved"
}

/// A payment can be recorded only on an `approved` bill.
/// A part-paid bill stays `approved` so this covers both the
/// first-time and the top-up cases; the server returns the remaining
/// balance in the refusal message when an amount is over, so the UI shows
/// the server's message rather than hiding the button.
pub(crate) fn can_record_payment(status: &str) -> bool {
    // SPEC-10.31.4
    status == "approved"
}

/// The payment methods `bill_payments.payment_method` CHECK accepts. In
/// one place so the modal's picker and `check-ui-copy` guards read the
/// same list the server validates against.
pub(crate) const BILL_PAYMENT_METHODS: &[(&str, &str)] = &[
    // SPEC-10.31.8
    ("check", "Check"),
    ("credit_card", "Credit card"),
    ("ach", "ACH"),
    ("wire", "Wire"),
    ("cash", "Cash"),
    ("other", "Other"),
];

#[component]
pub fn BillListPage() -> Element {
    let auth = crate::hooks::use_auth();
    let has_finance = auth
        .read()
        .user
        .as_ref()
        .map(|u| u.role.can_manage_billing())
        .unwrap_or(false);

    use_page_title("Bills");
    // SPEC-10.30.1
    if !has_finance {
        return rsx! { crate::pages::billing::NoFinancePermission { title: "Bills" } };
    }
    rsx! { BillListBody {} }
}

#[component]
fn BillListBody() -> Element {
    let mut page = use_signal(|| 1usize);
    let mut creating = use_signal(|| false);
    let mut status = use_signal(String::new);
    let mut search = use_signal(String::new);

    let current_page = (*page.read()).max(1);
    let status_text = status.read().clone();
    let search_text = search.read().clone();
    // Debounce the search so a burst of keystrokes fires one
    // refetch per pause rather than one per keystroke.
    // SPEC-10.30.4
    let search_debounced = crate::hooks::use_debounced_signal(search, 300);
    let mut resource = use_resource(move || {
        // Read inside the closure so the resource subscribes to the page
        // and the filters itself.
        let path = list_path(
            (*page.read()).max(1),
            &status.read(),
            &search_debounced.read(),
        );
        async move {
            let _gen = crate::hooks::fetch::active_tenant_generation();
            let _reachable = crate::hooks::use_server_reachable();
            crate::hooks::fetch::api::get_authed::<Paginated<RemoteBill>>(&path)
                .await
                .inspect_err(|e| tracing::error!("bill list load failed: {e}"))
                .ok()
        }
    });

    // The list serves `vendor_id`, and a column of uuids answers nothing.
    // SPEC-10.30.6
    let vendors = use_resource(move || async move {
        let _gen = crate::hooks::fetch::active_tenant_generation();
        crate::hooks::fetch::api::get_all_authed::<NamedRow>("/vendors")
            .await
            .inspect_err(|e| tracing::error!("vendor list load failed: {e}"))
            .ok()
    });

    let vendors_failed = matches!(*vendors.read_unchecked(), Some(None));
    let snap = resource.read_unchecked();
    let is_loading = snap.is_none();
    let fetch_failed = matches!(*snap, Some(None));
    let (rows, total): (Vec<RemoteBill>, u64) = match &*snap {
        Some(Some(resp)) => (resp.data.clone(), resp.meta.total),
        _ => (Vec::new(), 0),
    };
    let vendor_names: HashMap<Uuid, String> = vendors
        .read_unchecked()
        .clone()
        .flatten()
        .unwrap_or_default()
        .into_iter()
        .map(|v| (v.id, v.name))
        .collect();

    let reachable = crate::hooks::use_server_reachable();
    let can_mutate = crate::hooks::use_can_mutate();
    let can_write = crate::hooks::use_auth().read().can_write();
    let navigator = use_navigator();
    // SPEC-10.30.12
    if fetch_failed && !reachable {
        return rsx! {
            crate::components::ContentUnavailable { title: "Bills".to_string() }
        };
    }

    // An empty list under a filter is "nothing matches", not "nothing
    // here": the second offers a New Bill button to somebody whose bills
    // are one filter away (the products page makes the same distinction).
    // SPEC-10.30.11
    let filtered = !status_text.trim().is_empty() || !search_text.trim().is_empty();
    // SPEC-10.30.5
    let mut status_options = vec![SelectOption::new("", "All bills")];
    status_options.extend(
        BILL_STATUSES
            .iter()
            .map(|(value, label)| SelectOption::new(value.to_string(), label.to_string())),
    );

    rsx! {
        PageHeader {
            title: "Bills",
            subtitle: "What you owe your vendors",
            actions: rsx! {
                Button {
                    variant: ButtonVariant::Primary,
                    // SPEC-10.30.13
                    disabled: !can_mutate || !can_write,
                    title: (!can_mutate).then(|| "Can't do this while the server is unreachable".to_string()),
                    onclick: move |_| creating.set(true),
                    PlusIcon { size: IconSize::Small, class: "mr-2".to_string() }
                    "New Bill"
                }
            },
        }

        Card { class: "mb-4",
            div { class: "grid grid-cols-1 gap-4 sm:grid-cols-3",
                crate::components::Input {
                    name: "bill_search",
                    label: "Search",
                    r#type: "search",
                    placeholder: "Vendor or their bill number",
                    value: search_text.clone(),
                    oninput: move |e: FormEvent| {
                        search.set(e.value());
                        page.set(1);
                    },
                }
                Select {
                    name: "bill_status",
                    label: "Status",
                    options: status_options,
                    value: status_text.clone(),
                    onchange: move |e: FormEvent| {
                        status.set(e.value());
                        page.set(1);
                    },
                }
            }
        }

        if fetch_failed {
            ErrorBanner { class: "mb-3", "Could not load bills. Refresh the page to retry." }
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
                        // SPEC-10.30.7
                        TableHeader { "Vendor" }
                        TableHeader { "Number" }
                        TableHeader { "Issued" }
                        TableHeader { "Due" }
                        TableHeader { class: "text-right", "Total" }
                        TableHeader { "Status" }
                    }
                }
                if is_loading {
                    // SPEC-10.30.10
                    TableLoading { columns: 6, rows: 4 }
                } else if rows.is_empty() && !fetch_failed && filtered {
                    TableEmpty {
                        columns: 6,
                        message: "No bills match this filter.".to_string(),
                    }
                } else if rows.is_empty() && !fetch_failed {
                    TableEmpty {
                        columns: 6,
                        title: "No bills yet".to_string(),
                        description: "Enter what a vendor billed you, with its lines, and approve it when you have checked it.".to_string(),
                        actions: rsx! {
                            Button {
                                variant: ButtonVariant::Primary,
                                disabled: !can_mutate || !can_write,
                                title: (!can_mutate).then(|| "Can't do this while the server is unreachable".to_string()),
                                onclick: move |_| creating.set(true),
                                PlusIcon { size: IconSize::Small, class: "mr-2".to_string() }
                                "New Bill"
                            }
                        },
                    }
                } else {
                    TableBody {
                        for row in rows.iter().cloned() {
                            {
                                let key = row.id.to_string();
                                let id = row.id;
                                // SPEC-10.30.6
                                let (vendor, vendor_why) =
                                    vendor_label(&vendor_names, row.vendor_id, vendors_failed);
                                let number = row.bill_number.clone().unwrap_or_default();
                                let issued = row.issue_date.clone();
                                let due = row.due_date.clone().unwrap_or_default();
                                let total = format_money_minor(row.total_minor);
                                let (label, tone) = status_badge(&row.status);
                                let provider = row.external_provider.clone();
                                rsx! {
                                    TableRow { key: "{key}", clickable: true,
                                        onclick: move |_| {
                                            navigator.push(Route::BillDetail { id: id.to_string() });
                                        },
                                        TableCell {
                                            // SPEC-10.30.9
                                            // The row navigates, so this cell is the
                                            // keyboard path.
                                            onactivate: move |_| {
                                                navigator.push(Route::BillDetail { id: id.to_string() });
                                            },
                                            // SPEC-10.30.8
                                            span { class: "font-medium text-accent", title: vendor_why, "{vendor}" }
                                            if let Some(p) = provider.clone() {
                                                Badge { variant: BadgeVariant::Purple, class: "ml-2", "In {p}" }
                                            }
                                        }
                                        TableCell {
                                            if number.is_empty() {
                                                span { class: "text-subtle", "-" }
                                            } else {
                                                span { class: "font-mono text-xs", "{number}" }
                                            }
                                        }
                                        TableCell { "{issued}" }
                                        TableCell {
                                            if due.is_empty() {
                                                span { class: "text-subtle", "-" }
                                            } else {
                                                span { "{due}" }
                                            }
                                        }
                                        TableCell { class: "text-right font-medium", "{total}" }
                                        TableCell {
                                            Badge { variant: tone, "{label}" }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }

        if creating() {
            NewBillModal {
                onclose: move |_| creating.set(false),
                onsaved: move |_| {
                    creating.set(false);
                    resource.restart();
                },
            }
        }
    }
}

// ============================================================================
// Create
// ============================================================================

/// One line being entered. Strings, because that is what the fields hold
/// until the body is built and the conversion can refuse.
#[derive(Clone, Debug, PartialEq, Default)]
struct LineDraft {
    description: String,
    category_id: String,
    asset_id: String,
    ticket_id: String,
    quantity: String,
    unit_price: String,
    tax: String,
}

impl LineDraft {
    fn new() -> Self {
        Self {
            quantity: "1".to_string(),
            ..Default::default()
        }
    }
}

/// The `CreateBillRequest` body, or the first reason it cannot be built.
///
/// Pure and fallible together: every number a person typed is converted
/// here, so a refusal names the line and nothing half-converted reaches the
/// server.
pub(crate) fn bill_body(
    vendor_id: &str,
    bill_number: &str,
    issue_date: &str,
    due_date: &str,
    currency: &str,
    notes: &str,
    lines: &[(String, String, String, String, String, String, String)],
) -> Result<serde_json::Value, String> {
    // SPEC-10.32.7
    if vendor_id.trim().is_empty() {
        return Err("Pick the vendor this bill is from.".to_string());
    }
    if issue_date.trim().is_empty() {
        return Err("A bill needs the date it was issued.".to_string());
    }
    let currency = currency.trim().to_uppercase();
    if currency.chars().count() != 3 {
        return Err("Currency is a 3-letter code, like USD.".to_string());
    }
    if lines.is_empty() {
        return Err("A bill needs at least one line.".to_string());
    }
    let mut built = Vec::with_capacity(lines.len());
    for (position, (description, category_id, asset_id, ticket_id, quantity, unit_price, tax)) in
        lines.iter().enumerate()
    {
        // SPEC-10.32.8
        let what = if description.trim().is_empty() {
            format!("Line {}", position + 1)
        } else {
            description.trim().to_string()
        };
        if description.trim().is_empty() {
            return Err(format!("{what} needs a description."));
        }
        let quantity_hundredths = hundredths_from_str(quantity)
            .ok_or_else(|| format!("{what}: quantity is an amount with at most 2 decimals."))?;
        let unit_price_minor = minor_from_str(unit_price)
            .ok_or_else(|| format!("{what}: unit price is an amount with at most 2 decimals."))?;
        // Blank tax is none, which is the common case: most vendor lines on
        // an MSP's bills carry tax on the document and not per line.
        let tax_minor = if tax.trim().is_empty() {
            0
        } else {
            minor_from_str(tax)
                .ok_or_else(|| format!("{what}: tax is an amount with at most 2 decimals."))?
        };
        built.push(serde_json::json!({
            "category_id": if category_id.trim().is_empty() {
                serde_json::Value::Null
            } else {
                serde_json::Value::String(category_id.trim().to_string())
            },
            // SPEC-10.32.8 names only the description; asset/ticket are
            // both optional, matching category_id's null-when-blank
            // handling so a line with neither still creates exactly as
            // it does today.
            "asset_id": if asset_id.trim().is_empty() {
                serde_json::Value::Null
            } else {
                serde_json::Value::String(asset_id.trim().to_string())
            },
            "ticket_id": if ticket_id.trim().is_empty() {
                serde_json::Value::Null
            } else {
                serde_json::Value::String(ticket_id.trim().to_string())
            },
            "description": description.trim(),
            "quantity_hundredths": quantity_hundredths,
            "unit_price_minor": unit_price_minor,
            "tax_minor": tax_minor,
            "position": position as i64,
        }));
    }
    // SPEC-10.32.9
    Ok(serde_json::json!({
        "vendor_id": vendor_id.trim(),
        "bill_number": if bill_number.trim().is_empty() {
            serde_json::Value::Null
        } else {
            serde_json::Value::String(bill_number.trim().to_string())
        },
        "issue_date": issue_date.trim(),
        "due_date": if due_date.trim().is_empty() {
            serde_json::Value::Null
        } else {
            serde_json::Value::String(due_date.trim().to_string())
        },
        "currency": currency,
        "notes": if notes.trim().is_empty() {
            serde_json::Value::Null
        } else {
            serde_json::Value::String(notes.trim().to_string())
        },
        "lines": built,
    }))
}

// A retired category stays reachable through category_names for display
// of an existing line, but a new bill line cannot pick it.
fn active_category_options(rows: &[NamedRow]) -> Vec<SelectOption> {
    let mut options = vec![SelectOption::new("", "No category")];
    options.extend(
        rows.iter()
            .filter(|c| c.is_active)
            .map(|c| SelectOption::new(c.id.to_string(), c.name.clone())),
    );
    options
}

#[derive(Props, Clone, PartialEq)]
struct NewBillModalProps {
    onclose: EventHandler<()>,
    onsaved: EventHandler<()>,
}

#[component]
fn NewBillModal(props: NewBillModalProps) -> Element {
    let mut vendor_id = use_signal(String::new);
    let mut bill_number = use_signal(String::new);
    let mut issue_date = use_signal(String::new);
    let mut due_date = use_signal(String::new);
    // SPEC-10.32.2
    let mut currency = use_signal(|| "USD".to_string());
    let mut notes = use_signal(String::new);
    let mut lines = use_signal(|| vec![LineDraft::new()]);
    let mut saving = use_signal(|| false);
    let mut error = use_signal(String::new);

    let onclose = props.onclose;
    let onsaved = props.onsaved;

    let vendors = use_resource(move || async move {
        crate::hooks::fetch::api::get_all_authed::<NamedRow>("/vendors")
            .await
            .inspect_err(|e| tracing::error!("vendor list load failed: {e}"))
            .ok()
    });
    let categories = use_resource(move || async move {
        crate::hooks::fetch::api::get_all_authed::<NamedRow>("/expense-categories")
            .await
            .inspect_err(|e| tracing::error!("expense category list load failed: {e}"))
            .ok()
    });
    let assets = use_resource(move || async move {
        crate::hooks::fetch::api::get_all_authed::<NamedRow>("/assets")
            .await
            .inspect_err(|e| tracing::error!("asset list load failed: {e}"))
            .ok()
    });
    let tickets = use_resource(move || async move {
        crate::hooks::fetch::api::get_all_authed::<BillLineTicketOption>("/tickets")
            .await
            .inspect_err(|e| tracing::error!("ticket list load failed: {e}"))
            .ok()
    });

    let vendor_rows = vendors
        .read_unchecked()
        .clone()
        .flatten()
        .unwrap_or_default();
    let category_rows = categories
        .read_unchecked()
        .clone()
        .flatten()
        .unwrap_or_default();
    let asset_rows = assets
        .read_unchecked()
        .clone()
        .flatten()
        .unwrap_or_default();
    let ticket_rows = tickets
        .read_unchecked()
        .clone()
        .flatten()
        .unwrap_or_default();

    // SPEC-10.32.3
    let mut vendor_options = vec![SelectOption::new("", "Pick a vendor")];
    vendor_options.extend(
        vendor_rows
            .iter()
            .map(|v| SelectOption::new(v.id.to_string(), v.name.clone())),
    );
    let category_options = active_category_options(&category_rows);
    let mut asset_options = vec![SelectOption::new("", "No asset")];
    asset_options.extend(
        asset_rows
            .iter()
            .map(|a| SelectOption::new(a.id.to_string(), a.name.clone())),
    );
    let mut ticket_options = vec![SelectOption::new("", "No ticket")];
    ticket_options.extend(ticket_rows.iter().map(|t| {
        SelectOption::new(
            t.id.to_string(),
            format!("{}: {}", t.ticket_number, t.title),
        )
    }));

    // What the server will compute, shown while it is typed: a total that
    // only appears after saving is one nobody can check against the paper
    // bill in front of them.
    // SPEC-10.32.5
    let preview: i64 = lines
        .read()
        .iter()
        .map(|l| {
            let q = hundredths_from_str(&l.quantity).unwrap_or(0);
            let p = minor_from_str(&l.unit_price).unwrap_or(0);
            let t = if l.tax.trim().is_empty() {
                0
            } else {
                minor_from_str(&l.tax).unwrap_or(0)
            };
            q.saturating_mul(p) / 100 + t
        })
        .sum();

    let handle_save = move |_| {
        if *saving.read() {
            return;
        }
        error.set(String::new());
        // SPEC-10.32.10
        let drafts: Vec<(String, String, String, String, String, String, String)> = lines
            .read()
            .iter()
            .map(|l| {
                (
                    l.description.clone(),
                    l.category_id.clone(),
                    l.asset_id.clone(),
                    l.ticket_id.clone(),
                    l.quantity.clone(),
                    l.unit_price.clone(),
                    l.tax.clone(),
                )
            })
            .collect();
        let body = match bill_body(
            &vendor_id.read(),
            &bill_number.read(),
            &issue_date.read(),
            &due_date.read(),
            &currency.read(),
            &notes.read(),
            &drafts,
        ) {
            Ok(body) => body,
            Err(message) => {
                error.set(message);
                return;
            }
        };
        saving.set(true);
        spawn(async move {
            #[cfg(feature = "app")]
            {
                match crate::hooks::fetch::api::post_authed::<serde_json::Value, _>("/bills", &body)
                    .await
                {
                    // SPEC-10.32.11
                    Ok(_) => onsaved.call(()),
                    // The delegated path refuses an unmapped vendor and an
                    // unmapped expense category by name, and
                    // that message names the page that fixes it, so it is
                    // shown as it came rather than summarised.
                    Err(err) => error.set(format!("Could not create the bill: {err}")),
                }
            }
            #[cfg(not(feature = "app"))]
            let _ = body;
            saving.set(false);
        });
    };

    rsx! {
        Modal {
            open: true,
            // SPEC-10.32.1
            title: "New Bill".to_string(),
            // SPEC-10.32.10: backdrop, Esc and Cancel are inert while
            // the POST is in flight so the form cannot be torn down
            // under its own save and leave the user guessing whether
            // the bill was written.
            onclose: move |_| {
                if !*saving.read() {
                    onclose.call(());
                }
            },
            footer: rsx! {
                Button {
                    variant: ButtonVariant::Secondary,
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
                    onclick: handle_save,
                    data_testid: "create-bill",
                    "Create Bill"
                }
            },
            div { class: "space-y-4",
                if !error().is_empty() {
                    ErrorBanner { "{error}" }
                }
                div { class: "grid grid-cols-1 gap-4 sm:grid-cols-2",
                    Select {
                        name: "bill_vendor",
                        label: "Vendor",
                        required: true,
                        options: vendor_options,
                        value: vendor_id.read().clone(),
                        onchange: move |e: FormEvent| vendor_id.set(e.value()),
                    }
                    crate::components::Input {
                        name: "bill_number",
                        label: "Their bill number",
                        placeholder: "Optional",
                        // SPEC-10.32.4
                        maxlength: 100,
                        help: "The number on their document, so the two can be matched.",
                        value: bill_number.read().clone(),
                        oninput: move |e: FormEvent| bill_number.set(e.value()),
                    }
                }
                div { class: "grid grid-cols-1 gap-4 sm:grid-cols-3",
                    crate::components::Input {
                        name: "bill_issue_date",
                        label: "Issued",
                        r#type: "date",
                        required: true,
                        value: issue_date.read().clone(),
                        oninput: move |e: FormEvent| issue_date.set(e.value()),
                    }
                    crate::components::Input {
                        name: "bill_due_date",
                        label: "Due",
                        r#type: "date",
                        help: "Blank means they did not say.",
                        value: due_date.read().clone(),
                        oninput: move |e: FormEvent| due_date.set(e.value()),
                    }
                    crate::components::Input {
                        name: "bill_currency",
                        label: "Currency",
                        required: true,
                        maxlength: 3,
                        value: currency.read().clone(),
                        oninput: move |e: FormEvent| currency.set(e.value()),
                    }
                }
                div { class: "space-y-3",
                    div { class: "flex items-center justify-between",
                        p { class: "text-sm font-medium text-content", "Lines" }
                        span { class: "text-sm text-muted", "Total {format_money_minor(preview)}" }
                    }
                    for (index, line) in lines.read().clone().into_iter().enumerate() {
                        div { key: "{index}", class: "grid grid-cols-1 gap-3 rounded-md border border-line p-3 sm:grid-cols-12",
                            div { class: "sm:col-span-4",
                                crate::components::Input {
                                    name: "line_description_{index}",
                                    label: "Description",
                                    required: true,
                                    maxlength: 500,
                                    value: line.description.clone(),
                                    oninput: move |e: FormEvent| {
                                        lines.with_mut(|ls| ls[index].description = e.value());
                                    },
                                }
                            }
                            div { class: "sm:col-span-3",
                                Select {
                                    name: "line_category_{index}",
                                    label: "Category",
                                    options: category_options.clone(),
                                    value: line.category_id.clone(),
                                    onchange: move |e: FormEvent| {
                                        lines.with_mut(|ls| ls[index].category_id = e.value());
                                    },
                                }
                            }
                            div { class: "sm:col-span-1",
                                crate::components::Input {
                                    name: "line_quantity_{index}",
                                    label: "Qty",
                                    r#type: "number",
                                    step: "0.01".to_string(),
                                    min: "0".to_string(),
                                    value: line.quantity.clone(),
                                    oninput: move |e: FormEvent| {
                                        lines.with_mut(|ls| ls[index].quantity = e.value());
                                    },
                                }
                            }
                            div { class: "sm:col-span-2",
                                crate::components::Input {
                                    name: "line_unit_price_{index}",
                                    label: "Unit price",
                                    r#type: "number",
                                    step: "0.01".to_string(),
                                    min: "0".to_string(),
                                    placeholder: "0.00",
                                    value: line.unit_price.clone(),
                                    oninput: move |e: FormEvent| {
                                        lines.with_mut(|ls| ls[index].unit_price = e.value());
                                    },
                                }
                            }
                            div { class: "sm:col-span-2",
                                crate::components::Input {
                                    name: "line_tax_{index}",
                                    label: "Tax",
                                    r#type: "number",
                                    step: "0.01".to_string(),
                                    min: "0".to_string(),
                                    placeholder: "0.00",
                                    value: line.tax.clone(),
                                    oninput: move |e: FormEvent| {
                                        lines.with_mut(|ls| ls[index].tax = e.value());
                                    },
                                }
                            }
                            div { class: "sm:col-span-6",
                                Select {
                                    name: "line_asset_{index}",
                                    label: "Asset",
                                    options: asset_options.clone(),
                                    value: line.asset_id.clone(),
                                    onchange: move |e: FormEvent| {
                                        lines.with_mut(|ls| ls[index].asset_id = e.value());
                                    },
                                }
                            }
                            div { class: "sm:col-span-6",
                                Select {
                                    name: "line_ticket_{index}",
                                    label: "Ticket",
                                    options: ticket_options.clone(),
                                    value: line.ticket_id.clone(),
                                    onchange: move |e: FormEvent| {
                                        lines.with_mut(|ls| ls[index].ticket_id = e.value());
                                    },
                                }
                            }
                        }
                    }
                    div { class: "flex gap-2",
                        Button {
                            variant: ButtonVariant::Secondary,
                            onclick: move |_| lines.with_mut(|ls| ls.push(LineDraft::new())),
                            PlusIcon { size: IconSize::Small, class: "mr-2".to_string() }
                            "Add line"
                        }
                        // SPEC-10.32.6
                        // The server refuses a bill with no lines, so the last
                        // one cannot be removed.
                        if lines.read().len() > 1 {
                            Button {
                                variant: ButtonVariant::Secondary,
                                onclick: move |_| lines.with_mut(|ls| { ls.pop(); }),
                                "Remove last line"
                            }
                        }
                    }
                }
                crate::components::Textarea {
                    name: "bill_notes",
                    label: "Notes",
                    placeholder: "Optional",
                    rows: 2,
                    value: notes.read().clone(),
                    oninput: move |e: FormEvent| notes.set(e.value()),
                }
            }
        }
    }
}

// ============================================================================
// Detail
// ============================================================================

/// Post one lifecycle transition and reload the bill.
///
/// A free function rather than a closure the two buttons share: a closure
/// that captures signals is not `Copy`, so the second button could not have
/// it. The signals themselves are `Copy`, which is what makes this work.
fn fire_transition(
    bill_id: String,
    action: &'static str,
    mut busy: Signal<bool>,
    mut error: Signal<String>,
    mut confirm_void: Signal<bool>,
    mut resource: Resource<Option<RemoteBillWithLines>>,
) {
    // SPEC-10.33.10
    let path = format!("/bills/{bill_id}/{action}");
    busy.set(true);
    error.set(String::new());
    confirm_void.set(false);
    spawn(async move {
        #[cfg(feature = "app")]
        {
            if let Err(e) = crate::hooks::fetch::api::post_authed_no_content(&path).await {
                error.set(format!("Could not {action} the bill: {e}"));
            }
        }
        #[cfg(not(feature = "app"))]
        let _ = path;
        busy.set(false);
        resource.restart();
    });
}

#[component]
pub fn BillDetailPage(id: String) -> Element {
    let auth = crate::hooks::use_auth();
    let has_finance = auth
        .read()
        .user
        .as_ref()
        .map(|u| u.role.can_manage_billing())
        .unwrap_or(false);

    // SPEC-10.33.1
    use_page_title("Bill");
    if !has_finance {
        return rsx! { crate::pages::billing::NoFinancePermission { title: "Bill" } };
    }
    rsx! { BillDetailBody { id } }
}

#[component]
fn BillDetailBody(id: String) -> Element {
    let bill_id = id.clone();
    // Not `mut`: every write goes through `fire_transition`, which takes
    // them by value, and `Signal` is `Copy`.
    let error = use_signal(String::new);
    let busy = use_signal(|| false);
    let mut confirm_void = use_signal(|| false);
    // Record-a-payment modal state; mutated from the button
    // and the modal's own on-saved callback, which refetches both the
    // bill (its `status` and `paid_minor` may have moved) and the
    // payments list.
    let mut recording_payment = use_signal(|| false);

    // SPEC-10.33.2
    let mut resource = use_resource(use_reactive(&bill_id, |bill_id| async move {
        let _gen = crate::hooks::fetch::active_tenant_generation();
        let _reachable = crate::hooks::use_server_reachable();
        crate::hooks::fetch::api::get_authed::<RemoteBillWithLines>(&format!("/bills/{bill_id}"))
            .await
            .inspect_err(|e| tracing::error!("bill load failed: {e}"))
            .ok()
    }));

    // Payment rows beside the lines. A refetch happens when
    // the Record-a-payment modal saves; otherwise this is a one-shot read
    // per visit, like the lines are.
    let mut payments = use_resource(use_reactive(&bill_id, |bill_id| async move {
        let _gen = crate::hooks::fetch::active_tenant_generation();
        let _reachable = crate::hooks::use_server_reachable();
        crate::hooks::fetch::api::get_authed::<Vec<RemoteBillPayment>>(&format!(
            "/bills/{bill_id}/payments"
        ))
        .await
        .inspect_err(|e| tracing::error!("bill payments load failed: {e}"))
        .ok()
    }));

    let vendors = use_resource(move || async move {
        let _gen = crate::hooks::fetch::active_tenant_generation();
        crate::hooks::fetch::api::get_all_authed::<NamedRow>("/vendors")
            .await
            .inspect_err(|e| tracing::error!("vendor list load failed: {e}"))
            .ok()
    });
    let categories = use_resource(move || async move {
        let _gen = crate::hooks::fetch::active_tenant_generation();
        crate::hooks::fetch::api::get_all_authed::<NamedRow>("/expense-categories")
            .await
            .inspect_err(|e| tracing::error!("expense category list load failed: {e}"))
            .ok()
    });
    let assets = use_resource(move || async move {
        let _gen = crate::hooks::fetch::active_tenant_generation();
        crate::hooks::fetch::api::get_all_authed::<NamedRow>("/assets")
            .await
            .inspect_err(|e| tracing::error!("asset list load failed: {e}"))
            .ok()
    });
    let tickets = use_resource(move || async move {
        let _gen = crate::hooks::fetch::active_tenant_generation();
        crate::hooks::fetch::api::get_all_authed::<BillLineTicketOption>("/tickets")
            .await
            .inspect_err(|e| tracing::error!("ticket list load failed: {e}"))
            .ok()
    });

    let snap = resource.read_unchecked().clone();
    // A failed load is `Some(None)`; folding it into `None` left
    // the page on the skeleton for good.
    let load_failed = matches!(snap, Some(None));
    let data = snap.as_ref().and_then(|o| o.as_ref()).cloned();
    let vendors_failed = matches!(*vendors.read_unchecked(), Some(None));
    let vendor_names: HashMap<Uuid, String> = vendors
        .read_unchecked()
        .clone()
        .flatten()
        .unwrap_or_default()
        .into_iter()
        .map(|v| (v.id, v.name))
        .collect();
    let category_names: HashMap<Uuid, String> = categories
        .read_unchecked()
        .clone()
        .flatten()
        .unwrap_or_default()
        .into_iter()
        .map(|c| (c.id, c.name))
        .collect();
    let asset_names: HashMap<Uuid, String> = assets
        .read_unchecked()
        .clone()
        .flatten()
        .unwrap_or_default()
        .into_iter()
        .map(|a| (a.id, a.name))
        .collect();
    let ticket_numbers: HashMap<Uuid, String> = tickets
        .read_unchecked()
        .clone()
        .flatten()
        .unwrap_or_default()
        .into_iter()
        .map(|t| (t.id, t.ticket_number))
        .collect();
    let can_mutate = crate::hooks::use_can_mutate();
    let can_write = crate::hooks::use_auth().read().can_write();

    // SPEC-10.33.8: approve fires with no confirmation; void goes through the dialog.
    let approve_id = bill_id.clone();
    let void_id = bill_id.clone();

    rsx! {
        PageHeader {
            title: "Bill",
            subtitle: "What a vendor billed you, and what has been done with it",
            breadcrumbs: rsx! {
                crate::components::Breadcrumbs {
                    items: crate::components::detail_breadcrumbs("Bills", Route::BillList {}, "Bill"),
                }
            },
        }
        if !error().is_empty() {
            ErrorBanner { class: "mb-4", "{error}" }
        }
        match data {
            // SPEC-10.33.3: a failed load also lands here, with no error shown.
            None if load_failed => rsx! { ErrorBanner { "Could not load this bill." } },
            None => rsx! { crate::components::DetailSkeleton {} },
            Some(loaded) => {
                let bill = loaded.bill.clone();
                let (label, tone) = status_badge(&bill.status);
                // SPEC-10.33.4
                let (vendor, vendor_why) =
                    vendor_label(&vendor_names, bill.vendor_id, vendors_failed);
                let number = bill.bill_number.clone().unwrap_or_default();
                let due = bill.due_date.clone().unwrap_or_default();
                let notes = bill.notes.clone().unwrap_or_default();
                let provider = bill.external_provider.clone();
                let external_id = bill.external_bill_id.clone();
                // SPEC-10.33.6
                let approvable = can_approve(&bill.status) && can_mutate && can_write;
                let voidable = can_void(&bill.status) && can_mutate && can_write;
                let payable = can_record_payment(&bill.status) && can_mutate && can_write;
                let remaining_minor = (bill.total_minor - bill.paid_minor).max(0);
                rsx! {
                    Card {
                        title: vendor.clone(),
                        actions: rsx! { Badge { variant: tone, "{label}" } },
                        div { class: "space-y-4",
                            // SPEC-10.33.5
                            if let Some(why) = vendor_why {
                                p { class: "text-xs text-muted", "{why}" }
                            }
                            if let (Some(p), Some(external)) = (provider.clone(), external_id.clone()) {
                                StatusBanner { tone: crate::components::BannerTone::Info,
                                    "This bill is held in {p} as {external}. It was raised there when it was created here, and that copy is what your accountant reconciles."
                                }
                            }
                            dl { class: "grid grid-cols-1 gap-4 text-sm sm:grid-cols-4",
                                div {
                                    dt { class: "text-muted", "Their number" }
                                    dd { class: "font-medium text-content",
                                        if number.is_empty() { "-" } else { "{number}" }
                                    }
                                }
                                div {
                                    dt { class: "text-muted", "Issued" }
                                    dd { class: "font-medium text-content", "{bill.issue_date}" }
                                }
                                div {
                                    dt { class: "text-muted", "Due" }
                                    dd { class: "font-medium text-content",
                                        if due.is_empty() { "-" } else { "{due}" }
                                    }
                                }
                                div {
                                    dt { class: "text-muted", "Currency" }
                                    dd { class: "font-medium text-content", "{bill.currency}" }
                                }
                            }
                            if !notes.is_empty() {
                                p { class: "text-sm text-muted", "{notes}" }
                            }
                            div { class: "flex gap-2 pt-2",
                                if approvable {
                                    Button {
                                        variant: ButtonVariant::Primary,
                                        loading: busy(),
                                        onclick: move |_| fire_transition(approve_id.clone(), "approve", busy, error, confirm_void, resource),
                                        data_testid: "approve-bill",
                                        "Approve"
                                    }
                                }
                                if voidable {
                                    Button {
                                        variant: ButtonVariant::Danger,
                                        loading: busy(),
                                        onclick: move |_| confirm_void.set(true),
                                        data_testid: "void-bill",
                                        "Void"
                                    }
                                }
                                if payable {
                                    Button {
                                        variant: ButtonVariant::Primary,
                                        loading: busy(),
                                        onclick: move |_| recording_payment.set(true),
                                        data_testid: "record-bill-payment",
                                        "Record a payment"
                                    }
                                }
                            }
                            // SPEC-10.33.7
                            if !approvable && !voidable && !payable {
                                p { class: "text-sm text-muted",
                                    "A paid or voided bill is final here. A correction is a new bill, the way an invoice amendment is a new invoice."
                                }
                            }
                            ConfirmDialog {
                                open: confirm_void(),
                                // SPEC-10.33.9
                                title: "Void this bill?".to_string(),
                                message: "The bill stays on record with its lines and stops counting as owed. It cannot be brought back; enter a new one if it was voided by mistake.".to_string(),
                                confirm_text: "Void".to_string(),
                                destructive: true,
                                loading: busy(),
                                onconfirm: move |_| fire_transition(void_id.clone(), "void", busy, error, confirm_void, resource),
                                oncancel: move |_| confirm_void.set(false),
                            }
                        }
                    }

                    Card { title: "Lines".to_string(), class: "mt-4",
                        Table {
                            TableHead {
                                TableRow {
                                    TableHeader { "Description" }
                                    TableHeader { "Category" }
                                    TableHeader { "Asset" }
                                    TableHeader { "Ticket" }
                                    TableHeader { class: "text-right", "Qty" }
                                    TableHeader { class: "text-right", "Unit price" }
                                    TableHeader { class: "text-right", "Tax" }
                                    TableHeader { class: "text-right", "Total" }
                                }
                            }
                            TableBody {
                                for line in loaded.lines.iter().cloned() {
                                    {
                                        let key = line.id.to_string();
                                        let category = line
                                            .category_id
                                            .and_then(|c| category_names.get(&c).cloned())
                                            .unwrap_or_default();
                                        let asset = line
                                            .asset_id
                                            .and_then(|a| asset_names.get(&a).cloned())
                                            .unwrap_or_default();
                                        let ticket = line
                                            .ticket_id
                                            .and_then(|t| ticket_numbers.get(&t).cloned())
                                            .unwrap_or_default();
                                        // SPEC-10.33.11
                                        let quantity = format!("{:.2}", line.quantity_hundredths as f64 / 100.0);
                                        rsx! {
                                            TableRow { key: "{key}",
                                                TableCell { "{line.description}" }
                                                TableCell {
                                                    if category.is_empty() {
                                                        span { class: "text-subtle", "-" }
                                                    } else {
                                                        span { "{category}" }
                                                    }
                                                }
                                                TableCell {
                                                    if asset.is_empty() {
                                                        span { class: "text-subtle", "-" }
                                                    } else {
                                                        span { "{asset}" }
                                                    }
                                                }
                                                TableCell {
                                                    if ticket.is_empty() {
                                                        span { class: "text-subtle", "-" }
                                                    } else {
                                                        span { "{ticket}" }
                                                    }
                                                }
                                                TableCell { class: "text-right", "{quantity}" }
                                                TableCell { class: "text-right", "{format_money_minor(line.unit_price_minor)}" }
                                                TableCell { class: "text-right", "{format_money_minor(line.tax_minor)}" }
                                                TableCell { class: "text-right font-medium", "{format_money_minor(line.total_minor)}" }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        dl { class: "mt-4 space-y-1 text-sm",
                            div { class: "flex justify-between",
                                dt { class: "text-muted", "Subtotal" }
                                dd { "{format_money_minor(bill.subtotal_minor)}" }
                            }
                            div { class: "flex justify-between",
                                dt { class: "text-muted", "Tax" }
                                dd { "{format_money_minor(bill.tax_minor)}" }
                            }
                            div { class: "flex justify-between font-medium",
                                dt { "Total" }
                                dd { "{format_money_minor(bill.total_minor)}" }
                            }
                            // SPEC-10.33.12
                            if bill.paid_minor > 0 {
                                div { class: "flex justify-between",
                                    dt { class: "text-muted", "Paid" }
                                    dd { "{format_money_minor(bill.paid_minor)}" }
                                }
                                div { class: "flex justify-between font-medium",
                                    dt { "Remaining" }
                                    dd { "{format_money_minor(remaining_minor)}" }
                                }
                            }
                        }
                    }

                    // What has been paid, mirroring the invoice-
                    // side's payments table. Rendered whenever payments
                    // exist; a bill the MSP has not paid yet shows nothing
                    // here, which is the common case.
                    PaymentsCard {
                        payments_handle: payments,
                    }

                    if recording_payment() {
                        RecordPaymentModal {
                            bill_id: bill.id.to_string(),
                            currency: bill.currency.clone(),
                            remaining_minor,
                            onclose: move |_| recording_payment.set(false),
                            onsaved: move |_| {
                                recording_payment.set(false);
                                resource.restart();
                                payments.restart();
                            },
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn PaymentsCard(payments_handle: Resource<Option<Vec<RemoteBillPayment>>>) -> Element {
    let snap = payments_handle.read_unchecked().clone();
    // A failed read rendered nothing, so a bill with payments
    // looked unpaid. Say it could not be loaded instead.
    if matches!(snap, Some(None)) {
        return rsx! {
            Card { title: "Payments".to_string(), class: "mt-4",
                p { class: "text-sm text-red-600 dark:text-red-400", "Could not load the payments for this bill." }
            }
        };
    }
    let data = snap.as_ref().and_then(|o| o.as_ref()).cloned();
    let rows = data.unwrap_or_default();
    // SPEC-10.34.1: a failed payments load also renders nothing here.
    if rows.is_empty() {
        return rsx! {};
    }
    // SPEC-10.34.2
    let method_label = |m: &str| -> String {
        BILL_PAYMENT_METHODS
            .iter()
            .find(|(k, _)| *k == m)
            .map(|(_, label)| (*label).to_string())
            .unwrap_or_else(|| m.to_string())
    };
    rsx! {
        Card { title: "Payments".to_string(), class: "mt-4",
            Table {
                TableHead {
                    TableRow {
                        TableHeader { "Paid on" }
                        TableHeader { "Method" }
                        TableHeader { "Reference" }
                        TableHeader { class: "text-right", "Amount" }
                    }
                }
                TableBody {
                    for p in rows.iter().cloned() {
                        {
                            let key = p.id.to_string();
                            let reference = p.reference.clone().unwrap_or_default();
                            let method = method_label(&p.payment_method);
                            rsx! {
                                TableRow { key: "{key}",
                                    TableCell { "{p.paid_on}" }
                                    TableCell { "{method}" }
                                    TableCell {
                                        if reference.is_empty() {
                                            span { class: "text-subtle", "-" }
                                        } else {
                                            span { "{reference}" }
                                        }
                                    }
                                    TableCell { class: "text-right font-medium",
                                        "{format_money_minor(p.amount_minor)}"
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

#[derive(Props, PartialEq, Clone)]
struct RecordPaymentModalProps {
    bill_id: String,
    currency: String,
    remaining_minor: i64,
    onclose: EventHandler<()>,
    onsaved: EventHandler<()>,
}

#[component]
fn RecordPaymentModal(props: RecordPaymentModalProps) -> Element {
    // SPEC-10.34.4
    let mut paid_on = use_signal(|| {
        chrono::Local::now()
            .date_naive()
            .format("%Y-%m-%d")
            .to_string()
    });
    let mut amount = use_signal(String::new);
    let mut method = use_signal(|| "check".to_string());
    let mut reference = use_signal(String::new);
    let mut notes = use_signal(String::new);
    let mut saving = use_signal(|| false);
    let mut error = use_signal(String::new);

    let onclose = props.onclose;
    let onsaved = props.onsaved;
    let bill_id = props.bill_id.clone();
    let currency = props.currency.clone();
    let remaining_minor = props.remaining_minor;

    let mut method_options = Vec::with_capacity(BILL_PAYMENT_METHODS.len());
    for (value, label) in BILL_PAYMENT_METHODS {
        method_options.push(SelectOption::new(value.to_string(), label.to_string()));
    }

    let handle_save = move |_| {
        if *saving.read() {
            return;
        }
        // SPEC-10.34.8, SPEC-10.34.5
        error.set(String::new());
        let amount_text = amount.read().clone();
        let Some(amount_minor) = minor_from_str(&amount_text) else {
            error.set(format!(
                "Enter an amount in {currency} with up to two decimals (for example 50.00)."
            ));
            return;
        };
        if amount_minor <= 0 {
            error.set("Enter a positive amount.".to_string());
            return;
        }
        let date_text = paid_on.read().clone();
        if date_text.trim().is_empty() {
            error.set("Enter the date you paid.".to_string());
            return;
        }
        // SPEC-10.34.6
        let body = serde_json::json!({
            "paid_on": date_text,
            "amount_minor": amount_minor,
            "payment_method": method.read().clone(),
            "reference": if reference.read().is_empty() { None::<String> } else { Some(reference.read().clone()) },
            "notes": if notes.read().is_empty() { None::<String> } else { Some(notes.read().clone()) },
        });
        let bill_id = bill_id.clone();
        saving.set(true);
        spawn(async move {
            #[cfg(feature = "app")]
            {
                let path = format!("/bills/{bill_id}/payments");
                match crate::hooks::fetch::api::post_authed::<serde_json::Value, _>(&path, &body)
                    .await
                {
                    // The server's refusal reads naming what remains on
                    // an over-payment and naming the voided state on a
                    // void bill; show it as it came rather than reducing
                    // it to "could not save".
                    // SPEC-10.34.7
                    Err(err) => error.set(format!("Could not record the payment: {err}")),
                    Ok(_) => onsaved.call(()),
                }
            }
            #[cfg(not(feature = "app"))]
            {
                let _ = &body;
                let _ = bill_id;
                onsaved.call(());
            }
            saving.set(false);
        });
    };

    rsx! {
        Modal {
            open: true,
            title: "Record a payment".to_string(),
            // SPEC-10.34.3: dismiss paths are inert while the POST is in
            // flight so the user cannot close away a half-written payment.
            onclose: move |_| {
                if !saving() {
                    onclose.call(());
                }
            },
            div { class: "space-y-4",
                if !error().is_empty() {
                    ErrorBanner { "{error}" }
                }
                p { class: "text-sm text-muted",
                    // SPEC-10.34.3
                    "Remaining to pay: "
                    span { class: "font-medium text-content",
                        "{format_money_minor(remaining_minor)} {props.currency}"
                    }
                }
                div { class: "grid grid-cols-1 gap-4 sm:grid-cols-2",
                    label { class: "block",
                        span { class: "text-sm font-medium", "Paid on" }
                        input {
                            r#type: "date",
                            class: "mt-1 block w-full rounded-md border border-line bg-surface px-3 py-2 text-sm text-content",
                            value: "{paid_on}",
                            oninput: move |e| paid_on.set(e.value()),
                        }
                    }
                    label { class: "block",
                        span { class: "text-sm font-medium", "Amount" }
                        input {
                            r#type: "text",
                            inputmode: "decimal",
                            placeholder: "0.00",
                            class: "mt-1 block w-full rounded-md border border-line bg-surface px-3 py-2 text-sm text-content",
                            value: "{amount}",
                            oninput: move |e| amount.set(e.value()),
                        }
                    }
                }
                Select {
                    name: "bill_payment_method",
                    label: "Method",
                    required: true,
                    options: method_options,
                    value: method.read().clone(),
                    onchange: move |e: FormEvent| method.set(e.value()),
                }
                label { class: "block",
                    span { class: "text-sm font-medium", "Reference" }
                    input {
                        r#type: "text",
                        placeholder: "Check number, confirmation code, etc.",
                        class: "mt-1 block w-full rounded-md border border-line bg-surface px-3 py-2 text-sm text-content",
                        value: "{reference}",
                        oninput: move |e| reference.set(e.value()),
                    }
                }
                label { class: "block",
                    span { class: "text-sm font-medium", "Notes" }
                    textarea {
                        rows: "2",
                        class: "mt-1 block w-full rounded-md border border-line bg-surface px-3 py-2 text-sm text-content",
                        value: "{notes}",
                        oninput: move |e| notes.set(e.value()),
                    }
                }
                div { class: "flex justify-end gap-2 pt-2",
                    Button {
                        variant: ButtonVariant::Secondary,
                        onclick: move |_| {
                            if !saving() {
                                onclose.call(());
                            }
                        },
                        disabled: saving(),
                        "Cancel"
                    }
                    Button {
                        variant: ButtonVariant::Primary,
                        loading: saving(),
                        onclick: handle_save,
                        data_testid: "submit-bill-payment",
                        "Record"
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn active_category_options_drop_retired_rows_and_keep_the_empty_sentinel() {
        let rows = vec![
            NamedRow {
                id: Uuid::parse_str("11111111-1111-4111-8111-111111111111").unwrap(),
                name: "Office".to_string(),
                is_active: true,
            },
            NamedRow {
                id: Uuid::parse_str("22222222-2222-4222-8222-222222222222").unwrap(),
                name: "Old travel".to_string(),
                is_active: false,
            },
        ];
        let options = active_category_options(&rows);
        // One sentinel + one active row, retired row omitted.
        assert_eq!(options.len(), 2);
        assert_eq!(options[0].value, "");
        assert_eq!(options[1].value, "11111111-1111-4111-8111-111111111111");
    }

    #[test]
    fn active_category_options_default_to_active_for_older_server_payloads() {
        // An older server returned no is_active field; serde fills in true,
        // so the row stays in the picker instead of vanishing silently.
        let row: NamedRow = serde_json::from_value(serde_json::json!({
            "id": "11111111-1111-4111-8111-111111111111",
            "name": "Office",
        }))
        .unwrap();
        assert!(row.is_active);
    }

    /// Each filter reaches the server, and only when it is set.
    #[test]
    fn the_list_path_carries_only_the_filters_that_are_set() {
        assert_eq!(list_path(1, "", ""), "/bills?page=1&per_page=25");
        assert_eq!(
            list_path(2, "paid", ""),
            "/bills?page=2&per_page=25&status=paid"
        );
        assert_eq!(
            list_path(1, "", " rack co "),
            "/bills?page=1&per_page=25&q=rack%20co",
            "trimmed and encoded"
        );
        assert_eq!(
            list_path(3, "approved", "rack"),
            "/bills?page=3&per_page=25&status=approved&q=rack",
            "both apply together, as the server ANDs them"
        );
        assert_eq!(
            list_path(1, "   ", "   "),
            "/bills?page=1&per_page=25",
            "whitespace is not a filter, which is what the server does with it"
        );
    }

    /// The picker offers exactly the statuses the column can render.
    ///
    /// A value in the picker that `status_badge` does not know would show
    /// the raw string in the column it filtered to, and one missing from
    /// the picker is a status an operator cannot select.
    #[test]
    fn every_filterable_status_has_its_own_badge() {
        for (value, label) in BILL_STATUSES {
            let (rendered, _) = status_badge(value);
            assert_eq!(
                &rendered, label,
                "{value} renders as its own label, not as itself"
            );
        }
        assert_eq!(BILL_STATUSES.len(), 4, "the four the CHECK allows");
    }

    /// Changing a filter goes back to page one.
    ///
    /// Read off the source because the mistake is invisible otherwise: a
    /// filter applied on page three answers an empty page, and the reader
    /// concludes nothing matches.
    #[test]
    fn changing_a_filter_resets_the_page() {
        let src = include_str!("bills.rs");
        let body = &src[src.find("fn BillListBody").expect("the body")
            ..src.find("fn NewBillModal").expect("the modal")];
        for name in ["bill_search", "bill_status"] {
            let at = body
                .find(name)
                .unwrap_or_else(|| panic!("{name} is rendered"));
            let handler = &body[at..];
            let end = handler.find("\n                }").unwrap_or(handler.len());
            assert!(
                handler[..end].contains("page.set(1)"),
                "{name} resets the page"
            );
        }
    }

    /// The detail response is flattened, and this type has to read it
    /// (not nested under a `bill` key).
    ///
    /// A fixture in the server's actual shape rather than a round trip
    /// through our own `Serialize`: the bug was a client struct that
    /// compiled against nothing, and a test that serialises what it then
    /// deserialises would have passed just as happily.
    #[test]
    fn the_detail_response_is_read_flattened() {
        let body = serde_json::json!({
            "id": "11111111-1111-1111-1111-111111111111",
            "tenant_id": "22222222-2222-2222-2222-222222222222",
            "vendor_id": "33333333-3333-3333-3333-333333333333",
            "bill_number": "VEN-7781",
            "issue_date": "2026-10-23",
            "due_date": "2026-11-23",
            "currency": "USD",
            "subtotal_minor": 7000,
            "tax_minor": 0,
            "total_minor": 7000,
            "paid_minor": 0,
            "status": "draft",
            "notes": null,
            "external_provider": "xero",
            "external_bill_id": "0b9b3e1a-5c7d-4a2f-8e6b-1d3f5a7c9e11",
            "created_at": "2026-10-23T00:00:00Z",
            "updated_at": "2026-10-23T00:00:00Z",
            "lines": [{
                "id": "44444444-4444-4444-4444-444444444444",
                "tenant_id": "22222222-2222-2222-2222-222222222222",
                "bill_id": "11111111-1111-1111-1111-111111111111",
                "category_id": null,
                "description": "Rack space",
                "quantity_hundredths": 100,
                "unit_price_minor": 5000,
                "tax_minor": 0,
                "total_minor": 5000,
                "position": 0,
                "created_at": "2026-10-23T00:00:00Z",
            }],
        });
        let loaded: RemoteBillWithLines =
            serde_json::from_value(body).expect("the server's own shape deserialises");
        assert_eq!(loaded.bill.total_minor, 7000);
        assert_eq!(loaded.bill.status, "draft");
        assert_eq!(
            loaded.bill.external_provider.as_deref(),
            Some("xero"),
            "and the delegated pair survives the flatten"
        );
        assert_eq!(loaded.lines.len(), 1);
        assert_eq!(loaded.lines[0].description, "Rack space");
    }

    /// A nested body is NOT what the server sends, so reading one would
    /// mean the flatten had been undone.
    #[test]
    fn a_nested_body_is_not_what_this_type_reads() {
        let nested = serde_json::json!({
            "bill": { "id": "11111111-1111-1111-1111-111111111111" },
            "lines": [],
        });
        assert!(
            serde_json::from_value::<RemoteBillWithLines>(nested).is_err(),
            "a `bill` key is the shape that was removed"
        );
    }

    /// Money a person typed becomes the minor units the server stores.
    ///
    /// The third-decimal case is the one that matters: accepting it would
    /// store a number the screen never showed.
    #[test]
    fn money_converts_to_minor_units_or_is_refused() {
        assert_eq!(minor_from_str("50"), Some(5000));
        assert_eq!(minor_from_str("50.00"), Some(5000));
        assert_eq!(minor_from_str("50.5"), Some(5050), "one decimal is tenths");
        assert_eq!(minor_from_str(" 1234.56 "), Some(123456));
        assert_eq!(minor_from_str(".5"), Some(50));
        assert_eq!(minor_from_str("50.123"), None, "a third decimal is refused");
        assert_eq!(minor_from_str("fifty"), None);
        assert_eq!(minor_from_str(""), None);
        assert_eq!(
            minor_from_str("-5.00"),
            Some(-500),
            "a credit line is signed"
        );
    }

    /// A quantity is hundredths, so 1.25 is 125 and not 1.
    #[test]
    fn a_quantity_is_hundredths() {
        assert_eq!(hundredths_from_str("1"), Some(100));
        assert_eq!(hundredths_from_str("1.25"), Some(125));
        assert_eq!(hundredths_from_str("2.5"), Some(250));
    }

    /// The four statuses the server's CHECK allows each get their own
    /// badge, and an unknown one renders as itself.
    #[test]
    fn every_status_has_a_badge_and_an_unknown_one_shows_itself() {
        assert_eq!(status_badge("draft").0, "Draft");
        assert_eq!(status_badge("approved").0, "Approved");
        assert!(matches!(status_badge("paid").1, BadgeVariant::Green));
        assert!(matches!(status_badge("void").1, BadgeVariant::Red));
        assert_eq!(
            status_badge("partially_paid").0,
            "partially_paid",
            "a status this build does not know means the server is ahead of it"
        );
    }

    /// The transitions offered are the ones the server accepts.
    #[test]
    fn only_the_transitions_the_server_accepts_are_offered() {
        assert!(can_approve("draft"));
        assert!(!can_approve("approved"), "a second approve is a 409");
        assert!(!can_approve("paid"));
        assert!(can_void("draft"));
        assert!(can_void("approved"));
        assert!(!can_void("paid"), "a paid bill is terminal");
        assert!(!can_void("void"));
    }

    /// Record-a-payment is offered only on
    /// `approved`. The server refuses `draft`, `void`, and `paid` for
    /// their own reasons; a part-paid bill stays `approved` so this one
    /// rule covers both the first payment and the top-up.
    #[test]
    fn record_a_payment_only_offered_on_approved() {
        assert!(!can_record_payment("draft"));
        assert!(can_record_payment("approved"));
        assert!(!can_record_payment("paid"), "paid is terminal");
        assert!(!can_record_payment("void"));
        assert!(!can_record_payment("unknown"));
    }

    /// The method list the modal picker exposes is
    /// exactly the server's `bill_payments.payment_method` CHECK set. A
    /// value outside it is a 400 the service names a bad method; keep the
    /// two lists aligned here rather than discovering it at submit time.
    #[test]
    fn bill_payment_methods_match_the_server_check_set() {
        let keys: Vec<&str> = BILL_PAYMENT_METHODS.iter().map(|(k, _)| *k).collect();
        assert_eq!(
            keys,
            vec!["check", "credit_card", "ach", "wire", "cash", "other"]
        );
        // Each method pairs with a human label; a future addition that
        // forgets the display string would break the picker.
        for (_, label) in BILL_PAYMENT_METHODS {
            assert!(!label.is_empty());
        }
    }

    fn one_line() -> Vec<(String, String, String, String, String, String, String)> {
        vec![(
            "Rack space".to_string(),
            String::new(),
            String::new(),
            String::new(),
            "1".to_string(),
            "50.00".to_string(),
            String::new(),
        )]
    }

    #[test]
    fn the_body_matches_create_bill_request() {
        let body = bill_body(
            "11111111-1111-1111-1111-111111111111",
            " VEN-1 ",
            "2026-10-23",
            "",
            "usd",
            "",
            &one_line(),
        )
        .expect("the body builds");
        assert_eq!(body["currency"], "USD", "upper-cased for the server");
        assert_eq!(body["bill_number"], "VEN-1");
        assert!(body["due_date"].is_null(), "blank means they did not say");
        assert!(body["notes"].is_null());
        assert_eq!(body["lines"][0]["quantity_hundredths"], 100);
        assert_eq!(body["lines"][0]["unit_price_minor"], 5000);
        assert_eq!(body["lines"][0]["tax_minor"], 0, "blank tax is none");
        assert_eq!(body["lines"][0]["position"], 0);
        assert!(body["lines"][0]["category_id"].is_null());
    }

    /// Every refusal names what to fix, and none of them reaches the
    /// server.
    #[test]
    fn a_body_that_cannot_be_built_says_which_field() {
        let no_vendor = bill_body("", "", "2026-10-23", "", "USD", "", &one_line()).unwrap_err();
        assert!(no_vendor.contains("vendor"), "{no_vendor}");
        let no_date = bill_body("v", "", "", "", "USD", "", &one_line()).unwrap_err();
        assert!(no_date.contains("date"), "{no_date}");
        let bad_currency = bill_body("v", "", "2026-10-23", "", "US", "", &one_line()).unwrap_err();
        assert!(bad_currency.contains("3-letter"), "{bad_currency}");
        let no_lines = bill_body("v", "", "2026-10-23", "", "USD", "", &[]).unwrap_err();
        assert!(no_lines.contains("at least one line"), "{no_lines}");
        let bad_price = bill_body(
            "v",
            "",
            "2026-10-23",
            "",
            "USD",
            "",
            &[(
                "Rack space".to_string(),
                String::new(),
                String::new(),
                String::new(),
                "1".to_string(),
                "50.123".to_string(),
                String::new(),
            )],
        )
        .unwrap_err();
        assert!(
            bad_price.contains("Rack space") && bad_price.contains("unit price"),
            "the refusal names the line and the field: {bad_price}"
        );
        let no_description = bill_body(
            "v",
            "",
            "2026-10-23",
            "",
            "USD",
            "",
            &[(
                String::new(),
                String::new(),
                String::new(),
                String::new(),
                "1".to_string(),
                "50.00".to_string(),
                String::new(),
            )],
        )
        .unwrap_err();
        assert!(no_description.contains("Line 1"), "{no_description}");
    }

    /// SPEC-10.32.8 names only the description. Neither optional target
    /// is omitted from the refusal path by accident.
    #[test]
    fn a_line_with_neither_asset_nor_ticket_set_still_builds_exactly_as_before() {
        let body = bill_body(
            "11111111-1111-1111-1111-111111111111",
            "",
            "2026-10-23",
            "",
            "USD",
            "",
            &one_line(),
        )
        .expect("the body builds");
        assert!(
            body["lines"][0]["asset_id"].is_null(),
            "left unset, asset_id is omitted from the request body, matching category_id"
        );
        assert!(
            body["lines"][0]["ticket_id"].is_null(),
            "left unset, ticket_id is omitted from the request body, matching category_id"
        );
    }

    /// Mirrors `category_id`'s existing null-when-blank handling: picking
    /// either sends the trimmed id, and whitespace-only input is still
    /// blank.
    #[test]
    fn picking_an_asset_or_ticket_sends_its_trimmed_id() {
        let asset_id = "33333333-3333-3333-3333-333333333333";
        let ticket_id = "44444444-4444-4444-4444-444444444444";
        let body = bill_body(
            "11111111-1111-1111-1111-111111111111",
            "",
            "2026-10-23",
            "",
            "USD",
            "",
            &[(
                "Rack space".to_string(),
                String::new(),
                format!(" {asset_id} "),
                format!(" {ticket_id} "),
                "1".to_string(),
                "50.00".to_string(),
                String::new(),
            )],
        )
        .expect("the body builds");
        assert_eq!(body["lines"][0]["asset_id"], asset_id);
        assert_eq!(body["lines"][0]["ticket_id"], ticket_id);

        let whitespace_only = bill_body(
            "11111111-1111-1111-1111-111111111111",
            "",
            "2026-10-23",
            "",
            "USD",
            "",
            &[(
                "Rack space".to_string(),
                String::new(),
                "  ".to_string(),
                "  ".to_string(),
                "1".to_string(),
                "50.00".to_string(),
                String::new(),
            )],
        )
        .expect("the body builds");
        assert!(whitespace_only["lines"][0]["asset_id"].is_null());
        assert!(whitespace_only["lines"][0]["ticket_id"].is_null());
    }

    /// `RemoteBillLine`'s field set, checked against the server's
    /// `expenses::models::BillLine` (src/modules/expenses/models.rs in
    /// mokosh-server) by round-tripping a fixture carrying that struct's
    /// full, current field set. A field this struct should mirror but
    /// does not would decode away silently without this: the fixture
    /// below is the canary, and extending `BillLine` upstream means
    /// extending this fixture (and `RemoteBillLine`) to match.
    #[test]
    fn remote_bill_line_round_trips_a_server_fixture() {
        let fixture = serde_json::json!({
            "id": "55555555-5555-5555-5555-555555555555",
            "tenant_id": "66666666-6666-6666-6666-666666666666",
            "bill_id": "77777777-7777-7777-7777-777777777777",
            "category_id": "88888888-8888-8888-8888-888888888888",
            "asset_id": "99999999-9999-9999-9999-999999999999",
            "ticket_id": "aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa",
            "description": "Replacement switch",
            "quantity_hundredths": 100,
            "unit_price_minor": 25000,
            "tax_minor": 0,
            "total_minor": 25000,
            "position": 0,
            "created_at": "2026-10-23T00:00:00Z",
        });
        let line: RemoteBillLine =
            serde_json::from_value(fixture).expect("RemoteBillLine must decode the server's shape");
        assert_eq!(
            line.category_id,
            Some("88888888-8888-8888-8888-888888888888".parse().unwrap())
        );
        assert_eq!(
            line.asset_id,
            Some("99999999-9999-9999-9999-999999999999".parse().unwrap())
        );
        assert_eq!(
            line.ticket_id,
            Some("aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa".parse().unwrap())
        );
    }

    /// The same fixture shape with neither target set, proving a line
    /// with neither renders exactly as it did before this change.
    #[test]
    fn remote_bill_line_with_neither_target_decodes_to_none() {
        let fixture = serde_json::json!({
            "id": "55555555-5555-5555-5555-555555555555",
            "tenant_id": "66666666-6666-6666-6666-666666666666",
            "bill_id": "77777777-7777-7777-7777-777777777777",
            "category_id": null,
            "asset_id": null,
            "ticket_id": null,
            "description": "Rack space",
            "quantity_hundredths": 100,
            "unit_price_minor": 5000,
            "tax_minor": 0,
            "total_minor": 5000,
            "position": 0,
            "created_at": "2026-10-23T00:00:00Z",
        });
        let line: RemoteBillLine =
            serde_json::from_value(fixture).expect("RemoteBillLine must decode the server's shape");
        assert_eq!(line.asset_id, None);
        assert_eq!(line.ticket_id, None);
    }
}

/// The bills findings from the specification pass.
#[cfg(test)]
mod bill_finding_tests {
    use super::vendor_label;
    use std::collections::HashMap;

    fn head() -> &'static str {
        let src = include_str!("bills.rs");
        &src[..src.find("mod bill_finding_tests").expect("this module")]
    }

    /// A failed bill load kept the skeleton up for good.
    #[test]
    fn a_failed_bill_load_is_said() {
        let head = head();
        assert!(head.contains("let load_failed = matches!(snap, Some(None));"));
        assert!(head.contains(
            r#"None if load_failed => rsx! { ErrorBanner { "Could not load this bill." } },"#
        ));
    }

    /// "Unknown vendor" said nothing about why.
    #[test]
    fn an_unknown_vendor_says_why() {
        let id = uuid::Uuid::new_v4();
        let mut names = HashMap::new();
        assert_eq!(
            vendor_label(&names, id, true),
            (
                "Unknown vendor".to_string(),
                Some("The vendor list could not be loaded.".to_string())
            )
        );
        let (shown, why) = vendor_label(&names, id, false);
        assert_eq!(shown, "Unknown vendor");
        assert!(
            why.expect("a reason").contains(&id.to_string()),
            "names the id"
        );
        names.insert(id, "Acme Supply".to_string());
        assert_eq!(
            vendor_label(&names, id, true),
            ("Acme Supply".to_string(), None)
        );
        assert!(
            head().contains("title: vendor_why,"),
            "the list carries the reason as a tooltip"
        );
    }

    /// A failed payments read rendered nothing, so a paid bill looked unpaid.
    #[test]
    fn a_failed_payments_read_is_said() {
        let head = head();
        let card = &head[head.find("fn PaymentsCard(").expect("the card")..];
        let failed = card
            .find("if matches!(snap, Some(None)) {")
            .expect("the failure branch");
        let empty = card.find("if rows.is_empty() {").expect("the empty branch");
        assert!(failed < empty);
        assert!(card.contains("Could not load the payments for this bill."));
    }

    /// The module doc said recording a payment had no route.
    #[test]
    fn the_module_doc_matches_the_payments_route() {
        let head = head();
        assert!(!head.contains("which has no route yet"));
        assert!(head.contains("`POST /bills/{id}/payments`"));
    }
}

#[cfg(test)]
mod readonly_gate_tests {
    /// the New Bill affordance in `BillListBody`, and the
    /// Approve/Void/Record Payment controls in `BillDetailBody`, must each
    /// gate on `can_write` in addition to `can_mutate`, so a ReadOnly
    /// caller sees them disabled or hidden even while the server is
    /// reachable. Slices off this module's own source first, since it
    /// quotes the exact pattern it checks for.
    fn code() -> String {
        let src = include_str!("bills.rs");
        let end = src.find("mod readonly_gate_tests").unwrap();
        src[..end].split_whitespace().collect::<Vec<_>>().join(" ")
    }

    #[test]
    fn readonly_role_disables_new_bill_affordance() {
        let code = code();
        assert_eq!(
            code.matches("let can_write = crate::hooks::use_auth().read().can_write();")
                .count(),
            2,
            "both BillListBody and BillDetailBody must read can_write"
        );
        assert_eq!(
            code.matches("disabled: !can_mutate || !can_write,").count(),
            2,
            "both New Bill buttons must combine can_mutate with can_write"
        );
        assert_eq!(
            code.matches("&& can_mutate && can_write;").count(),
            3,
            "BillDetailPage's approvable, voidable and payable predicates \
             must each combine can_mutate with can_write, so Approve/Void/\
             Record Payment are hidden for a ReadOnly caller"
        );
    }

    /// Renders `BillListBody`'s header New Bill button for a real
    /// ReadOnly fixture and checks the `disabled` attribute actually lands
    /// in the output. That button sits in the `PageHeader` actions, drawn on
    /// the very first synchronous pass regardless of the list/vendor
    /// resources' state. The second New Bill button (inside the
    /// zero-rows empty state) only renders once the list resource
    /// resolves to a successful, empty page; this harness has no server to
    /// resolve it against (a failed fetch renders the error banner branch
    /// instead), so that occurrence stays on the grep check above.
    mod render_tests {
        use super::super::BillListBody;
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
            rsx! { BillListBody {} }
        }

        fn render(role: UserRole) -> String {
            FIXTURE_ROLE.with(|r| r.set(role));
            let mut dom = VirtualDom::new(|| rsx! { Router::<TestRoute> {} });
            dom.rebuild_in_place();
            dioxus_ssr::render(&dom)
        }

        #[test]
        fn readonly_caller_sees_new_bill_disabled() {
            let out = render(UserRole::ReadOnly);
            assert!(
                out.contains("disabled=\"true\""),
                "a ReadOnly caller must see the header New Bill button rendered disabled; got: {out}"
            );
        }

        #[test]
        fn write_capable_caller_sees_new_bill_enabled() {
            let out = render(UserRole::Admin);
            assert!(
                !out.contains("disabled=\"true\""),
                "an Admin caller must not see the header New Bill button disabled; got: {out}"
            );
        }
    }
}
