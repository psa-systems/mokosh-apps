//! Contact and company pages

use dioxus::prelude::*;
use serde::{Deserialize, Serialize};

use crate::components::{
    asset_status_badge, clear_on_edit, contract_status_badge, invoice_status_badge,
    project_status_badge, use_page_title, Badge, BadgeVariant, Button, ButtonSize, ButtonVariant,
    Card, Checkbox, CollapsibleCard, DataTable, ErrorBanner, IconSize, LinkButton, Modal,
    PageHeader, PlusIcon, SearchInput, Select, SelectOption, SortDirection, Table, TableBody,
    TableCell, TableEmpty, TableHead, TableHeader, TableLoading, TableRow,
};
use crate::modules::contacts::{Address, CompanyStatus, CompanyType, ContactType, PhoneType};
// the invoices list's own wording for an overdue badge, reused
// rather than restated, so the two surfaces cannot drift into saying it
// differently.
use crate::pages::billing::overdue_label;
use crate::utils::money::format_money_str;
use crate::utils::sort_keys::TICKETS_RECENT_SORT;
use crate::utils::url::{safe_href, urlencoding_minimal};
use crate::utils::{FormGuard, Paginated};
use crate::Route;

/// Rows per page for the client-side paginated list views (F3).
// SPEC-7.3.1: list pages must page at this exact size.
const PER_PAGE: usize = 25;

/// US states / territories for the company Address State dropdown.
/// `(USPS code, name)`; the stored value is the code. The product is US-only,
/// so this is the canonical region list.
// SPEC-7.3.4: exactly these 55 states/territories/DC, keyed by USPS code.
const US_STATES: &[(&str, &str)] = &[
    ("AL", "Alabama"),
    ("AK", "Alaska"),
    ("AZ", "Arizona"),
    ("AR", "Arkansas"),
    ("CA", "California"),
    ("CO", "Colorado"),
    ("CT", "Connecticut"),
    ("DE", "Delaware"),
    ("DC", "District of Columbia"),
    ("FL", "Florida"),
    ("GA", "Georgia"),
    ("HI", "Hawaii"),
    ("ID", "Idaho"),
    ("IL", "Illinois"),
    ("IN", "Indiana"),
    ("IA", "Iowa"),
    ("KS", "Kansas"),
    ("KY", "Kentucky"),
    ("LA", "Louisiana"),
    ("ME", "Maine"),
    ("MD", "Maryland"),
    ("MA", "Massachusetts"),
    ("MI", "Michigan"),
    ("MN", "Minnesota"),
    ("MS", "Mississippi"),
    ("MO", "Missouri"),
    ("MT", "Montana"),
    ("NE", "Nebraska"),
    ("NV", "Nevada"),
    ("NH", "New Hampshire"),
    ("NJ", "New Jersey"),
    ("NM", "New Mexico"),
    ("NY", "New York"),
    ("NC", "North Carolina"),
    ("ND", "North Dakota"),
    ("OH", "Ohio"),
    ("OK", "Oklahoma"),
    ("OR", "Oregon"),
    ("PA", "Pennsylvania"),
    ("RI", "Rhode Island"),
    ("SC", "South Carolina"),
    ("SD", "South Dakota"),
    ("TN", "Tennessee"),
    ("TX", "Texas"),
    ("UT", "Utah"),
    ("VT", "Vermont"),
    ("VA", "Virginia"),
    ("WA", "Washington"),
    ("WV", "West Virginia"),
    ("WI", "Wisconsin"),
    ("WY", "Wyoming"),
    ("AS", "American Samoa"),
    ("GU", "Guam"),
    ("MP", "Northern Mariana Islands"),
    ("PR", "Puerto Rico"),
    ("VI", "U.S. Virgin Islands"),
];

/// one row of the company-industry lookup, used to populate the
/// Industry combobox's suggestions from the tenant's editable list. The
/// canonical defaults now live server-side (seeded per tenant), not in a
/// frontend constant; the field stays free text for the long tail.
#[derive(Clone, Debug, PartialEq, Deserialize)]
struct IndustryOption {
    name: String,
    #[serde(default)]
    is_active: bool,
}

/// Sortable columns on the company list (F3).
///
/// only columns whose sort key is in `COMPANY_SORT_KEYS` belong
/// here. `Type` mapped to `company_type`, which the server discards, so the
/// header rendered a sort the rows never had; its affordance is gone until
/// the server allow-lists the key.
// SPEC-7.1.10: Company is the only sortable column the company list exposes.
#[derive(Clone, Copy, PartialEq)]
enum CompanySortKey {
    Company,
}

impl CompanySortKey {
    /// Every variant, for the allow-list test. `company_sort_query` matches
    /// exhaustively, so a new variant fails to compile until it is mapped.
    #[cfg(test)]
    const ALL: &'static [Self] = &[Self::Company];
}

/// Sortable columns on the contact list (F3).
///
/// `Company` mapped to `company_name`, which is absent from
/// `CONTACT_SORT_KEYS`, so it is no longer offered.
// SPEC-7.1.10: Name is the only sortable column the contact list exposes.
#[derive(Clone, Copy, PartialEq)]
enum ContactSortKey {
    Name,
}

impl ContactSortKey {
    /// Every variant, for the allow-list test.
    #[cfg(test)]
    const ALL: &'static [Self] = &[Self::Name];
}

/// First click sorts ascending; clicking the active column toggles
/// direction. Resets to page 1 since re-sorting changes the first page.
fn toggle_sort<K: Copy + PartialEq + 'static>(
    current: &mut Signal<Option<(K, SortDirection)>>,
    key: K,
    page: &mut Signal<usize>,
) {
    let next = match *current.read() {
        Some((k, SortDirection::Ascending)) if k == key => Some((key, SortDirection::Descending)),
        Some((k, SortDirection::Descending)) if k == key => Some((key, SortDirection::Ascending)),
        _ => Some((key, SortDirection::Ascending)),
    };
    current.set(next);
    page.set(1);
}

fn sort_dir_for<K: Copy + PartialEq>(
    current: &Option<(K, SortDirection)>,
    key: K,
) -> Option<SortDirection> {
    current.and_then(|(k, dir)| if k == key { Some(dir) } else { None })
}

fn company_sort_query(
    current: Option<(CompanySortKey, SortDirection)>,
) -> Option<(&'static str, &'static str)> {
    let (key, dir) = current?;
    let field = match key {
        CompanySortKey::Company => "name",
    };
    let dir = match dir {
        SortDirection::Ascending => "asc",
        SortDirection::Descending => "desc",
    };
    Some((field, dir))
}

fn contact_sort_query(
    current: Option<(ContactSortKey, SortDirection)>,
) -> Option<(&'static str, &'static str)> {
    let (key, dir) = current?;
    let field = match key {
        ContactSortKey::Name => "last_name",
    };
    let dir = match dir {
        SortDirection::Ascending => "asc",
        SortDirection::Descending => "desc",
    };
    Some((field, dir))
}

/// Map the server's lowercased `CompanyType` enum tag to the title-case label
/// that `CompanyRow` keys its badge variant on. Covers every variant of
/// `mokosh_types::contacts::CompanyType`; unknown values fall through
/// unchanged so future variants don't disappear.
/// Render an [`Address`] as the visible lines of a standard US mailing
/// address: street line 1, street line 2, `city, state postal_code`, and
/// country. Each line is skipped when empty; separators within the
/// city/state/postal line collapse so a city alone or `city, state` without
/// a postal both read cleanly. `country` is omitted when empty or `US`, so a
/// US address stays short and foreign addresses still identify themselves.
///
/// Returns an empty vec when every field is empty; callers hide the whole
/// block in that case (matching the earlier `!address_parts.is_empty`
/// guard).
fn format_mailing_address(address: &Address) -> Vec<String> {
    let non_empty = |o: &Option<String>| -> Option<String> {
        o.as_ref()
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    };

    let mut lines: Vec<String> = Vec::new();
    if let Some(line1) = non_empty(&address.line1) {
        lines.push(line1);
    }
    if let Some(line2) = non_empty(&address.line2) {
        lines.push(line2);
    }

    let city = non_empty(&address.city);
    let state = non_empty(&address.state);
    let postal = non_empty(&address.postal_code);
    let csp = match (city, state, postal) {
        (Some(c), Some(s), Some(p)) => Some(format!("{c}, {s} {p}")),
        (Some(c), Some(s), None) => Some(format!("{c}, {s}")),
        (Some(c), None, Some(p)) => Some(format!("{c} {p}")),
        (Some(c), None, None) => Some(c),
        (None, Some(s), Some(p)) => Some(format!("{s} {p}")),
        (None, Some(s), None) => Some(s),
        (None, None, Some(p)) => Some(p),
        (None, None, None) => None,
    };
    if let Some(line) = csp {
        lines.push(line);
    }

    if let Some(country) = non_empty(&address.country) {
        if !country.eq_ignore_ascii_case("US") {
            lines.push(country);
        }
    }

    lines
}

fn humanize_company_type(raw: &str) -> String {
    match raw {
        "client" => "Client".to_string(),
        "prospect" => "Prospect".to_string(),
        "vendor" => "Vendor".to_string(),
        "partner" => "Partner".to_string(),
        // the tenant's own company. Without this arm it
        // rendered as the raw lowercase tag.
        "internal" => "Internal".to_string(),
        other => other.to_string(),
    }
}

/// Subset of mokosh-server's `CompanyResponse` we render in the list. The
/// server returns more fields; serde silently drops the ones we don't ask
/// for, so adding columns later just means extending this struct.
// SPEC-7.2.1: every field but id must default on absence.
#[derive(Clone, Debug, Deserialize)]
struct RemoteCompany {
    id: uuid::Uuid,
    name: String,
    #[serde(default)]
    company_type: String,
    // `active` | `inactive` | `prospect`. Absent on an older server,
    // which `#[serde(default)]` renders as empty and the UI treats as active.
    #[serde(default)]
    status: String,
    #[serde(default)]
    account_manager_name: Option<String>,
    #[serde(default)]
    open_ticket_count: Option<i64>,
}

/// `GET /contacts/companies/{id}/deletion-preview`.
///
/// The client deliberately holds no list of which tables block a delete. It
/// held one earlier, and that copy went stale the moment the server
/// changed the rules: the dialog kept warning about projects, appointments and
/// sub-companies long after those started unlinking instead of blocking.
///
/// The wire type lives in `mokosh_types::contacts` (mokosh-server #942), so
/// the server and this client share one definition.
use mokosh_types::contacts::{CompanyDeletionPreview as DeletionPreview, DeletionRecords};

/// Server-side paginated envelope (`PaginatedResponse<CompanyResponse>`).
#[derive(Clone, Debug, Deserialize)]
struct PaginatedCompanies {
    data: Vec<RemoteCompany>,
    #[serde(default)]
    meta: PaginationMeta,
}

#[derive(Clone, Debug, Default, Deserialize)]
struct PaginationMeta {
    #[serde(default)]
    total: u64,
}

/// one entry of a contact's `phones` array (the
/// `contact_phones`). The array already arrives in `sort_order`, so the SPA
/// keeps the server's order rather than re-deriving it.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
struct RemotePhone {
    #[serde(default)]
    phone_type: String,
    #[serde(default)]
    number: String,
    #[serde(default)]
    extension: Option<String>,
    #[serde(default)]
    is_primary: bool,
}

/// one entry of a contact's `companies` array (the
/// `contact_companies`). `title` is the role at THIS company; the contact's
/// own `title` stays their default.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
struct RemoteCompanyLink {
    #[serde(default)]
    company_id: Option<uuid::Uuid>,
    #[serde(default)]
    company_name: Option<String>,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    is_primary: bool,
}

/// Subset of mokosh-server's `ContactResponse` we render in the contacts
/// list. As with companies, serde drops unknown fields so this can grow
/// without breaking decoding. Field names match the server's
/// `ContactResponse` shape (`phone`, `contact_type`); earlier names
/// (`phone_primary`, `job_title`) silently parsed as `None` because
/// `#[serde(default)]` swallowed the absent fields, which is why the
/// company-detail Contacts card showed blank Phone and Role columns.
// SPEC-7.2.1: every field but id must default on absence.
#[derive(Clone, Debug, Deserialize)]
struct RemoteContact {
    id: uuid::Uuid,
    #[serde(default)]
    first_name: String,
    #[serde(default)]
    last_name: String,
    #[serde(default)]
    company_id: Option<uuid::Uuid>,
    #[serde(default)]
    company_name: Option<String>,
    #[serde(default)]
    email: Option<String>,
    #[serde(default)]
    phone: Option<String>,
    // the list "Role" column used to render `title` (a free-text job
    // title like "IT Manager"), which mismatched its header. `contact_type` is
    // the field that actually classifies the contact's role (Primary /
    // Technical / Billing / Other) and is what the column now binds. Server
    // serializes it snake_case on `ContactResponse`/`Contact`. `title` is
    // still shown on the contact detail page, which decodes its own struct.
    #[serde(default)]
    contact_type: Option<String>,
    /// whether the contact can sign in to the client portal.
    /// Server always sends this on `ContactResponse` (mokosh-types
    /// contacts::ContactResponse). Default false keeps decoding safe if
    /// an older server variant ever omits it.
    #[serde(default)]
    is_portal_user: bool,
    // `#[serde(default)]` so a server that predates still
    // deserializes; the `phone` / `company_id` mirrors above cover that case.
    // SPEC-7.2.2: these lists are authoritative; the mirror fields are read
    // only as a fallback when empty.
    #[serde(default)]
    phones: Vec<RemotePhone>,
    #[serde(default)]
    companies: Vec<RemoteCompanyLink>,
    /// where an imported contact came from, `None` for
    /// one entered by hand. `#[serde(default)]` so an older server decodes.
    #[serde(default)]
    imported_from: Option<crate::pages::contact_provenance::ImportedFrom>,
    /// server-resolved portal role display names joined by
    /// mokosh-server (`ContactResponse::portal_role_names`). Preferred
    /// over the per-row `GET /contacts/contacts/{id}/portal-roles`
    /// fetch so the list stops paying for one HTTP call per contact
    /// just to label the Roles column. `Vec::new()` on a server that
    /// predates the field; the per-row fetch still runs as the
    /// fallback.
    #[serde(default)]
    portal_role_names: Vec<String>,
}

#[derive(Clone, Debug, Deserialize)]
struct PaginatedContacts {
    data: Vec<RemoteContact>,
    #[serde(default)]
    meta: PaginationMeta,
}

// ---- the bodies this page sends -------------------------------
//
// SPEC-7.2.3: each body struct below must mirror its mokosh-types request
// DTO field for field, enforced at compile time by the shared_dto_tests
// module.
//
// `mokosh-types` derives `Deserialize` on the request DTOs, which is the
// server's half of the wire, so this page cannot post one of them. These
// structs are the substitute: each mirrors the shared request DTO field for
// field, typed as that DTO types it, and the destructuring functions in the
// tests module below turn a field added, removed, renamed or retyped on
// mokosh-server into a compile error here. Same pattern as `src/pages/time.rs`.

/// `POST /contacts/companies` and `PUT /contacts/companies/{id}`, both sent by
/// the company form, which writes the whole record either way. One struct for
/// the pair because the two requests carry the same bytes: `CreateCompanyRequest`
/// types every field of it, and `UpdateCompanyRequest` is the same fields
/// wrapped in `Option`.
#[derive(Debug, Serialize)]
struct CompanyFormBody {
    name: String,
    company_type: CompanyType,
    status: CompanyStatus,
    industry: Option<String>,
    website: Option<String>,
    phone: Option<String>,
    // SPEC-7.2.4: no skip_serializing_if here; clearing fax sends an
    // explicit null, unlike every other optional field on this body.
    fax: Option<String>,
    address: Address,
    /// always a string, never null, which is why this is a `String`
    /// where the DTO has `Option<String>`. See `clearable_string`.
    notes: String,
}

/// The one-field `PUT /contacts/companies/{id}` writes: Archive on the delete
/// dialog, the billing-contact picker, the tier-2
/// portal toggle and the per-Company branding patch. A
/// field the control that fired did not set is omitted rather than sent as
/// null, which is what the `json!` literals these replaced sent.
// SPEC-7.2.4: a field the firing control did not set is omitted via
// skip_serializing_if, never sent as JSON null.
#[derive(Debug, Default, Serialize)]
struct UpdateCompanyBody {
    #[serde(skip_serializing_if = "Option::is_none")]
    status: Option<CompanyStatus>,
    #[serde(skip_serializing_if = "Option::is_none")]
    default_billing_contact_id: Option<uuid::Uuid>,
    /// tier-2 of the portal enablement chain.
    #[serde(skip_serializing_if = "Option::is_none")]
    portal_enabled: Option<bool>,
    /// a PATCH document, not a whole branding block, for the same
    /// reason `UpdateTenantRequest.branding` is: more than one caller
    /// writes this column, and sending the whole struct would delete the other
    /// caller's keys. `CompanyBranding` skips its `None`s for exactly that, so
    /// the typed value IS the merge document the DTO's raw JSON expects.
    #[serde(skip_serializing_if = "Option::is_none")]
    branding: Option<crate::hooks::branding::CompanyBranding>,
}

/// `POST /contacts/contacts/{id}/grant-portal-access`, sent by both role
/// pickers (the contact card's and the company roster's).
///
/// mokosh-types exports no request DTO for this route at the pinned server
/// rev, so there is nothing to gate this against yet; the shape is pinned here
/// alone. Tracked separately.
#[derive(Debug, Serialize)]
struct GrantPortalAccessBody {
    role_ids: Vec<uuid::Uuid>,
}

/// `POST /contacts/contacts/access-requests/{id}/resolve`.
///
/// A typed body rather than a `json!` literal, which the guard on
/// this page enforces: a literal compiles clean against any DTO, so the field
/// name and the server's are only ever in step by luck.
#[derive(Debug, Serialize)]
struct ResolveAccessRequestBody {
    /// `true` grants the area's built-in role and closes the request; `false`
    /// closes it without granting.
    grant: bool,
}

/// `POST /contacts/companies` sent by the contact page's "Create this company"
/// recovery, which has a typed name and nothing else.
#[derive(Debug, Serialize)]
struct CreateCompanyFromNameBody {
    name: String,
}

/// `POST /contacts/contacts` and `PUT /contacts/contacts/{id}`, both sent by
/// the contact form. One struct for the pair, for the same reason as
/// [`CompanyFormBody`].
#[derive(Debug, Serialize)]
struct ContactFormBody {
    first_name: String,
    last_name: String,
    email: Option<String>,
    title: Option<String>,
    department: Option<String>,
    contact_type: ContactType,
    /// both lists are authoritative when present, and both are always
    /// sent, so removing the last row really unlinks.
    phones: Vec<ContactPhoneBody>,
    companies: Vec<ContactCompanyLinkBody>,
    /// the freeform typed name is the no-linked-company case. Sent
    /// as `""` whenever a company is linked, so it is a `String` where the DTO
    /// has `Option<String>`.
    company_name: String,
    /// always a string, never null. See `clearable_string`.
    notes: String,
    /// opt-in single-shot "create + grant portal access".
    /// Only on Create - `UpdateContactRequest` declares no such field, and the
    /// detail page's Portal Access card owns the grant / revoke after that - so
    /// it is omitted rather than sent as `false` on the PUT.
    #[serde(skip_serializing_if = "Option::is_none")]
    create_portal_access: Option<bool>,
}

/// One entry of [`ContactFormBody::phones`], mirroring `ContactPhoneInput`.
#[derive(Clone, Debug, PartialEq, Serialize)]
struct ContactPhoneBody {
    phone_type: PhoneType,
    /// The DTO's `Option` is a `validate(required)` slot so a missing number
    /// names its own entry in the 422. A row with none is dropped before it
    /// reaches here, so this side is never null.
    number: String,
    extension: Option<String>,
    is_primary: bool,
}

/// One entry of [`ContactFormBody::companies`], mirroring
/// `ContactCompanyLinkInput`.
#[derive(Clone, Debug, PartialEq, Serialize)]
struct ContactCompanyLinkBody {
    company_id: uuid::Uuid,
    title: Option<String>,
    is_primary: bool,
}

/// The one-field `PUT /contacts/contacts/{id}` writes: the company attach on
/// company detail, the link half of "Create this company", and the
/// portal grant / revoke. Omitted rather than null, as the literals were.
#[derive(Debug, Default, Serialize)]
struct UpdateContactBody {
    #[serde(skip_serializing_if = "Option::is_none")]
    company_id: Option<uuid::Uuid>,
    #[serde(skip_serializing_if = "Option::is_none")]
    is_portal_user: Option<bool>,
}

/// `POST /contacts/sites` and `PUT /contacts/sites/{id}`, both sent by the site
/// modal. Only `CreateSiteRequest` reads `company_id`; the PUT has carried it
/// since the modal was written and the server ignores it there, so it stays
/// rather than changing the bytes of a write that works.
#[derive(Debug, Serialize)]
struct SiteFormBody {
    company_id: uuid::Uuid,
    name: String,
    address: Address,
    phone: Option<String>,
    is_primary: bool,
    timezone: Option<String>,
}

/// Company list page
// SPEC-7.1.1: paginated, searchable, filterable; distinguishes a
// filtered-to-nothing result from a truly empty account.
#[component]
pub fn CompanyListPage() -> Element {
    let mut search = use_signal(String::new);
    let mut type_filter = use_signal(String::new);
    // default to active, which is what makes archiving worth doing.
    // The Select renders this value, so the default is STATED rather than
    // silently applied: a user who cannot find a company they archived can see
    // that the list is filtered and change it, instead of concluding it was
    // deleted.
    let mut status_filter = use_signal(|| "active".to_string());
    let mut sort = use_signal(|| None::<(CompanySortKey, SortDirection)>);
    let mut page = use_signal(|| 1usize);

    let type_options = vec![
        SelectOption::new("", "All Types"),
        SelectOption::new("client", "Client"),
        SelectOption::new("prospect", "Prospect"),
        SelectOption::new("vendor", "Vendor"),
    ];
    let status_options = vec![
        SelectOption::new("active", "Active"),
        SelectOption::new("inactive", "Inactive (archived)"),
        SelectOption::new("prospect", "Prospect"),
        SelectOption::new("", "Any status"),
    ];

    let search_text = search.read().trim().to_string();
    let type_text = type_filter.read().clone();
    let status_text = status_filter.read().clone();
    let current_page = (*page.read()).max(1);
    let sort_snapshot = *sort.read();

    // read every reactive input (page, search, type filter,
    // sort) INSIDE the resource closure. Dioxus `use_resource` only
    // re-runs when a signal read within the closure changes; values
    // captured by value (the old `*_for_resource` snapshots) never
    // subscribe the resource, so paging/filtering merely re-rendered the
    // footer label while the resource kept serving page 1. Reading the
    // signals here subscribes the resource so a page change fetches and
    // binds the requested page. `active_tenant_generation` stays read so
    // an org switch / token swap still re-fetches.
    // debounce the search dependency so a burst of keystrokes
    // fires one full-page refetch per pause in typing rather than one per
    // keystroke.
    // SPEC-7.6.3: 300ms debounce; search/filter changes reset page to 1.
    let search_debounced = crate::hooks::use_debounced_signal(search, 300);
    let companies_resource = use_resource(move || {
        let q = search_debounced.read().trim().to_string();
        let type_filter = type_filter.read().clone();
        let status_filter = status_filter.read().clone();
        let sort = company_sort_query(*sort.read());
        let current_page = (*page.read()).max(1);
        async move {
            let _gen = crate::hooks::fetch::active_tenant_generation();
            // Re-fetch after any company mutation on any surface, so a
            // rename or create in a sibling view updates this list
            // without a reload.
            let _gen_co = crate::hooks::fetch::active_companies_generation();
            // subscribe to reachability so the list auto-refetches
            // the instant the server comes back (paired with the recovery poll).
            let _reachable = crate::hooks::use_server_reachable();
            let token = crate::hooks::fetch::api::current_access_token()?;
            // SPEC-7.7.1: company pages' endpoint set, listed in full at
            // the spec id, not repeated at every call site below.
            let mut path = format!("/contacts/companies?page={current_page}&per_page={PER_PAGE}");
            if !q.is_empty() {
                path.push_str(&format!("&q={}", urlencoding_minimal(&q)));
            }
            if !type_filter.is_empty() {
                path.push_str(&format!(
                    "&company_type={}",
                    urlencoding_minimal(&type_filter)
                ));
            }
            // Server-side (`CompanyFilter::status`), not a client-side pass over
            // the current page: filtering after paging would show a short page
            // and a wrong total.
            if !status_filter.is_empty() {
                path.push_str(&format!("&status={}", urlencoding_minimal(&status_filter)));
            }
            if let Some((field, dir)) = sort {
                path.push_str(&format!("&sort={field}&sort_dir={dir}"));
            }
            // Surface the actual server error (`Result<_, String>` from
            // get_with_auth already carries the mapped copy: 403 hydrates
            // from the server envelope message, 401 says "session expired",
            // etc.) so the operator sees WHY the load failed instead of the
            // generic "Could not load companies" banner. Previously this
            // was `.ok()` which threw the reason away.
            match crate::hooks::fetch::api::get_with_auth::<PaginatedCompanies>(&path, &token).await
            {
                Ok(payload) => Some(Ok(payload)),
                Err(msg) => {
                    tracing::error!("company list load failed: {msg}");
                    Some(Err(msg))
                }
            }
        }
    });

    let resource_snapshot = companies_resource.read_unchecked();
    let is_loading = resource_snapshot.is_none();
    let fetch_error: Option<String> = match &*resource_snapshot {
        Some(Some(Err(msg))) => Some(msg.clone()),
        _ => None,
    };
    let fetch_failed = fetch_error.is_some();
    let (page_rows, total): (Vec<RemoteCompany>, u64) = match &*resource_snapshot {
        Some(Some(Ok(resp))) => (resp.data.clone(), resp.meta.total),
        _ => (Vec::new(), 0),
    };
    // The status filter counts as a filter only when it is NOT the default:
    // a brand-new tenant with no companies must read as "No companies yet",
    // not as "No companies match your filters".
    let has_filters = !search_text.is_empty() || !type_text.is_empty() || status_text != "active";

    use_page_title("Companies");

    // `companies_resource` is this page's primary resource. It
    // stays a hand-rolled `use_resource` (rather than `use_remote_resource`)
    // because the page needs the loading / failed / `meta.total` distinction
    // from the `Option<PaginatedCompanies>` envelope (which is not `Default`).
    // A failed load while the server is flagged down is an outage, not an
    // empty account list: render the honest unavailable state instead of an
    // empty companies table. A 4xx while still reachable keeps the inline
    // banner below. There are no write controls on this page (New = nav,
    // Clear filters = filter reset), so nothing to gate with `can_mutate`.
    let reachable = crate::hooks::use_server_reachable();
    // ReadOnly staff see list + filters but no "New / Edit / Delete" affordances.
    let can_write = crate::hooks::use_auth().read().can_write();
    if fetch_failed && !reachable {
        return rsx! {
            crate::components::ContentUnavailable { title: "Companies".to_string() }
        };
    }

    rsx! {
        PageHeader {
            title: "Companies",
            subtitle: "Manage customer and vendor accounts",
            actions: rsx! {
                if can_write {
                    LinkButton {
                        to: Route::CompanyNew {},
                            variant: ButtonVariant::Primary,
                            PlusIcon { size: IconSize::Small, class: "mr-2".to_string() }
                            "New Company"
                        }
                }
            },
        }

        // de-boxed. Search + type controls sit directly on the
        // page; the surrounding Card was much larger than the controls it held.
        div { class: "mb-6",
            div { class: "flex flex-col sm:flex-row gap-4",
                div { class: "flex-1",
                    SearchInput {
                        value: search.read().clone(),
                        placeholder: "Search companies…",
                        oninput: move |e: FormEvent| {
                            search.set(e.value());
                            page.set(1);
                        },
                    }
                }
                Select {
                    name: "type",
                    options: type_options,
                    value: type_filter.read().clone(),
                    onchange: move |e: FormEvent| {
                        type_filter.set(e.value());
                        page.set(1);
                    },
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

        // SPEC-7.5.1: scoped to this card, not the whole page; every
        // other list/detail resource in this file follows the same
        // "Could not load {noun}." pattern.
        if let Some(msg) = fetch_error.as_deref() {
            ErrorBanner { class: "mb-3", "Could not load companies: {msg}" }
        }

        // Companies table
        DataTable {
            loading: is_loading,
            total_items: total as usize,
            current_page,
            per_page: PER_PAGE,
            columns: 4,
            onpagechange: move |p| page.set(p),
            Table {
                striped: true,
                TableHead {
                    TableRow {
                        TableHeader {
                            sortable: true,
                            sort_direction: sort_dir_for(&sort_snapshot, CompanySortKey::Company),
                            onsort: move |_| toggle_sort(&mut sort, CompanySortKey::Company, &mut page),
                            "Company"
                        }
                        TableHeader { "Type" }
                        TableHeader { "Account Manager" }
                        TableHeader { "Open Tickets" }
                    }
                }
                if is_loading {
                    TableLoading { columns: 4, rows: 5 }
                } else if page_rows.is_empty() {
                    if has_filters {
                        // Filtered to nothing: "Clear filters"
                        // affordance so the user does not have to find
                        // every control and reset each one to recover.
                        TableEmpty {
                            columns: 4,
                            title: "No companies match your filters".to_string(),
                            description: "Adjust the filters above, or clear them to see every company again.".to_string(),
                            actions: rsx! {
                                Button {
                                    variant: ButtonVariant::Secondary,
                                    onclick: move |_| {
                                        search.set(String::new());
                                        type_filter.set(String::new());
                                        status_filter.set("active".to_string());
                                    },
                                    "Clear filters"
                                }
                            },
                        }
                    } else {
                        TableEmpty {
                            columns: 4,
                            title: "No companies yet".to_string(),
                            description: "Add your first company to start managing clients.".to_string(),
                            actions: rsx! {
                                if can_write {
                                    LinkButton {
                                        to: Route::CompanyNew {},
                                            variant: ButtonVariant::Primary,
                                            PlusIcon { size: IconSize::Small, class: "mr-2".to_string() }
                                            "New Company"
                                        }
                                }
                            },
                        }
                    }
                } else {
                    TableBody {
                        for company in page_rows.iter().cloned() {
                            CompanyRow {
                                key: "{company.id}",
                                id: company.id.to_string(),
                                name: company.name,
                                company_type: humanize_company_type(&company.company_type),
                                status: company.status,
                                primary_contact: company.account_manager_name.unwrap_or_default(),
                                open_tickets: company.open_ticket_count.unwrap_or(0).max(0) as u32,
                            }
                        }
                    }
                }
            }
        }
    }
}

#[derive(Props, Clone, PartialEq)]
struct CompanyRowProps {
    id: String,
    name: String,
    company_type: String,
    /// raw `companies.status`. Only `inactive` renders anything, so
    /// an older server that omits the field reads as active.
    status: String,
    primary_contact: String,
    open_tickets: u32,
}

#[component]
fn CompanyRow(props: CompanyRowProps) -> Element {
    let type_variant = match props.company_type.as_str() {
        "Client" => BadgeVariant::Green,
        "Prospect" => BadgeVariant::Blue,
        "Vendor" => BadgeVariant::Purple,
        _ => BadgeVariant::Gray,
    };

    let navigator = use_navigator();
    let id = props.id.clone();

    rsx! {
        TableRow {
            clickable: true,
            onclick: move |_| { navigator.push(Route::CompanyDetail { id: id.clone() }); },
            TableCell {
                Link {
                    to: Route::CompanyDetail { id: props.id.clone() },
                    class: "font-medium text-accent hover:opacity-90",
                    "{props.name}"
                }
                // an archived company is reachable from "Any status",
                // and once it is on screen it has to be distinguishable from an
                // active one. Beside the name rather than in its own column: the
                // default view is active-only, so a whole column would be empty
                // almost always.
                if props.status == "inactive" {
                    Badge { variant: BadgeVariant::Gray, class: "ml-2", "Archived" }
                }
            }
            TableCell {
                Badge { variant: type_variant, "{props.company_type}" }
            }
            TableCell { "{props.primary_contact}" }
            TableCell {
                if props.open_tickets > 0 {
                    span { class: "font-medium text-accent", "{props.open_tickets}" }
                } else {
                    span { class: "text-subtle", "0" }
                }
            }
        }
    }
}

/// New company page
// SPEC-7.1.2: renders the shared CompanyForm in Create mode.
#[component]
pub fn CompanyNewPage() -> Element {
    // N/A for a ContentUnavailable state - this page fetches no
    // primary entity (it is a blank create form). The one write control (the
    // Create submit) is disabled while the server is down inside `CompanyForm`,
    // which owns the button and is shared with the edit page.
    use_page_title("New Company");
    // The matching Edit page carries this same two-level trail. New
    // used to drop it, leaving the only exit on this form the back
    // button in the browser chrome.
    let crumbs = vec![
        crate::components::BreadcrumbItem {
            label: "Companies".to_string(),
            route: Some(Route::CompanyList {}),
        },
        crate::components::BreadcrumbItem {
            label: "New".to_string(),
            route: None,
        },
    ];

    rsx! {
        PageHeader {
            title: "New Company",
            subtitle: "Add a new company account",
            breadcrumbs: rsx! {
                crate::components::Breadcrumbs { items: crumbs }
            },
        }
        CompanyForm {
            initial: CompanyFormValues::default(),
            mode: CompanyFormMode::Create,
        }
    }
}

#[derive(Props, Clone, PartialEq)]
pub struct CompanyEditPageProps {
    pub id: String,
}

// SPEC-7.1.2: loads initial values from GET /contacts/companies/{id}
// and falls back to a generic "Company" breadcrumb label while loading.
#[component]
pub fn CompanyEditPage(props: CompanyEditPageProps) -> Element {
    let id_for_resource = props.id.clone();
    let id_for_form = props.id.clone();
    let detail_resource = use_resource(move || {
        let id = id_for_resource.clone();
        async move {
            let _gen = crate::hooks::fetch::active_tenant_generation();
            // subscribe to reachability so the edited entity
            // auto-refetches once the server comes back.
            let _reachable = crate::hooks::use_server_reachable();
            crate::hooks::fetch::api::get_authed::<CompanyEditPayload>(&format!(
                "/contacts/companies/{id}"
            ))
            .await
            .inspect_err(|e| tracing::error!("company edit load failed for {id}: {e}"))
            .ok()
        }
    });
    let snap = detail_resource.read_unchecked();
    use_page_title("Edit Company");
    // the fetched company is this edit page's primary resource. A
    // failed load while the server is flagged down is an outage, not a missing
    // record - render the honest unavailable state instead of "Could not load
    // company" (which is kept below for a 4xx while still reachable). The
    // Save submit is gated by `can_mutate` inside `CompanyForm`.
    let fetch_failed = matches!(*snap, Some(None));
    let reachable = crate::hooks::use_server_reachable();
    if fetch_failed && !reachable {
        return rsx! {
            crate::components::ContentUnavailable { title: "Edit Company".to_string() }
        };
    }
    // same missing trail as Edit Contact next door.
    let record_label = match &*snap {
        Some(Some(payload)) => payload.name.clone(),
        _ => "Company".to_string(),
    };
    let crumbs = vec![
        crate::components::BreadcrumbItem {
            label: "Companies".to_string(),
            route: Some(Route::CompanyList {}),
        },
        crate::components::BreadcrumbItem {
            label: record_label,
            route: Some(Route::CompanyDetail {
                id: props.id.clone(),
            }),
        },
        crate::components::BreadcrumbItem {
            label: "Edit".to_string(),
            route: None,
        },
    ];
    rsx! {
        PageHeader {
            title: "Edit Company",
            breadcrumbs: rsx! {
                crate::components::Breadcrumbs { items: crumbs }
            },
        }
        match &*snap {
            None => rsx! {
                crate::components::DetailSkeleton {}
            },
            Some(None) => rsx! {
                Card {
                    div { class: "py-8 text-center",
                        ErrorBanner { class: "mb-3", "Could not load company." }
                        Link {
                            to: Route::CompanyList {},
                            class: "text-sm text-accent hover:opacity-90",
                            "Back to companies"
                        }
                    }
                }
            },
            Some(Some(payload)) => {
                let initial = CompanyFormValues {
                    name: payload.name.clone(),
                    company_type: payload.company_type.clone(),
                    status: payload.status.clone(),
                    industry: payload.industry.clone().unwrap_or_default(),
                    website: payload.website.clone().unwrap_or_default(),
                    phone: payload.phone.clone().unwrap_or_default(),
                    fax: payload.fax.clone().unwrap_or_default(),
                    address_line1: payload.address.line1.clone().unwrap_or_default(),
                    address_line2: payload.address.line2.clone().unwrap_or_default(),
                    address_city: payload.address.city.clone().unwrap_or_default(),
                    address_state: payload.address.state.clone().unwrap_or_default(),
                    address_postal_code: payload.address.postal_code.clone().unwrap_or_default(),
                    address_country: payload.address.country.clone().unwrap_or_default(),
                    notes: payload.notes.clone().unwrap_or_default(),
                };
                let id = id_for_form.clone();
                rsx! {
                    CompanyForm {
                        initial,
                        mode: CompanyFormMode::Edit { id },
                    }
                }
            },
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
struct CompanyEditPayload {
    name: String,
    #[serde(default)]
    company_type: String,
    #[serde(default)]
    status: String,
    #[serde(default)]
    industry: Option<String>,
    #[serde(default)]
    website: Option<String>,
    #[serde(default)]
    phone: Option<String>,
    #[serde(default)]
    fax: Option<String>,
    #[serde(default)]
    address: Address,
    // the free-text note, held and rendered as Markdown.
    #[serde(default)]
    notes: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
struct CompanyFormValues {
    name: String,
    company_type: String,
    status: String,
    industry: String,
    website: String,
    phone: String,
    fax: String,
    address_line1: String,
    address_line2: String,
    address_city: String,
    address_state: String,
    address_postal_code: String,
    address_country: String,
    notes: String,
}

#[derive(Clone, Debug, PartialEq)]
enum CompanyFormMode {
    Create,
    Edit { id: String },
}

#[derive(Props, Clone, PartialEq)]
struct CompanyFormProps {
    initial: CompanyFormValues,
    mode: CompanyFormMode,
}

#[derive(Clone, Debug, Deserialize)]
struct CompanyDuplicateCandidate {
    id: uuid::Uuid,
    name: String,
}

#[derive(Clone, Debug, Deserialize)]
struct CompanyDuplicateCandidatePage {
    data: Vec<CompanyDuplicateCandidate>,
}

/// Looks for an existing active company whose name matches `name`, modulo
/// case, punctuation and whitespace (the same fold `find_match_in_rows`
/// uses), so the New Company form can offer "Use existing" before POSTing a
/// duplicate, the same guard the company picker's own inline-create modal
/// already applies against its loaded search results.
#[cfg(feature = "app")]
async fn find_existing_company(name: &str) -> Result<Option<(String, String)>, String> {
    let path = format!(
        "/contacts/companies?q={}&status=active&per_page=20",
        urlencoding_minimal(name)
    );
    let page = crate::hooks::fetch::api::get_authed::<CompanyDuplicateCandidatePage>(&path).await?;
    Ok(
        crate::hooks::find_match_in_rows(name, &page.data, |c| c.name.as_str()).map(|index| {
            (
                page.data[index].id.to_string(),
                page.data[index].name.clone(),
            )
        }),
    )
}

/// The signals [`submit_company_mutation`] writes into on success or on a
/// mapped error.
#[cfg(feature = "app")]
#[derive(Clone, Copy)]
struct CompanySubmitSignals {
    error: Signal<String>,
    name_err: Signal<String>,
    website_err: Signal<String>,
    phone_err: Signal<String>,
    fax_err: Signal<String>,
    postal_err: Signal<String>,
}

/// Sends the create/update request and routes the outcome: a success toast
/// and navigation, or a server-side field error (including the name-conflict
/// 409) onto its inline slot. Shared by the form's normal submit and the
/// duplicate-save prompt's "Create anyway" button, both of which already
/// have a fully-validated body in hand by the time they call this.
#[cfg(feature = "app")]
async fn submit_company_mutation(
    body: CompanyFormBody,
    mode: CompanyFormMode,
    navigator: dioxus::router::Navigator,
    mut is_submitting: Signal<bool>,
    signals: CompanySubmitSignals,
) {
    let CompanySubmitSignals {
        mut error,
        mut name_err,
        mut website_err,
        mut phone_err,
        mut fax_err,
        mut postal_err,
    } = signals;
    #[derive(serde::Deserialize)]
    struct CompanyId {
        id: uuid::Uuid,
    }
    let result = match &mode {
        CompanyFormMode::Create => crate::hooks::fetch::api::post_authed_typed::<CompanyId, _>(
            "/contacts/companies",
            &body,
        )
        .await
        .map(|c| c.id.to_string()),
        CompanyFormMode::Edit { id } => {
            let path = format!("/contacts/companies/{id}");
            crate::hooks::fetch::api::put_authed_typed::<CompanyId, _>(&path, &body)
                .await
                .map(|_| id.clone())
        }
    };
    match result {
        Ok(id) => {
            // sibling company views must repaint before navigation.
            crate::hooks::fetch::bump_companies_generation();
            // confirming success toast. The mode tells
            // us whether the user created vs. saved an edit.
            let msg = match mode {
                CompanyFormMode::Create => "Company created.",
                CompanyFormMode::Edit { .. } => "Company saved.",
            };
            crate::hooks::toast::push_toast(crate::components::AlertType::Success, msg);
            navigator.push(Route::CompanyDetail { id });
        }
        Err(err) => {
            // a duplicate company name comes back as a
            // 409 from the create/edit endpoint (b3 work). Route the
            // server's conflict message onto the Company Name field
            // inline instead of the generic banner. Detect it by
            // status code when available, otherwise fall back to the
            // conflict message text so the cue still lands if the
            // helper ever drops the code. Either way the normal
            // success / other-error paths stay intact.
            let is_name_conflict = err.status_code() == Some(409)
                || (err.status_code().is_none() && {
                    let m = err.user_message().to_ascii_lowercase();
                    m.contains("already")
                        || m.contains("duplicate")
                        || m.contains("taken")
                        || m.contains("exists")
                });
            if is_name_conflict {
                name_err.set(err.user_message());
                is_submitting.set(false);
                return;
            }
            // map every server-side field error from the
            // 422 `errors[]` envelope back onto its own inline field
            // (e.g. a Website scheme rule the client did not mirror,
            // /) so each cue persists after the
            // failed submit. Unmatched fields, or a non-422 failure,
            // fall back to the top-of-form banner.
            // SPEC-7.5.3: a named 422 field routes inline; an
            // unmapped error routes to the top banner.
            let fields = err.field_errors();
            if fields.is_empty() {
                error.set(format!("Could not save company: {}", err.user_message()));
            } else {
                let mut leftover = Vec::new();
                for fe in fields {
                    match fe.field.as_str() {
                        "name" => name_err.set(fe.message.clone()),
                        "website" => website_err.set(fe.message.clone()),
                        "phone" => phone_err.set(fe.message.clone()),
                        "fax" => fax_err.set(fe.message.clone()),
                        "postal_code" | "address.postal_code" => postal_err.set(fe.message.clone()),
                        _ => leftover.push(fe.message.clone()),
                    }
                }
                if !leftover.is_empty() {
                    error.set(format!("Could not save company: {}", leftover.join("; ")));
                }
            }
        }
    }
    is_submitting.set(false);
}

#[component]
fn CompanyForm(props: CompanyFormProps) -> Element {
    let initial = props.initial.clone();
    let mode = props.mode.clone();
    let initial_type = if initial.company_type.is_empty() {
        "client".to_string()
    } else {
        initial.company_type.clone()
    };

    // archiving is what an operator almost always wants when they
    // reach for Delete on a company that has history, and it is the alternative
    // the server's own delete refusal names. The column and the API
    // have carried it since migration 004; only the form was missing.
    let initial_status = if initial.status.is_empty() {
        "active".to_string()
    } else {
        initial.status.clone()
    };
    let name = use_signal(|| initial.name.clone());
    let mut company_type = use_signal(|| initial_type.clone());
    let mut status = use_signal(|| initial_status.clone());
    let mut industry = use_signal(|| initial.industry.clone());
    // industry suggestions come from the tenant's editable lookup
    // (Settings > Company Industries), not a hardcoded list. Active names only.
    let industry_options = use_resource(move || async move {
        let _gen = crate::hooks::fetch::active_tenant_generation();
        crate::hooks::fetch::api::get_all_authed::<IndustryOption>("/contacts/company-industries")
            .await
            .map(|rows| {
                rows.into_iter()
                    .filter(|o| o.is_active)
                    .map(|o| o.name)
                    .collect::<Vec<String>>()
            })
            .unwrap_or_else(|e| {
                // Best-effort: the field stays free-text without suggestions.
                tracing::warn!("industry suggestion load failed: {e}");
                Vec::new()
            })
    });
    let industry_suggestions = industry_options
        .read_unchecked()
        .clone()
        .unwrap_or_default();
    let mut website = use_signal(|| initial.website.clone());
    let phone = use_signal(|| initial.phone.clone());
    let fax = use_signal(|| initial.fax.clone());
    let line1 = use_signal(|| initial.address_line1.clone());
    let line2 = use_signal(|| initial.address_line2.clone());
    let city = use_signal(|| initial.address_city.clone());
    let mut state = use_signal(|| initial.address_state.clone());
    let postal = use_signal(|| initial.address_postal_code.clone());
    // A blank country defaults to the only option a new company can pick
    // (US-only, see `country_options` below), so the select must start
    // on "US" rather than its disabled placeholder: otherwise a screen
    // reader announces no country chosen when one is already implied.
    let mut country = use_signal(|| {
        let c = initial.address_country.clone();
        if c.trim().is_empty() {
            "US".to_string()
        } else {
            c
        }
    });
    let mut notes = use_signal(|| initial.notes.clone());
    let mut is_submitting = use_signal(|| false);
    let mut error = use_signal(String::new);
    // Duplicate-save guard (Create only): the matched existing company's
    // `(id, name)`, shown as a "Use existing" prompt before the POST
    // fires, and the drafted body a "Create anyway" click resubmits
    // unchecked.
    let mut duplicate_match = use_signal(|| None::<(String, String)>);
    let mut pending_create = use_signal(|| None::<CompanyFormBody>);
    // Per-field inline validation errors.
    let mut name_err = use_signal(String::new);
    // the two selects whose value is an enum on the request DTO.
    let mut type_err = use_signal(String::new);
    let mut status_err = use_signal(String::new);
    let mut website_err = use_signal(String::new);
    let mut phone_err = use_signal(String::new);
    let mut fax_err = use_signal(String::new);
    let mut postal_err = use_signal(String::new);
    // advisory note under the Website field carrying the background
    // probe's state, and the value that probe was last fired for so tabbing
    // through an unchanged field does not re-fire it.
    let mut website_note = use_signal(String::new);
    let mut website_probed = use_signal(String::new);
    // inline errors for the previously-unvalidated address text fields.
    let mut line1_err = use_signal(String::new);
    let mut line2_err = use_signal(String::new);
    let mut city_err = use_signal(String::new);

    // install a `beforeunload` guard while the user has typed
    // anything into the form. The Company form has roughly ten fields so
    // a tab close after half-filling it lost everything silently; the
    // browser now prompts before discarding. The dirty signal compares
    // every field to its initial value so saving (which navigates away)
    // does not trigger the prompt because the in-progress submit hits
    // `is_submitting=true` AFTER the dirty check fires once; we suppress
    // it then.
    let initial_for_dirty = initial.clone();
    let dirty = use_memo(move || {
        if is_submitting() {
            return false;
        }
        let same_type_default =
            initial_for_dirty.company_type.is_empty() && *company_type.read() == "client";
        // Same shape as the type default above: a blank incoming status renders
        // as "active", which is not an edit.
        let same_status_default = initial_for_dirty.status.is_empty() && *status.read() == "active";
        // Same shape: a blank incoming country seeds the signal to "US"
        // (the sole legal value today), which is a render-time default,
        // not an edit.
        let same_country_default =
            initial_for_dirty.address_country.trim().is_empty() && *country.read() == "US";
        *name.read() != initial_for_dirty.name
            || (*company_type.read() != initial_for_dirty.company_type && !same_type_default)
            || (*status.read() != initial_for_dirty.status && !same_status_default)
            || *industry.read() != initial_for_dirty.industry
            || *website.read() != initial_for_dirty.website
            || *phone.read() != initial_for_dirty.phone
            || *fax.read() != initial_for_dirty.fax
            || *line1.read() != initial_for_dirty.address_line1
            || *line2.read() != initial_for_dirty.address_line2
            || *city.read() != initial_for_dirty.address_city
            || *state.read() != initial_for_dirty.address_state
            || *postal.read() != initial_for_dirty.address_postal_code
            || (*country.read() != initial_for_dirty.address_country && !same_country_default)
    });
    // Install the OS-level guard and get a `FormDirty` handle. A page
    // form has no modal backdrop to consult, so the handle's
    // `prompt_discard` is unused here; the hook call is what satisfies
    // the "every *NewPage runs the dirty guard" invariant.
    let _form_dirty = crate::hooks::use_form_dirty_guard_memo(dirty);

    // `CompanyType::Internal` is provisioned server-side for the
    // tenant's own company and is not user-selectable, but editing such a
    // company must not silently retype it. Preserve the current value as its
    // own option when it is outside the customer-facing list (same idiom as
    // `state_options` below).
    let type_options = {
        let current = company_type.read().clone();
        let mut opts = vec![
            SelectOption::new("client", "Client"),
            SelectOption::new("prospect", "Prospect"),
            SelectOption::new("vendor", "Vendor"),
            SelectOption::new("partner", "Partner"),
        ];
        if !current.is_empty() && !opts.iter().any(|o| o.value == current) {
            opts.push(SelectOption::new(
                current.clone(),
                humanize_company_type(&current),
            ));
        }
        opts
    };

    // the three values `companies_status_check` allows. Preserve any
    // value outside the list as its own option, the same way `type_options`
    // does, so editing a company never silently retypes it.
    let status_options = {
        let current = status.read().clone();
        let mut opts = vec![
            SelectOption::new("active", "Active"),
            SelectOption::new("inactive", "Inactive (archived)"),
            SelectOption::new("prospect", "Prospect"),
        ];
        if !current.is_empty() && !opts.iter().any(|o| o.value == current) {
            opts.push(SelectOption::new(current.clone(), current.clone()));
        }
        opts
    };

    // US-state dropdown options. Leading blank = "no state". Preserve
    // any existing non-code value (legacy free text) as its own option so an
    // edit never silently drops it.
    let state_options = {
        let current = state.read().clone();
        let mut opts = vec![SelectOption::new("", "Select a state")];
        let known = US_STATES.iter().any(|(code, _)| *code == current);
        if !current.is_empty() && !known {
            opts.push(SelectOption::new(current.clone(), current.clone()));
        }
        for (code, name) in US_STATES {
            opts.push(SelectOption::new(*code, *name));
        }
        opts
    };

    // US-only country. Offer United States; preserve any existing
    // non-US value so editing a legacy company keeps it. A blank country is
    // sent as "US" at submit time (see handle_submit).
    let country_options = {
        let current = country.read().trim().to_string();
        let mut opts = vec![SelectOption::new("US", "United States")];
        if !current.is_empty() && current != "US" {
            opts.push(SelectOption::new(current.clone(), current.clone()));
        }
        opts
    };

    let navigator = use_navigator();
    // block the Create / Save submit while the server is
    // unreachable so a write cannot silently fail (edits are discarded, not
    // queued). Reactive: re-enables on reconnect.
    let can_mutate = crate::hooks::use_can_mutate();
    // ReadOnly staff: hide the submit; form body stays visible as a readable spec.
    let can_write = crate::hooks::use_auth().read().can_write();
    let submit_label = match &mode {
        CompanyFormMode::Create => "Create Company",
        CompanyFormMode::Edit { .. } => "Save Changes",
    };
    // Cancel returns to what the user was editing, not to the list.
    let cancel_route = match &mode {
        CompanyFormMode::Create => Route::CompanyList {},
        CompanyFormMode::Edit { id } => Route::CompanyDetail { id: id.clone() },
    };

    // resolve what a typed domain actually serves, in the background,
    // while the user finishes the rest of the form. Fired on blur only, so one
    // completed value costs one request instead of one per keystroke. Advisory
    // throughout: it never gates validation and never blocks or delays submit,
    // which saves whatever is in the field at the time.
    let mut probe_website = move || {
        let typed = website.read().trim().to_string();
        if typed.is_empty() || typed == website_probed() {
            return;
        }
        let normalized = match validate_website_field(&typed) {
            Ok(Some(url)) => url,
            // Blank returns above, so this arm is unreachable; it exists so
            // the match is total rather than discarding the value.
            Ok(None) => return,
            // Nothing to probe, and the message is shown now rather than
            // dropped and re-derived at submit. `oninput` clears it again as
            // soon as the user resumes typing.
            Err(msg) => {
                website_err.set(msg);
                website_note.set(String::new());
                return;
            }
        };
        website_probed.set(typed);
        website_note.set(format!("Checking {}…", website_host(&normalized)));
        spawn(async move {
            #[cfg(feature = "app")]
            {
                // `/contacts` is where the server nests the contacts router
                // (`api/router.rs`), so the probe sits beside the company
                // create/edit calls above, not at a bare `/companies/...`.
                let path = format!(
                    "/contacts/companies/website-probe?url={}",
                    urlencoding_minimal(&normalized)
                );
                match crate::hooks::fetch::api::get_authed::<WebsiteProbe>(&path).await {
                    Ok(probe) => {
                        // A site that answered replaces the value with the
                        // address that actually answered; anything else keeps
                        // the normalized value the user typed.
                        if probe.reachable {
                            if let Some(canonical) = probe.canonical_url.clone() {
                                website.set(canonical.clone());
                                website_probed.set(canonical);
                            }
                        }
                        website_note.set(website_probe_note(&normalized, &probe));
                    }
                    Err(e) => {
                        // Logged with the underlying cause before the note is
                        // rendered, so a probe that failed is never a silent
                        // no-op (error-visibility rule).
                        tracing::warn!("website probe for {normalized} failed: {e}");
                        website_note.set(website_unreachable_note(&normalized, "the check failed"));
                    }
                }
            }
        });
    };

    let handle_submit = move |e: FormEvent| {
        e.prevent_default();
        error.set(String::new());
        name_err.set(String::new());
        type_err.set(String::new());
        status_err.set(String::new());
        website_err.set(String::new());
        phone_err.set(String::new());
        fax_err.set(String::new());
        postal_err.set(String::new());
        line1_err.set(String::new());
        line2_err.set(String::new());
        city_err.set(String::new());
        // validate the formatted/structured fields inline before submit
        // and report ALL failures at once, each in its own
        // inline slot, then focus the first invalid field. The bespoke validators
        // parse-and-return the typed values the body uses, so they are kept; the
        // results are carried past the single bail and unwrapped once validation
        // passes.
        // SPEC-7.5.2: collect every field's failure in one pass, then focus
        // the first invalid field in on-screen order.
        let mut guard = FormGuard::new();
        let name_res = validate_name_field(&name.read());
        if let Err(msg) = &name_res {
            name_err.set(msg.clone());
            guard.note_invalid(Some("name"));
        }
        // the request DTO types these as enums, so the select's
        // string is read here rather than sent for the server to reject.
        let type_res = parse_company_type(&company_type.read());
        if let Err(msg) = &type_res {
            tracing::warn!("company type \"{}\" is unknown here", company_type.read());
            type_err.set(msg.clone());
            guard.note_invalid(Some("type"));
        }
        let status_res = parse_company_status(&status.read());
        if let Err(msg) = &status_res {
            tracing::warn!("company status \"{}\" is unknown here", status.read());
            status_err.set(msg.clone());
            guard.note_invalid(Some("status"));
        }
        let website_res = validate_website_field(&website.read());
        if let Err(msg) = &website_res {
            website_err.set(msg.clone());
            guard.note_invalid(Some("website"));
        }
        let phone_res = validate_phone_field(&phone.read(), "Phone");
        if let Err(msg) = &phone_res {
            phone_err.set(msg.clone());
            guard.note_invalid(Some("phone"));
        }
        let fax_res = validate_phone_field(&fax.read(), "Fax");
        if let Err(msg) = &fax_res {
            fax_err.set(msg.clone());
            guard.note_invalid(Some("fax"));
        }
        let postal_res = validate_postal_field(&postal.read());
        if let Err(msg) = &postal_res {
            postal_err.set(msg.clone());
            guard.note_invalid(Some("address_postal_code"));
        }
        // bound the free-text address fields and reject control chars,
        // matching the inline-validation standard of the rest of the form.
        if let Err(msg) = validate_address_text(&line1.read(), "Street", 255) {
            line1_err.set(msg);
            guard.note_invalid(Some("address_line1"));
        }
        if let Err(msg) = validate_address_text(&line2.read(), "Street (line 2)", 255) {
            line2_err.set(msg);
            guard.note_invalid(Some("address_line2"));
        }
        if let Err(msg) = validate_address_text(&city.read(), "City", 100) {
            city_err.set(msg);
            guard.note_invalid(Some("address_city"));
        }
        if guard.blocked() {
            return;
        }
        let name_value = name_res.expect("name validated above");
        let type_value = type_res.expect("company type validated above");
        let status_value = status_res.expect("status validated above");
        let website_value = website_res.expect("website validated above");
        let phone_value = phone_res.expect("phone validated above");
        let fax_value = fax_res.expect("fax validated above");
        let postal_value = postal_res.expect("postal validated above");
        // US-only. A blank country defaults to "US"; a preserved
        // legacy value passes through unchanged.
        let country_value = {
            let c = country.read().trim().to_string();
            if c.is_empty() {
                "US".to_string()
            } else {
                c
            }
        };
        is_submitting.set(true);
        let body = CompanyFormBody {
            name: name_value,
            company_type: type_value,
            status: status_value,
            industry: optional_string(&industry.read()),
            website: website_value,
            phone: phone_value,
            fax: fax_value,
            address: Address {
                line1: optional_string(&line1.read()),
                line2: optional_string(&line2.read()),
                city: optional_string(&city.read()),
                state: optional_string(&state.read()),
                postal_code: postal_value,
                country: Some(country_value),
            },
            notes: clearable_string(&notes.read()),
        };
        let mode = mode.clone();
        let signals = CompanySubmitSignals {
            error,
            name_err,
            website_err,
            phone_err,
            fax_err,
            postal_err,
        };
        spawn(async move {
            #[cfg(feature = "app")]
            {
                // Duplicate-save guard (Create only): a typed name
                // matching an existing active company is offered as "Use
                // existing" before the POST fires, instead of relying
                // solely on the server's 409 to catch it after the fact.
                if matches!(mode, CompanyFormMode::Create) {
                    match find_existing_company(&body.name).await {
                        Ok(Some(found)) => {
                            duplicate_match.set(Some(found));
                            pending_create.set(Some(body));
                            is_submitting.set(false);
                            return;
                        }
                        Ok(None) => {}
                        Err(err) => {
                            tracing::warn!("duplicate company lookup failed: {err}");
                        }
                    }
                }
                submit_company_mutation(body, mode, navigator, is_submitting, signals).await;
            }
            is_submitting.set(false);
        });
    };

    rsx! {
        if let Some((existing_id, existing_name)) = duplicate_match.read().clone() {
            Modal {
                open: true,
                title: "Use existing company?".to_string(),
                onclose: move |_| {
                    duplicate_match.set(None);
                    pending_create.set(None);
                },
                footer: rsx! {
                    Button {
                        variant: ButtonVariant::Secondary,
                        onclick: move |_| {
                            duplicate_match.set(None);
                            pending_create.set(None);
                        },
                        "Cancel"
                    }
                    Button {
                        variant: ButtonVariant::Secondary,
                        onclick: move |_| {
                            duplicate_match.set(None);
                            let taken = pending_create.write().take();
                            if let Some(body) = taken {
                                is_submitting.set(true);
                                let signals = CompanySubmitSignals {
                                    error,
                                    name_err,
                                    website_err,
                                    phone_err,
                                    fax_err,
                                    postal_err,
                                };
                                spawn(async move {
                                    #[cfg(feature = "app")]
                                    submit_company_mutation(
                                        body,
                                        CompanyFormMode::Create,
                                        navigator,
                                        is_submitting,
                                        signals,
                                    )
                                    .await;
                                    is_submitting.set(false);
                                });
                            }
                        },
                        "Create anyway"
                    }
                    Button {
                        variant: ButtonVariant::Primary,
                        onclick: move |_| {
                            pending_create.set(None);
                            duplicate_match.set(None);
                            navigator.push(Route::CompanyDetail { id: existing_id.clone() });
                        },
                        "Use existing"
                    }
                },
                p { class: "text-sm text-content",
                    "A company named \"{existing_name}\" already exists. Use the existing company instead of creating a duplicate?"
                }
            }
        }
        Card {
            form {
                class: "space-y-6",
                onsubmit: handle_submit,

                if !error.read().is_empty() {
                    ErrorBanner { "{error.read()}" }
                }

                div { class: "grid grid-cols-1 gap-6 sm:grid-cols-2",
                    crate::components::Input {
                        name: "name",
                        label: "Company Name",
                        placeholder: "Enter company name",
                        required: true,
                        // Mirror the server cap (CreateCompanyRequest.name: max 255).
                        maxlength: 255,
                        value: name.read().clone(),
                        error: name_err(),
                        oninput: clear_on_edit(name, name_err),
                    }
                    Select {
                        name: "type",
                        label: "Company Type",
                        options: type_options,
                        value: company_type.read().clone(),
                        error: type_err(),
                        onchange: move |e: FormEvent| {
                            type_err.set(String::new());
                            company_type.set(e.value());
                        },
                    }
                    Select {
                        name: "status",
                        label: "Status",
                        options: status_options,
                        error: status_err(),
                        // say what archiving DOES, because the
                        // alternative the user was reaching for is Delete, and
                        // the difference that matters to them is whether the
                        // company's history survives.
                        help: "Inactive archives the company: its history is kept and it drops out of the default lists and pickers.",
                        value: status.read().clone(),
                        onchange: move |e: FormEvent| {
                            status_err.set(String::new());
                            status.set(e.value());
                        },
                    }
                    crate::components::SuggestInput {
                        name: "industry",
                        label: "Industry",
                        suggestions: industry_suggestions.clone(),
                        help: "Pick a standard industry or type your own.",
                        value: industry.read().clone(),
                        oninput: move |v: String| industry.set(v),
                    }
                    crate::components::Input {
                        name: "website",
                        label: "Website",
                        placeholder: "example.com",
                        maxlength: 255,
                        value: website.read().clone(),
                        error: website_err(),
                        // the probe's note. `Input` renders `help`
                        // only when no error is showing, so an inline
                        // validation error takes precedence with no extra
                        // logic here.
                        help: website_note(),
                        oninput: move |e: FormEvent| {
                            // Clear the blur-time message as soon as the value
                            // is being corrected.
                            website_err.set(String::new());
                            website.set(e.value());
                        },
                        onblur: move |_| probe_website(),
                    }
                    crate::components::Input {
                        name: "phone",
                        label: "Phone",
                        r#type: "tel",
                        inputmode: "tel",
                        autocomplete: "tel",
                        placeholder: "(555) 555-5555",
                        value: phone.read().clone(),
                        error: phone_err(),
                        oninput: clear_on_edit(phone, phone_err),
                    }
                    crate::components::Input {
                        name: "fax",
                        label: "Fax",
                        placeholder: "(555) 555-5555",
                        value: fax.read().clone(),
                        error: fax_err(),
                        oninput: clear_on_edit(fax, fax_err),
                    }
                }

                h3 { class: "text-sm font-medium text-content",
                    "Address"
                }
                div { class: "grid grid-cols-1 gap-6 sm:grid-cols-2",
                    crate::components::Input {
                        name: "address_line1",
                        label: "Street",
                        maxlength: 255,
                        value: line1.read().clone(),
                        error: line1_err(),
                        oninput: clear_on_edit(line1, line1_err),
                    }
                    crate::components::Input {
                        name: "address_line2",
                        label: "Street (line 2)",
                        maxlength: 255,
                        value: line2.read().clone(),
                        error: line2_err(),
                        oninput: clear_on_edit(line2, line2_err),
                    }
                    crate::components::Input {
                        name: "address_city",
                        label: "City",
                        maxlength: 100,
                        value: city.read().clone(),
                        error: city_err(),
                        oninput: clear_on_edit(city, city_err),
                    }
                    Select {
                        name: "address_state",
                        label: "State / Region",
                        options: state_options,
                        value: state.read().clone(),
                        onchange: move |e: FormEvent| state.set(e.value()),
                    }
                    crate::components::Input {
                        name: "address_postal_code",
                        label: "Postal Code",
                        // Matches the client postal rule (max 12 chars).
                        maxlength: 12,
                        value: postal.read().clone(),
                        error: postal_err(),
                        oninput: clear_on_edit(postal, postal_err),
                    }
                    Select {
                        name: "address_country",
                        label: "Country",
                        // US-only. A blank value displays/saves as US.
                        options: country_options,
                        value: country.read().clone(),
                        onchange: move |e: FormEvent| country.set(e.value()),
                    }
                }

                // David's ask, and the reason it is the shared
                // editor rather than a textarea: every other Markdown surface
                // in the app went through to get here, and a second
                // implementation would be the one thing that ticket exists to
                // prevent.
                crate::components::MarkdownEditor {
                    name: "company_notes".to_string(),
                    label: "Notes".to_string(),
                    placeholder: "Anything worth knowing about this company.".to_string(),
                    rows: 8,
                    views: true,
                    view_pref_key: "company_notes_view_mode".to_string(),
                    disabled: !can_mutate,
                    value: notes.read().clone(),
                    oninput: move |next: String| notes.set(next),
                }

                div { class: "flex justify-end space-x-3",
                    LinkButton {
                        to: cancel_route.clone(), variant: ButtonVariant::Secondary, "Cancel" }
                    if can_write {
                        Button {
                            r#type: "submit",
                            variant: ButtonVariant::Primary,
                            loading: *is_submitting.read(),
                            // block the submit while the server is down.
                            disabled: !can_mutate,
                            title: (!can_mutate).then(|| "Can't save while the server is unreachable".to_string()),
                            "{submit_label}"
                        }
                    }
                }
            }
        }
    }
}

/// a field the user must be able to empty again.
///
/// `optional_string` below sends JSON null for a blank field, and the server's
/// company and contact updates add `notes = $n` to the UPDATE only when the
/// key carries a value (the server pins this). A null therefore means "leave it
/// alone", not "erase it": a user who deletes their notes and saves would get
/// a 200 and find the old text still there. An empty string is what clears it.
///
/// The same reasoning already governs `company_name`, which this form sends as
/// `""` when a company is linked.
fn clearable_string(value: &str) -> String {
    value.trim().to_string()
}

fn optional_string(value: &str) -> Option<String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

// ---- the form values the request DTOs do not type as strings ----
//
// Each select below offers the wire values and, where a record can carry one
// outside them, the value the server sent for this record. A parse failure
// therefore means the server grew a variant this
// client does not know, which is worth saying on the field rather than sending
// for the server to reject.

/// The Company Type select's value, as `Create`/`UpdateCompanyRequest` type it.
fn parse_company_type(raw: &str) -> Result<CompanyType, String> {
    let trimmed = raw.trim();
    CompanyType::from_str(trimmed)
        .ok_or_else(|| format!("\"{trimmed}\" is not a company type this app can save."))
}

/// The Status select's value, as `Create`/`UpdateCompanyRequest` type it.
fn parse_company_status(raw: &str) -> Result<CompanyStatus, String> {
    let trimmed = raw.trim();
    CompanyStatus::from_str(trimmed)
        .ok_or_else(|| format!("\"{trimmed}\" is not a status this app can save."))
}

/// The contact form's Type select, as `Create`/`UpdateContactRequest` type it.
fn parse_contact_type(raw: &str) -> Result<ContactType, String> {
    let trimmed = raw.trim();
    ContactType::from_str(trimmed)
        .ok_or_else(|| format!("\"{trimmed}\" is not a contact type this app can save."))
}

// ---- client-side field validation, mirroring the server
// rules so the user gets immediate per-field feedback instead of a server error.

/// Validate an optional phone field. Blank -> `Ok(None)`. Otherwise strips
/// common formatting (spaces, dashes, parens, dots) and requires E.164: an
/// optional leading `+` then 2-15 digits, the first 1-9. Returns the normalized
/// value or an inline error message. `label` names the field in the message.
/// Validate the required company name, mirroring the server's
/// `validate_company_name` rule: trim, reject empty or
/// whitespace-only input, and reject control characters. On success returns the
/// trimmed name so the client surfaces the "Company name is required" cue inline
/// before any request instead of bouncing off an opaque server 422.
///
/// `is_control` is true only for `Cc`, so it let U+200B and U+FEFF
/// through and the app stored them, making `Acme\u{200B}` a second record
/// indistinguishable from `Acme` on screen. The invisibles are stripped rather
/// than rejected, because the user cannot see the character and so cannot act
/// on a message about it; a real control character stays an error.
fn validate_name_field(raw: &str) -> Result<String, String> {
    let cleaned = crate::utils::text::strip_invisible(raw);
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        return Err("Company name is required.".to_string());
    }
    if trimmed.chars().any(|c| c.is_control()) {
        return Err("Company name must not contain control characters.".to_string());
    }
    Ok(trimmed.to_string())
}

/// render a stored canonical phone number with readable
/// separators so contacts and companies don't display as a raw run of
/// digits. The server stores phone numbers as the trimmed-formatting
/// output of [`validate_phone_field`] (digits with an optional leading
/// `+`); this helper reverses that for the read surface.
///
/// Rules: a 10-digit US number renders as `(555) 123-4567`; an 11-digit
/// number starting with `1` renders as `+1 (555) 123-4567`; anything
/// else (E.164 with a non-US country code, partial entry, legacy
/// payloads with extensions) passes through unchanged so we never
/// mangle a non-NANP number into a US shape. Empty input renders as the
/// empty string so callers can chain `.unwrap_or_default()`.
pub fn format_phone(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let digits: String = trimmed.chars().filter(|c| c.is_ascii_digit()).collect();
    match digits.len() {
        10 => format!("({}) {}-{}", &digits[0..3], &digits[3..6], &digits[6..10]),
        11 if digits.starts_with('1') => format!(
            "+1 ({}) {}-{}",
            &digits[1..4],
            &digits[4..7],
            &digits[7..11]
        ),
        _ => trimmed.to_string(),
    }
}

fn validate_phone_field(raw: &str, label: &str) -> Result<Option<String>, String> {
    // `clean_strict` removes the characters that render as nothing
    // (U+200B, U+FEFF, the soft hyphen, the bidi marks) and folds every exotic
    // space onto a plain one. The strip set below then drops whitespace via
    // `char::is_whitespace` rather than the three hardcoded space characters it
    // used to name, which missed U+202F, U+2007, U+3000 and the rest and let
    // them reach the E.164 check as "not a digit".
    let raw = crate::utils::text::clean_strict(raw);
    let normalized: String = raw
        .chars()
        .filter(|c| !c.is_whitespace() && !matches!(c, '-' | '(' | ')' | '.'))
        .collect();
    if normalized.is_empty() {
        return Ok(None);
    }
    let digits = normalized.strip_prefix('+').unwrap_or(&normalized);
    let valid = (2..=15).contains(&digits.len())
        && digits.bytes().all(|b| b.is_ascii_digit())
        && digits
            .as_bytes()
            .first()
            .is_some_and(|&b| (b'1'..=b'9').contains(&b));
    if valid {
        Ok(Some(normalized))
    } else {
        Err(format!(
            "{label} must be a valid phone number (e.g. +14155551234)."
        ))
    }
}

// ---- a contact's typed phone list and company links.

/// The five `contact_phones.phone_type` values the CHECK constraint
/// allows, paired with their labels and in the order the form offers them.
// SPEC-7.3.5: exactly these five values, in this order.
const PHONE_TYPES: &[(&str, &str)] = &[
    ("mobile", "Mobile"),
    ("work", "Work"),
    ("home", "Home"),
    ("fax", "Fax"),
    ("other", "Other"),
];

/// Coerce a form value onto one of the wire values. Anything unrecognized
/// becomes `other`, which is the server's own default for the column, and is
/// why this coercion is not a refusal like the other parses: the
/// select's own options are `PHONE_TYPES` and `PhoneType::default()` is `Other`.
fn normalize_phone_type(raw: &str) -> PhoneType {
    PhoneType::from_str(raw).unwrap_or_default()
}

/// Label a stored `phone_type` for the read surfaces. An unknown value (a
/// server that grew a sixth type) passes through verbatim rather than
/// vanishing, the same rule [`humanize_contact_type`] follows.
fn humanize_phone_type(raw: &str) -> String {
    PHONE_TYPES
        .iter()
        .find(|(value, _)| *value == raw)
        .map(|(_, label)| (*label).to_string())
        .unwrap_or_else(|| raw.to_string())
}

/// Render one phone entry as the read surfaces show it: the number with
/// separators and its extension when it has one.
fn format_phone_entry(number: &str, extension: Option<&str>) -> String {
    let base = format_phone(number);
    match extension.map(str::trim).filter(|e| !e.is_empty()) {
        Some(ext) => format!("{base} ext. {ext}"),
        None => base,
    }
}

/// The entry a list view shows for a contact: the one flagged primary, else
/// the first. promotes the first entry when none is flagged, so this
/// mirrors what the server stored.
fn primary_entry<T>(entries: &[T], is_primary: impl Fn(&T) -> bool) -> Option<&T> {
    entries
        .iter()
        .find(|e| is_primary(e))
        .or_else(|| entries.first())
}

/// The contacts-list Phone cell: the primary number with its type, e.g.
/// "Mobile (904) 210-8340". Falls back to the `phone` mirror when the server
/// sent no list, so a earlier response still fills the column.
fn primary_phone_label(phones: &[RemotePhone], fallback: &str) -> String {
    match primary_entry(phones, |p| p.is_primary) {
        Some(entry) => {
            let number = format_phone_entry(&entry.number, entry.extension.as_deref());
            let label = humanize_phone_type(&entry.phone_type);
            if label.is_empty() {
                number
            } else {
                format!("{label} {number}")
            }
        }
        None => format_phone(fallback),
    }
}

/// The row index in a server field name of the form `phones[2].number`, which
/// is how identifies the entry that failed. `None` for any other field
/// name, which keeps the existing mapping untouched.
fn phone_row_index(field: &str) -> Option<usize> {
    let (index, _) = field.strip_prefix("phones[")?.split_once(']')?;
    index.parse().ok()
}

/// Translate a server field name like `phones[0].number` into the UI row
/// index that produced that posted entry. `row_indexes[i]` is the UI row
/// index of the entry at posted position `i`; a blank row that was dropped
/// before send has no posted position, so a 422 on `phones[0]` can refer
/// to a UI row other than 0. Returns `None` when the field is not a phones
/// index or when the server index has no mapping, which lets the caller
/// fall through to the top-of-form banner.
fn mapped_phone_row_index(field: &str, row_indexes: &[usize]) -> Option<usize> {
    let server_index = phone_row_index(field)?;
    row_indexes.get(server_index).copied()
}

/// The contacts-list Company cell suffix: "+N" for the links beyond the one
/// shown, empty when the contact links at most one company.
fn extra_company_suffix(total: usize) -> String {
    if total > 1 {
        format!("+{}", total - 1)
    } else {
        String::new()
    }
}

/// Validate an optional ISO 3166-1 alpha-2 country code. Blank -> `Ok(None)`.
/// Requires exactly two ASCII letters (normalized to uppercase). The server
/// checks membership against the official set.
fn validate_country_field(raw: &str) -> Result<Option<String>, String> {
    // a country code admits no invisible character anywhere.
    let cleaned = crate::utils::text::clean_strict(raw);
    let trimmed = cleaned.as_str();
    if trimmed.is_empty() {
        return Ok(None);
    }
    if trimmed.len() == 2 && trimmed.bytes().all(|b| b.is_ascii_alphabetic()) {
        Ok(Some(trimmed.to_ascii_uppercase()))
    } else {
        Err("Country must be a 2-letter ISO code (e.g. US).".to_string())
    }
}

/// validate an optional free-text address field. Blank is accepted.
/// Otherwise it must be within `max` characters and free of control characters
/// (which includes NUL, rejected by Postgres anyway). Gating only - the body
/// keeps sending the `optional_string` form.
fn validate_address_text(raw: &str, label: &str, max: usize) -> Result<(), String> {
    // `is_control` covers only `Cc`, so an invisible `Cf` character
    // used to pass this gate and get stored. Strip those first, then keep
    // rejecting the real control characters.
    let cleaned = crate::utils::text::strip_invisible(raw);
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        return Ok(());
    }
    if trimmed.chars().count() > max {
        return Err(format!("{label} must be {max} characters or fewer."));
    }
    if trimmed.chars().any(|c| c.is_control()) {
        return Err(format!("{label} contains invalid characters."));
    }
    Ok(())
}

/// Validate an optional postal code. Blank -> `Ok(None)`. Otherwise 2-12
/// characters of letters, digits, spaces, or hyphens.
fn validate_postal_field(raw: &str) -> Result<Option<String>, String> {
    // the charset below is ASCII-only, so an invisible character
    // rejected the code with a message naming characters the user cannot see.
    let cleaned = crate::utils::text::clean_strict(raw);
    let trimmed = cleaned.as_str();
    if trimmed.is_empty() {
        return Ok(None);
    }
    let len_ok = (2..=12).contains(&trimmed.chars().count());
    let charset_ok = trimmed
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == ' ' || c == '-');
    if len_ok && charset_ok {
        Ok(Some(trimmed.to_string()))
    } else {
        Err("Postal code must be 2-12 letters, digits, spaces, or hyphens.".to_string())
    }
}

/// Validate an optional Website URL. Blank -> `Ok(None)`. An explicit
/// `http`/`https` scheme passes through unchanged; a scheme-less value is
/// treated as a bare host and normalized to `https://<value>`,
/// which is what the server's own deserializer does. Any other
/// scheme (`javascript:`, `data:`, `vbscript:`, `mailto:`, ...) and any value
/// carrying whitespace or control characters is still rejected with an inline
/// message *before* any request, so the user learns Website is the problem
/// instead of hitting an opaque server 422. The scheme check
/// reuses `utils::url::scheme_of`, the same whitespace-collapsing detection
/// `safe_href` applies at render time, so `java\tscript:` cannot slip through.
// SPEC-7.4.1: rejects whitespace/control chars, non-http(s) schemes, and an
// empty host; normalizes a host-shaped value to https://, else MSG below.
fn validate_website_field(raw: &str) -> Result<Option<String>, String> {
    // an invisible character never belongs in a URL either, and it
    // is one more way a scheme can disguise itself from the check below.
    let cleaned = crate::utils::text::clean_strict(raw);
    let trimmed = cleaned.as_str();
    if trimmed.is_empty() {
        return Ok(None);
    }
    const MSG: &str =
        "Website must be a domain or http(s) URL (e.g. example.com or https://example.com).";
    // Whitespace and control characters never belong in a URL whatever the
    // scheme, and they are how `java\tscript:` disguises itself.
    if trimmed
        .chars()
        .any(|c| c.is_whitespace() || (c as u32) < 0x20)
    {
        return Err(MSG.to_string());
    }
    match crate::utils::url::scheme_of(trimmed).as_deref() {
        // Require `scheme://host` with a non-empty host, so `http://` and
        // `http:/x` are rejected.
        Some("http") | Some("https") => {
            let host = trimmed
                .split_once("://")
                .map(|(_, rest)| rest)
                .unwrap_or("")
                .split(['/', '?', '#'])
                .next()
                .unwrap_or("");
            if host.is_empty() {
                return Err(MSG.to_string());
            }
            Ok(Some(trimmed.to_string()))
        }
        // Any other explicit scheme stays rejected.
        Some(_) => Err(MSG.to_string()),
        // Scheme-less: a bare host, so add the scheme the product wants and
        // keep whatever path, query or fragment was typed after it.
        None => {
            let authority = trimmed.split(['/', '?', '#']).next().unwrap_or("");
            if !is_host_like(authority) {
                return Err(MSG.to_string());
            }
            Ok(Some(format!("https://{trimmed}")))
        }
    }
}

/// Whether `host` can be the host of a public web address: host-legal
/// characters only, and at least one dot with a non-empty label either side,
/// so `localhost` and `no-dot` are not silently turned into `https://` URLs
/// the server cannot resolve.
///
/// No port is accepted here, and none can reach this function: a `:` before
/// the first `/` is what `scheme_of` reads as a scheme, so `example.com:8443`
/// is rejected above as an unknown scheme. The server allows ports 80 and 443
/// only, so nothing useful is lost.
// SPEC-7.4.1: at least two non-empty, dot-separated, host-charset labels.
fn is_host_like(host: &str) -> bool {
    if !host
        .chars()
        .all(|c| c.is_alphanumeric() || c == '-' || c == '.')
    {
        return false;
    }
    let labels: Vec<&str> = host.split('.').collect();
    labels.len() >= 2 && labels.iter().all(|l| !l.is_empty())
}

/// The host of a normalized `https://...` value, for the probe note. The value
/// always carries a scheme (it came out of [`validate_website_field`]), so the
/// fallbacks below are unreachable rather than lossy.
fn website_host(normalized: &str) -> String {
    normalized
        .split_once("://")
        .map(|(_, rest)| rest)
        .unwrap_or(normalized)
        .split(['/', '?', '#'])
        .next()
        .unwrap_or(normalized)
        .to_string()
}

/// `GET /companies/website-probe` response. Only the fields the note below
/// renders are deserialized; the rest of the body is ignored. The server now
/// sends `redirect_truncated` on every response, so the flag is required here
/// and a missing field is a wire-shape regression the deserializer surfaces.
#[derive(Debug, Clone, PartialEq, Deserialize)]
struct WebsiteProbe {
    reachable: bool,
    canonical_url: Option<String>,
    #[serde(default)]
    http_redirects_to_https: bool,
    #[serde(default)]
    www_change: String,
    unreachable_reason: Option<String>,
    redirect_truncated: bool,
}

/// Human-readable note for a probe that answered, rendered under the field.
/// `normalized` is the value the probe was given, so an unreachable site still
/// tells the user exactly what will be saved.
fn website_probe_note(normalized: &str, probe: &WebsiteProbe) -> String {
    if !probe.reachable {
        let reason = match probe.unreachable_reason.as_deref() {
            Some("dns") => "no DNS record",
            Some("timeout") => "timeout",
            Some("tls") => "TLS error",
            Some("refused") => "connection refused",
            Some("blocked_host") => "address not reachable from the internet",
            // A reason the client does not know is still shown, never dropped.
            Some(other) => other,
            None => "no reason given",
        };
        return website_unreachable_note(normalized, reason);
    }
    let Some(canonical) = probe.canonical_url.as_deref() else {
        // Reachable with no canonical URL is not a shape the server produces;
        // say so rather than presenting the probe as having settled anything.
        return format!(
            "{} answered but reported no address. Saving as {normalized}.",
            website_host(normalized)
        );
    };
    let mut changes: Vec<&str> = Vec::new();
    if probe.http_redirects_to_https {
        changes.push("http redirects to https");
    }
    match probe.www_change.as_str() {
        "added" => changes.push("www added"),
        "removed" => changes.push("www removed"),
        _ => {}
    }
    if probe.redirect_truncated {
        changes.push("site redirects again; not followed");
    }
    if changes.is_empty() {
        format!("Resolved to {canonical}")
    } else {
        format!("Resolved to {canonical} ({})", changes.join(", "))
    }
}

/// Note for a site the probe could not resolve, and for a probe request that
/// failed outright. Names the value that will be saved either way, because the
/// probe is advisory and never blocks the form.
fn website_unreachable_note(normalized: &str, reason: &str) -> String {
    format!(
        "Could not reach {} ({reason}). Saving as {normalized}.",
        website_host(normalized)
    )
}

/// Validate an optional IANA time zone. Blank -> `Ok(None)`. A light client
/// check (must look like `Area/Location` with no spaces) that catches the
/// common `America/New York` mistake; the server is authoritative.
fn validate_timezone_field(raw: &str) -> Result<Option<String>, String> {
    // an IANA name is ASCII, so strip the invisibles before the
    // "no spaces, has a slash" shape check.
    let cleaned = crate::utils::text::clean_strict(raw);
    let trimmed = cleaned.as_str();
    if trimmed.is_empty() {
        return Ok(None);
    }
    if !trimmed.contains(' ') && trimmed.contains('/') {
        Ok(Some(trimmed.to_string()))
    } else {
        Err("Time zone must be an IANA name (e.g. America/New_York).".to_string())
    }
}

/// Company detail page
#[derive(Props, Clone, PartialEq)]
pub struct CompanyDetailPageProps {
    pub id: String,
}

// SPEC-7.1.3/SPEC-7.6.1: renders the record plus independent per-card
// resources; one card's failure or slow load must not block another's.
#[component]
pub fn CompanyDetailPage(props: CompanyDetailPageProps) -> Element {
    let company_id_str = props.id.clone();
    let company_id_for_resource = company_id_str.clone();
    let company_id_for_contacts = company_id_str.clone();
    let company_id_for_sites = company_id_str.clone();
    let company_id_for_tickets = company_id_str.clone();
    let company_id_for_contracts = company_id_str.clone();
    let company_id_for_projects = company_id_str.clone();
    let company_id_for_invoices = company_id_str.clone();
    let company_id_for_assets = company_id_str.clone();
    let company_id_for_edit = company_id_str.clone();
    let company_id_for_delete = company_id_str.clone();
    let company_id_for_documentation = company_id_str.clone();

    // the company record is this detail page's primary resource
    // (the child-list resources below are secondary and keep degrading to
    // their own empty/error cards). Subscribe to reachability so it
    // auto-refetches on reconnect.
    let mut company_resource = use_resource(move || {
        let id = company_id_for_resource.clone();
        async move {
            let _gen = crate::hooks::fetch::active_tenant_generation();
            let _gen_co = crate::hooks::fetch::active_companies_generation();
            let _reachable = crate::hooks::use_server_reachable();
            crate::hooks::fetch::api::get_authed::<CompanyDetail>(&format!(
                "/contacts/companies/{id}"
            ))
            .await
            .inspect_err(|e| tracing::error!("company detail load failed for {id}: {e}"))
            .ok()
        }
    });
    let mut contacts_resource = use_resource(move || {
        let id = company_id_for_contacts.clone();
        async move {
            let _gen = crate::hooks::fetch::active_tenant_generation();
            let _gen_c = crate::hooks::fetch::active_contacts_generation();
            // Server returns a paginated envelope `{data, meta}`, not a
            // bare `Vec`. Decoding into `Vec<RemoteContact>` always fails
            // here and `.ok()` swallowed it as `None`, rendering the
            // "Could not load contacts" empty state.
            // cap the preview fetch (was uncapped) so a company
            // with many contacts no longer pulls every row inline. The card
            // shows the first 5 in a collapsible and `meta.total` reports the
            // full count.
            crate::hooks::fetch::api::get_authed::<PaginatedContacts>(&format!(
                "/contacts/companies/{id}/contacts?per_page=5"
            ))
            .await
            .inspect_err(|e| tracing::error!("company contacts preview load failed for {id}: {e}"))
            .ok()
        }
    });
    let sites_resource = use_resource(move || {
        let id = company_id_for_sites.clone();
        async move {
            let _gen = crate::hooks::fetch::active_tenant_generation();
            // fetch every site for the company. The 5-row
            // preview cap combined with the 3-row
            // render cap below hid sites past the third one with no
            // "View all" link to escape to (unlike Contacts /
            // Tickets / Contracts on the same page). Sites per
            // company are small in practice (typical 1-20), so
            // every site renders inline, no separate list page
            // needed. paged, because the old
            // `per_page=200` was clamped to 100 by the server.
            crate::hooks::fetch::api::get_all_authed::<SiteSummary>(&format!(
                "/contacts/companies/{id}/sites"
            ))
            .await
            .inspect_err(|e| tracing::error!("company sites load failed for {id}: {e}"))
            .ok()
        }
    });
    // SPEC-7.7.4: this and the sibling resources below are
    // CompanyDetailPage's child-relationship cards' full endpoint set.
    let tickets_resource = use_resource(move || {
        let id = company_id_for_tickets.clone();
        async move {
            let _gen = crate::hooks::fetch::active_tenant_generation();
            crate::hooks::fetch::api::get_authed::<PaginatedTicketSummaries>(&format!(
                "/tickets?company_id={id}&per_page=5&{TICKETS_RECENT_SORT}"
            ))
            .await
            .inspect_err(|e| tracing::error!("company tickets load failed for {id}: {e}"))
            .ok()
        }
    });
    // surface the company's other first-class relationships
    // (contracts, projects, invoices, assets) alongside contacts/sites/tickets.
    // Each reuses the module's existing `company_id` list filter; `meta.total`
    // from the same envelope feeds the Statistics counts so no extra count
    // endpoints are needed.
    let contracts_resource = use_resource(move || {
        let id = company_id_for_contracts.clone();
        async move {
            let _gen = crate::hooks::fetch::active_tenant_generation();
            crate::hooks::fetch::api::get_authed::<Paginated<ContractSummary>>(&format!(
                "/contracts?company_id={id}&per_page=5"
            ))
            .await
            .inspect_err(|e| tracing::error!("company contracts load failed for {id}: {e}"))
            .ok()
        }
    });
    let projects_resource = use_resource(move || {
        let id = company_id_for_projects.clone();
        async move {
            let _gen = crate::hooks::fetch::active_tenant_generation();
            crate::hooks::fetch::api::get_authed::<Paginated<ProjectSummary>>(&format!(
                "/projects?company_id={id}&per_page=5"
            ))
            .await
            .inspect_err(|e| tracing::error!("company projects load failed for {id}: {e}"))
            .ok()
        }
    });
    let invoices_resource = use_resource(move || {
        let id = company_id_for_invoices.clone();
        async move {
            let _gen = crate::hooks::fetch::active_tenant_generation();
            crate::hooks::fetch::api::get_authed::<Paginated<InvoiceSummary>>(&format!(
                "/invoices?company_id={id}&per_page=5"
            ))
            .await
            .inspect_err(|e| tracing::error!("company invoices load failed for {id}: {e}"))
            .ok()
        }
    });
    let assets_resource = use_resource(move || {
        let id = company_id_for_assets.clone();
        async move {
            let _gen = crate::hooks::fetch::active_tenant_generation();
            crate::hooks::fetch::api::get_authed::<Paginated<AssetSummary>>(&format!(
                "/assets?company_id={id}&per_page=5"
            ))
            .await
            .inspect_err(|e| tracing::error!("company assets load failed for {id}: {e}"))
            .ok()
        }
    });
    // Asset rows carry only `asset_type_id`; the shared cache resolves it to
    // a human-readable type name in the Assets card.
    let asset_types_resource = crate::hooks::use_asset_types(true);

    let company_id_for_backup = company_id_str.clone();
    let backup_status_resource = use_resource(move || {
        let id = company_id_for_backup.clone();
        async move {
            let _gen = crate::hooks::fetch::active_tenant_generation();
            let _reachable = crate::hooks::use_server_reachable();
            crate::hooks::fetch::api::get_authed::<CompanyBackupStatusWire>(&format!(
                "/status/companies/{id}/backup"
            ))
            .await
            .inspect_err(|e| tracing::error!("company backup status load failed for {id}: {e}"))
            .ok()
        }
    });

    let company_id_for_opps = company_id_str.clone();
    let opportunities_resource = use_resource(move || {
        let id = company_id_for_opps.clone();
        async move {
            let _gen = crate::hooks::fetch::active_tenant_generation();
            let _reachable = crate::hooks::use_server_reachable();
            crate::hooks::fetch::api::get_authed::<Vec<OpportunityWire>>(&format!(
                "/crm/opportunities?company_id={id}&closed=false"
            ))
            .await
            .inspect_err(|e| tracing::error!("company opportunities load failed for {id}: {e}"))
            .ok()
        }
    });

    // tenant branding defaults so the per-Company branding
    // card can render "Inherits from MSP default: X" hints per field.
    // The response is the full Tenant DTO; we only need the `branding`
    // block off it, so a lightweight local decode is enough.
    let tenant_branding_resource = use_resource(move || async move {
        #[derive(serde::Deserialize, Default, Clone)]
        struct TenantSnippet {
            #[serde(default)]
            branding: crate::hooks::branding::TenantBranding,
        }
        let _gen = crate::hooks::fetch::active_tenant_generation();
        crate::hooks::fetch::api::get_authed::<TenantSnippet>("/tenants/current")
            .await
            .inspect_err(|e| tracing::error!("tenant branding load failed: {e}"))
            .ok()
            .map(|t| t.branding)
    });

    // Statistics counts pulled from each list envelope's `meta.total`.
    let contract_count = paginated_total(&contracts_resource);
    let project_count = paginated_total(&projects_resource);
    let invoice_count = paginated_total(&invoices_resource);
    let asset_count = paginated_total(&assets_resource);

    let company_snapshot = company_resource.read_unchecked();
    // while the record is loading, show "Loading…" instead
    // of the generic entity type ("Company"). The previous fallback
    // briefly flashed a generic header until the resource resolved,
    // which read as the wrong company before settling. A loading label
    // is honest about the state.
    let header_title = match &*company_snapshot {
        Some(Some(c)) => c.name.clone(),
        None => "Loading…".to_string(),
        Some(None) => "Company not found".to_string(),
    };
    use_page_title(&header_title);

    let navigator = use_navigator();
    let mut deleting = use_signal(|| false);
    let edit_id = company_id_for_edit.clone();
    let documentation_company_id = company_id_for_documentation.clone();
    let delete_id = company_id_for_delete.clone();
    let mut confirming_delete = use_signal(|| false);
    // what a delete would actually do, from the server.
    // NOT derived from the Statistics card: `open_ticket_count` counts only
    // open tickets while the delete guard counts every one, so a company with
    // closed tickets and none open reads as deletable there and is refused.
    // Fetched when the dialog opens rather than on page load, because a page
    // view is not an intent to delete.
    // SPEC-7.6.2: fetches only while the delete-confirmation dialog is open.
    let preview_id = company_id_str.clone();
    let deletion_preview = use_resource(move || {
        let id = preview_id.clone();
        let open = confirming_delete();
        async move {
            if !open {
                return None;
            }
            let _reachable = crate::hooks::use_server_reachable();
            crate::hooks::fetch::api::get_authed::<DeletionPreview>(&format!(
                "/contacts/companies/{id}/deletion-preview"
            ))
            .await
            // Best-effort: the dialog falls back to its generic warning and the
            // delete still goes to the server, which refuses it if it must.
            .inspect_err(|e| tracing::warn!("deletion preview load failed for {id}: {e}"))
            .ok()
        }
    });
    // why the last delete attempt was refused. The server answers a
    // blocked delete with 400 and an actionable message ("Cannot delete company
    // with existing tickets", or the related-records list); this holds
    // it for the dialog.
    let mut delete_error = use_signal(String::new);
    // the archive alternative offered when a delete is refused.
    let mut archiving = use_signal(|| false);
    // the billing contact, read on its own. The Contacts card
    // preview is capped, so the billing contact need not be in it. The
    // company is read INSIDE the closure so the fetch re-runs once the
    // company has loaded and again after a change.
    let billing_contact_resource = use_resource(move || async move {
        let id = company_resource
            .read_unchecked()
            .clone()
            .flatten()
            .and_then(|c| c.default_billing_contact_id)?;
        let _gen = crate::hooks::fetch::active_tenant_generation();
        crate::hooks::fetch::api::get_authed::<RemoteContact>(&format!("/contacts/contacts/{id}"))
            .await
            // Best-effort: the billing contact's row is simply omitted.
            .inspect_err(|e| tracing::warn!("billing contact load failed for {id}: {e}"))
            .ok()
    });
    let mut show_set_billing = use_signal(|| false);
    // gate the destructive Delete while the server is unreachable.
    let can_mutate = crate::hooks::use_can_mutate();
    // ReadOnly staff: hide Edit/Delete/Archive and every card-level mutation trigger.
    let can_write = crate::hooks::use_auth().read().can_write();
    let on_confirm_delete = move |_: ()| {
        if *deleting.read() {
            return;
        }
        let id = delete_id.clone();
        deleting.set(true);
        delete_error.set(String::new());
        spawn(async move {
            #[cfg(feature = "app")]
            {
                let path = format!("/contacts/companies/{id}");
                // a refusal is a normal outcome here, not an edge
                // case - a company with a single ticket or project cannot be
                // deleted - so it has to be reported. The previous
                // `.is_ok()` discarded the message and closed the dialog, which
                // left the user on the unchanged page with nothing to read and
                // no way to tell a refusal from a dead button. The dialog stays
                // open on failure so the reason sits next to the control that
                // produced it.
                match crate::hooks::fetch::api::delete_authed(&path).await {
                    Ok(()) => {
                        // sibling company views must repaint before navigation.
                        crate::hooks::fetch::bump_companies_generation();
                        crate::hooks::toast::push_toast(
                            crate::components::AlertType::Success,
                            "Company deleted.",
                        );
                        confirming_delete.set(false);
                        navigator.push(Route::CompanyList {});
                    }
                    Err(err) => delete_error.set(err),
                }
            }
            deleting.set(false);
        });
    };

    // a failed load of the primary company while the server is
    // flagged down is an outage, not a missing record - render the honest
    // unavailable state instead of "Could not load company" (kept below for a
    // 4xx while still reachable).
    let fetch_failed = matches!(*company_snapshot, Some(None));
    // read here rather than inside the body's match, because the
    // banner renders above the header and outside that arm.
    let archived_banner = matches!(&*company_snapshot, Some(Some(c)) if c.status == "inactive");
    let reachable = crate::hooks::use_server_reachable();
    if fetch_failed && !reachable {
        return rsx! {
            crate::components::ContentUnavailable { title: "Company".to_string() }
        };
    }

    rsx! {
        {
            let snapshot = deletion_preview.read_unchecked().clone().flatten();
            // AC7: a preview that has not arrived, or failed, must
            // not block the delete. With none, the dialog behaves exactly as it
            // did before this change: a generic warning, the phrase gate, an
            // attempt, and the server's own refusal if it is refused. The
            // delete path never depends on a second request succeeding.
            let preview = snapshot.clone().unwrap_or_default();
            let known = snapshot.is_some();
            let blocked = known && !preview.can_delete;

            // AC1: no hardcoded list of tables. Everything specific
            // comes from the server, so the two cannot drift again.
            let message = if !known {
                "Delete this company? Its sites are removed and its contacts are unlinked, and this cannot be undone."
                    .to_string()
            } else if preview.is_own_company {
                "This is your organisation's own company record, which general and overhead time is logged against. It cannot be deleted."
                    .to_string()
            } else if blocked {
                "This company cannot be deleted while these records exist.".to_string()
            } else {
                "Delete this company? This cannot be undone.".to_string()
            };

            let retained: Vec<DeletionRecords> = preview
                .blocking
                .iter()
                .filter(|r| r.retained)
                .cloned()
                .collect();
            let removable: Vec<DeletionRecords> = preview
                .blocking
                .iter()
                .filter(|r| !r.retained)
                .cloned()
                .collect();
            let effects: Vec<(String, Vec<DeletionRecords>)> = vec![
                ("Removed".to_string(), preview.removed.clone()),
                ("Unlinked, not deleted".to_string(), preview.unlinked.clone()),
            ];

            let archive_id = company_id_str.clone();
            rsx! {
                crate::components::ConfirmDialog {
                    open: confirming_delete(),
                    title: "Delete company".to_string(),
                    message,
                    confirm_text: "Delete".to_string(),
                    cancel_text: if blocked { "Close".to_string() } else { "Cancel".to_string() },
                    destructive: true,
                    // AC5: withheld while blocked, so nobody types a company
                    // name to enable a button that cannot work.
                    blocked,
                    // the delete unlinks and removes, so gate it behind
                    // typing the company name.
                    confirm_phrase: header_title.clone(),
                    error: delete_error.read().clone(),
                    loading: *deleting.read(),
                    body: rsx! {
                        if !retained.is_empty() {
                            div { class: "space-y-1",
                                p { class: "text-xs font-medium text-content",
                                    "Kept as a permanent record, so they are not something to clear:"
                                }
                                ul { class: "list-disc pl-5 text-sm text-muted",
                                    for row in retained.iter() {
                                        li { key: "{row.label}", "{row.count} {row.label}" }
                                    }
                                }
                            }
                        }
                        if !removable.is_empty() {
                            div { class: "mt-2 space-y-1",
                                p { class: "text-xs font-medium text-content",
                                    "Remove or reassign these first, or archive the company instead:"
                                }
                                ul { class: "list-disc pl-5 text-sm text-muted",
                                    for row in removable.iter() {
                                        li { key: "{row.label}", "{row.count} {row.label}" }
                                    }
                                }
                            }
                        }
                        // AC2: what the delete WOULD do, shown whether or not
                        // anything blocks it. On a deletable company this is
                        // the whole point of opening the dialog.
                        for (heading , rows) in effects.iter() {
                            if !rows.is_empty() {
                                div { key: "{heading}", class: "mt-2 space-y-1",
                                    p { class: "text-xs font-medium text-content", "{heading}:" }
                                    ul { class: "list-disc pl-5 text-sm text-muted",
                                        for row in rows.iter() {
                                            li { key: "{row.label}", "{row.count} {row.label}" }
                                        }
                                    }
                                }
                            }
                        }
                    },
                    // AC4: the refusal already names archiving; this makes it a
                    // control rather than an instruction to go and find it.
                    // Absent on the own-company refusal, where archiving is not
                    // the answer either.
                    // SPEC-7.9.1: own tenant record never offered deletion or an
                    // archive bypass; a blocked non-own record offers Archive instead.
                    alternative: (blocked && !preview.is_own_company).then(|| rsx! {
                        Button {
                            variant: ButtonVariant::Secondary,
                            loading: *archiving.read(),
                            disabled: !can_mutate,
                            onclick: move |_| {
                                if *archiving.read() { return; }
                                archiving.set(true);
                                delete_error.set(String::new());
                                let id = archive_id.clone();
                                spawn(async move {
                                    #[cfg(feature = "app")]
                                    {
                                        let path = format!("/contacts/companies/{id}");
                                        let body = UpdateCompanyBody {
                                            status: Some(CompanyStatus::Inactive),
                                            ..UpdateCompanyBody::default()
                                        };
                                        match crate::hooks::fetch::api::put_authed_typed::<
                                            serde_json::Value,
                                            _,
                                        >(&path, &body)
                                            .await
                                        {
                                            Ok(_) => {
                                                crate::hooks::toast::push_toast(
                                                    crate::components::AlertType::Success,
                                                    "Company archived. Its history is kept and it is out of your active lists.",
                                                );
                                                confirming_delete.set(false);
                                                let mut cr = company_resource;
                                                cr.restart();
                                            }
                                            Err(e) => delete_error
                                                .set(format!("Could not archive: {}", e.user_message())),
                                        }
                                    }
                                    #[cfg(not(feature = "app"))]
                                    let _ = &id;
                                    archiving.set(false);
                                });
                            },
                            "Archive instead"
                        }
                    }),
                    onconfirm: on_confirm_delete,
                    oncancel: move |_| {
                        if !*deleting.read() {
                            confirming_delete.set(false);
                            delete_error.set(String::new());
                        }
                    },
                }
            }
        }
        // an archived company is out of the default lists and
        // pickers, so anyone who reaches this page has arrived by a link or a
        // deliberate filter change. Say so at the top: a field in the sidebar
        // is easy to miss, and the consequence (it will not appear where they
        // expect to pick it) is not something a Status badge conveys.
        if archived_banner {
            crate::components::StatusBanner {
                tone: crate::components::BannerTone::Info,
                class: "mb-4",
                "This company is archived. Its history is kept, and it stays out of the default company list and pickers until its status is set back to Active."
            }
        }
        PageHeader {
            title: "{header_title}",
            breadcrumbs: rsx! {
                crate::components::Breadcrumbs {
                    items: vec![
                        crate::components::BreadcrumbItem {
                            label: "Companies".to_string(),
                            route: Some(Route::CompanyList {}),
                        },
                        crate::components::BreadcrumbItem {
                            label: header_title.clone(),
                            route: None,
                        },
                    ],
                }
            },
            actions: rsx! {
                // per-client documentation view. Reaches
                // assets, credential references and runbooks on one
                // screen so a technician working a ticket does not
                // have to visit three pages for the same question.
                LinkButton {
                    to: Route::CompanyDocumentation { company_id: documentation_company_id },
                        variant: ButtonVariant::Secondary,
                        "Documentation"
                    }
                if can_write {
                    LinkButton {
                        to: Route::CompanyEdit { id: edit_id },
                            variant: ButtonVariant::Secondary,
                            "Edit"
                        }
                    Button {
                        variant: ButtonVariant::Danger,
                        loading: *deleting.read(),
                        // block delete while the server is down.
                        disabled: !can_mutate,
                        title: (!can_mutate).then(|| "Can't delete while the server is unreachable".to_string()),
                        onclick: move |_| {
                            if !*deleting.read() {
                                confirming_delete.set(true);
                            }
                        },
                        "Delete"
                    }
                }
            },
        }

        match &*company_snapshot {
            None => rsx! {
                crate::components::DetailSkeleton {}
            },
            Some(None) => rsx! {
                Card {
                    div {
                        class: "py-8 text-center",
                        ErrorBanner { class: "mb-3", "Could not load company." }
                        Link {
                            to: Route::CompanyList {},
                            class: "text-sm text-accent hover:opacity-90",
                            "Back to companies"
                        }
                    }
                }
            },
            Some(Some(company)) => {
                let address_lines = format_mailing_address(&company.address);
                let type_label = humanize_company_type(&company.company_type);
                let is_archived = company.status == "inactive";
                let status_label = match company.status.as_str() {
                    "inactive" => "Inactive (archived)",
                    "prospect" => "Prospect",
                    // Empty from an older server reads as the default the
                    // column itself carries.
                    "" | "active" => "Active",
                    other => other,
                };
                let website = company.website.clone();
                let phone = company.phone.clone();
                let fax = company.fax.clone();
                let industry = company.industry.clone();
                let am_name = company.account_manager_name.clone();
                // the billing contact's row, once its read lands.
                let billing_contact_row = billing_contact_resource.read_unchecked().clone().flatten();
                let notes = company.notes.clone().unwrap_or_default();
                let open_tickets = company.open_ticket_count.unwrap_or(0).max(0);
                let contact_count = company.contact_count.unwrap_or(0).max(0);
                let site_count = company.site_count.unwrap_or(0).max(0);
                rsx! {
                    div { class: "grid grid-cols-1 @5xl:grid-cols-3 gap-6",
                        div { class: "@5xl:col-span-2 space-y-6",
                            // Contacts
                            CompanyContactsCard {
                                company_id: company_id_str.clone(),
                                company_name: company.name.clone(),
                                billing_contact_id: company.default_billing_contact_id,
                                contacts_resource,
                            }
                            // set or change the billing contact.
                            if show_set_billing() {
                                SetBillingContactModal {
                                    company_id: company_id_str.clone(),
                                    current_id: company.default_billing_contact_id.map(|c| c.to_string()),
                                    current_name: billing_contact_row
                                        .as_ref()
                                        .map(|r| format!("{} {}", r.first_name, r.last_name).trim().to_string())
                                        .unwrap_or_default(),
                                    onclose: move |_| show_set_billing.set(false),
                                    onsaved: move |_| {
                                        show_set_billing.set(false);
                                        company_resource.restart();
                                        contacts_resource.restart();
                                    },
                                }
                            }
                            // company-level entry point for
                            // enabling portal access on multiple contacts
                            // from one screen (previously required drilling
                            // into each contact detail page). Fetches its
                            // own uncapped list so the roster reflects
                            // every contact, not just the first 5 the
                            // Contacts card shows.
                            CompanyPortalAccessCard {
                                company_id: company_id_str.clone(),
                                portal_id: company.portal_id,
                                portal_slug: company.portal_slug.clone(),
                                portal_enabled: company.portal_enabled,
                                company_resource,
                            }
                            // (prompt 012): Company-scoped
                            // portal roles. Sits right after the
                            // Contacts + Portal Access cards since
                            // roles are what portal-access grants;
                            // tenant-wide roles stay on Settings >
                            // Contact Roles.
                            CompanyRolesCard {
                                company_id: company_id_str.clone(),
                            }
                            // Sites
                            CompanySitesCard {
                                company_id: company_id_str.clone(),
                                sites_resource,
                                company_resource,
                            }
                            // Recent tickets
                            CompanyTicketsCard {
                                company_id: company_id_str.clone(),
                                company_name: company.name.clone(),
                                tickets_resource,
                            }
                            // Contracts
                            CompanyContractsCard {
                                company_id: company_id_str.clone(),
                                contracts_resource,
                            }
                            // Projects
                            CompanyProjectsCard {
                                company_id: company_id_str.clone(),
                                projects_resource,
                            }
                            // Invoices
                            CompanyInvoicesCard {
                                company_id: company_id_str.clone(),
                                invoices_resource,
                            }
                            // request forms sent to this client,
                            // and the control to send another. Self-fetching,
                            // so it needs no resource threaded from here.
                            crate::pages::request_links::CompanyRequestFormsCard {
                                company_id: company_id_str.clone(),
                                company_name: company.name.clone(),
                            }
                            // Assets
                            CompanyAssetsCard {
                                company_id: company_id_str.clone(),
                                assets_resource,
                                asset_types_resource,
                            }
                            CompanyBackupStatusCard { resource: backup_status_resource }
                            CompanyOpportunitiesCard { resource: opportunities_resource }
                            // Articles scoped to this company; self-fetching so
                            // the detail page needs no new resource threaded
                            // through. The card lists the first few; a "View
                            // all" link opens the per-company KB view.
                            CompanyKbCard {
                                company_id: company_id_str.clone(),
                            }
                            // per-Company branding overrides.
                            // Reads current values off the Company detail
                            // response + tenant defaults for the "Inherits
                            // from MSP default: X" hints. Save PUTs the
                            // Company with a JSONB-merge branding patch.
                            CompanyBrandingCard {
                                company_id: company_id_str.clone(),
                                current: company.branding.clone(),
                                tenant_defaults_resource: tenant_branding_resource,
                                company_resource,
                            }
                            // near the bottom of the record, which
                            // is where David asked for it. Rendered through
                            // the shared component, so it is sanitised by the
                            // same path as every other Markdown surface.
                            // Hidden when empty, following the ticket
                            // description's own rule, so a record nobody has
                            // written on does not grow a blank card.
                            if !notes.trim().is_empty() {
                                Card { title: "Notes",
                                    crate::components::Markdown { content: notes.clone() }
                                }
                            }
                        }
                        // Sidebar
                        div { class: "space-y-6",
                            Card { title: "Details",
                                dl { class: "space-y-4",
                                    div { class: "flex justify-between",
                                        dt { class: "text-sm text-muted", "Type" }
                                        dd { Badge { variant: BadgeVariant::Green, "{type_label}" } }
                                    }
                                    // the field the archive lives in,
                                    // shown for every value rather than only the
                                    // archived one, so "Active" is a fact the
                                    // page states rather than an absence the
                                    // reader has to infer.
                                    div { class: "flex justify-between",
                                        dt { class: "text-sm text-muted", "Status" }
                                        dd {
                                            Badge {
                                                variant: if is_archived { BadgeVariant::Gray } else { BadgeVariant::Green },
                                                "{status_label}"
                                            }
                                        }
                                    }
                                    if let Some(industry) = industry {
                                        if !industry.is_empty() {
                                            div { class: "flex justify-between",
                                                dt { class: "text-sm text-muted", "Industry" }
                                                dd { class: "text-sm", "{industry}" }
                                            }
                                        }
                                    }
                                    if let Some(phone) = phone {
                                        if !phone.is_empty() {
                                            div { class: "flex justify-between",
                                                dt { class: "text-sm text-muted", "Phone" }
                                                // render with separators.
                                                dd { class: "text-sm", {format_phone(&phone)} }
                                            }
                                        }
                                    }
                                    if let Some(fax) = fax {
                                        if !fax.is_empty() {
                                            div { class: "flex justify-between",
                                                dt { class: "text-sm text-muted", "Fax" }
                                                dd { class: "text-sm", {format_phone(&fax)} }
                                            }
                                        }
                                    }
                                    if let Some(website) = website {
                                        if !website.is_empty() {
                                            div { class: "flex justify-between",
                                                dt { class: "text-sm text-muted", "Website" }
                                                dd {
                                                    // Only render a live link when the value carries a
                                                    // safe URL scheme; `javascript:`/`data:`/`vbscript:`
                                                    // values fall back to plain text.
                                                    // SPEC-7.4.2: gates this link even for a value that
                                                    // slipped past SPEC-7.4.1 (an older stored record).
                                                    if let Some(href) = safe_href(&website) {
                                                        a {
                                                            href: "{href}",
                                                            target: "_blank",
                                                            rel: "noopener noreferrer",
                                                            class: "text-sm text-accent hover:opacity-90",
                                                            "{website}"
                                                        }
                                                    } else {
                                                        span { class: "text-sm", "{website}" }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                    if let Some(am) = am_name {
                                        if !am.is_empty() {
                                            div { class: "flex justify-between",
                                                dt { class: "text-sm text-muted", "Account Manager" }
                                                dd { class: "text-sm", "{am}" }
                                            }
                                        }
                                    }
                                    // who invoices go to. Always
                                    // rendered, because "not set" is the state
                                    // that has to be visible: a send is refused
                                    // until there is one.
                                    div { class: "flex justify-between gap-4",
                                        dt { class: "text-sm text-muted shrink-0", "Billing Contact" }
                                        dd { class: "text-sm text-right min-w-0",
                                            match (company.default_billing_contact_id, billing_contact_row.clone()) {
                                                (None, _) => rsx! {
                                                    p { class: "text-amber-700 dark:text-amber-300", "Not set" }
                                                    p { class: "text-xs text-muted", "Invoices cannot be sent until one is set." }
                                                    if can_write {
                                                        Button {
                                                            variant: ButtonVariant::Link,
                                                            size: ButtonSize::Small,
                                                            onclick: move |_| show_set_billing.set(true),
                                                            "Set billing contact"
                                                        }
                                                    }
                                                },
                                                (Some(id), Some(row)) => {
                                                    let name = format!("{} {}", row.first_name, row.last_name).trim().to_string();
                                                    let email = row.email.clone().unwrap_or_default();
                                                    rsx! {
                                                        Link {
                                                            to: Route::ContactDetail { id: id.to_string() },
                                                            class: "text-accent hover:opacity-90",
                                                            "{name}"
                                                        }
                                                        if email.is_empty() {
                                                            p { class: "text-xs text-amber-700 dark:text-amber-300", "No email address on file, so invoices cannot be sent." }
                                                        } else {
                                                            p { class: "text-xs text-muted break-all", "{email}" }
                                                        }
                                                        if can_write {
                                                            Button {
                                                                variant: ButtonVariant::Link,
                                                                size: ButtonSize::Small,
                                                                onclick: move |_| show_set_billing.set(true),
                                                                "Change"
                                                            }
                                                        }
                                                    }
                                                }
                                                (Some(id), None) => rsx! {
                                                    Link {
                                                        to: Route::ContactDetail { id: id.to_string() },
                                                        class: "text-accent hover:opacity-90",
                                                        "View contact"
                                                    }
                                                    if can_write {
                                                        Button {
                                                            variant: ButtonVariant::Link,
                                                            size: ButtonSize::Small,
                                                            onclick: move |_| show_set_billing.set(true),
                                                            "Change"
                                                        }
                                                    }
                                                },
                                            }
                                        }
                                    }
                                    if !address_lines.is_empty() {
                                        div {
                                            dt { class: "flex items-center justify-between gap-2 text-sm text-muted mb-1",
                                                span { "Address" }
                                                {
                                                    let joined = address_lines.join("\n");
                                                    rsx! {
                                                        Button {
                                                            variant: ButtonVariant::Secondary,
                                                            size: ButtonSize::Small,
                                                            onclick: move |_| {
                                                                let text = joined.clone();
                                                                #[cfg(target_arch = "wasm32")]
                                                                if let Some(win) = web_sys::window() {
                                                                    let _ = win.navigator().clipboard().write_text(&text);
                                                                    crate::hooks::toast::push_toast(
                                                                        crate::components::AlertType::Success,
                                                                        "Address copied to clipboard.".to_string(),
                                                                    );
                                                                }
                                                                #[cfg(not(target_arch = "wasm32"))]
                                                                let _ = text;
                                                            },
                                                            "Copy"
                                                        }
                                                    }
                                                }
                                            }
                                            dd { class: "text-sm text-content space-y-0.5",
                                                for line in address_lines.iter() {
                                                    p { "{line}" }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                            Card { title: "Statistics",
                                div { class: "space-y-3",
                                    div { class: "flex justify-between",
                                        span { class: "text-sm text-muted", "Open Tickets" }
                                        span { class: "font-medium text-content", "{open_tickets}" }
                                    }
                                    div { class: "flex justify-between",
                                        span { class: "text-sm text-muted", "Contacts" }
                                        span { class: "font-medium", "{contact_count}" }
                                    }
                                    div { class: "flex justify-between",
                                        span { class: "text-sm text-muted", "Sites" }
                                        span { class: "font-medium", "{site_count}" }
                                    }
                                    // counts for the newly surfaced relationships.
                                    div { class: "flex justify-between",
                                        span { class: "text-sm text-muted", "Contracts" }
                                        span { class: "font-medium", "{contract_count}" }
                                    }
                                    div { class: "flex justify-between",
                                        span { class: "text-sm text-muted", "Projects" }
                                        span { class: "font-medium", "{project_count}" }
                                    }
                                    div { class: "flex justify-between",
                                        span { class: "text-sm text-muted", "Invoices" }
                                        span { class: "font-medium", "{invoice_count}" }
                                    }
                                    div { class: "flex justify-between",
                                        span { class: "text-sm text-muted", "Assets" }
                                        span { class: "font-medium", "{asset_count}" }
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

/// CompanyResponse subset for the detail page. Mirrors mokosh-server's
/// shape; serde drops fields we don't read.
#[derive(Clone, Debug, Deserialize)]
struct CompanyDetail {
    name: String,
    /// who invoices are emailed to when the invoice names no
    /// contact of its own.
    #[serde(default)]
    default_billing_contact_id: Option<uuid::Uuid>,
    #[serde(default)]
    company_type: String,
    #[serde(default)]
    status: String,
    #[serde(default)]
    industry: Option<String>,
    #[serde(default)]
    website: Option<String>,
    #[serde(default)]
    phone: Option<String>,
    #[serde(default)]
    fax: Option<String>,
    #[serde(default)]
    address: Address,
    #[serde(default)]
    account_manager_name: Option<String>,
    // rendered as Markdown in the Notes card.
    #[serde(default)]
    notes: Option<String>,
    #[serde(default)]
    contact_count: Option<i64>,
    #[serde(default)]
    site_count: Option<i64>,
    #[serde(default)]
    open_ticket_count: Option<i64>,
    /// per-Company branding overrides. Populated by the
    /// server since this landed; missing on a legacy response
    /// deserializes to `CompanyBranding::default()` (all `None`) via
    /// the `#[serde(default)]` on every field of the client-side
    /// `CompanyBranding` type.
    #[serde(default)]
    branding: crate::hooks::branding::CompanyBranding,
    /// portal identifiers exposed on the wire since the
    /// same-numbered server change. `None` until the Company has
    /// been through at least one grant.
    #[serde(default)]
    portal_id: Option<i64>,
    #[serde(default)]
    portal_slug: Option<String>,
    /// tier-2 of the portal
    /// enablement chain. `false` here means grants on this Company
    /// will be refused by the server; the toggle in
    /// `CompanyPortalAccessCard` mutates this via
    /// `PUT /contacts/companies/{id}`.
    #[serde(default)]
    portal_enabled: bool,
}

#[derive(Clone, Debug, Deserialize)]
struct SiteSummary {
    id: uuid::Uuid,
    name: String,
    #[serde(default)]
    address: Address,
    #[serde(default)]
    is_primary: bool,
    #[serde(default)]
    phone: Option<String>,
    #[serde(default)]
    timezone: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
struct PaginatedTicketSummaries {
    data: Vec<TicketSummary>,
    // the capped preview fetch carries the full count in
    // `meta.total` so the tickets card can show the same count badge as the
    // other collapsible relationship cards.
    #[serde(default)]
    meta: PaginationMeta,
}

#[derive(Clone, Debug, Deserialize)]
struct TicketSummary {
    id: uuid::Uuid,
    #[serde(default)]
    ticket_number: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    status: TicketStatusBadge,
}

#[derive(Clone, Debug, Default, Deserialize)]
struct TicketStatusBadge {
    #[serde(default)]
    name: String,
    #[serde(default)]
    is_closed: bool,
}

/// per-row hover actions for the company context cards.
///
/// A three-dot (`⋯`) trigger that stays hidden until the row is hovered (the
/// row carries the Tailwind `group` class) and opens a small dropdown offering
/// Edit and Delete. Edit defers to the caller (`on_edit`) so each card can
/// navigate to its module's edit surface or open its own modal; Delete routes
/// through the shared `ConfirmDialog`, calls the module's DELETE endpoint, and
/// on success fires `on_deleted` so the card can restart its resource.
///
/// This is a focused row-level companion to `OverflowActions`: that component
/// collapses *header* action clusters at the `sm` breakpoint and would render
/// always-visible inline buttons on desktop, which is the opposite of the
/// hover-revealed row menu this card design calls for.
#[component]
fn RowActions(
    on_edit: EventHandler<()>,
    /// API path to DELETE, e.g. `"/tickets/{id}"`.
    delete_path: String,
    /// Lower-case singular noun for the confirm copy, e.g. `"ticket"`.
    delete_label: String,
    /// Fired after a successful delete so the caller can refresh its resource.
    on_deleted: EventHandler<()>,
) -> Element {
    // shared keyboard contract via use_dropdown_nav in menu
    // mode - Escape closes, Up/Down move the internal highlight.
    let mut nav = crate::hooks::dropdown_nav::use_dropdown_nav("row-actions").menu();
    // Two menu rows: Edit + Delete.
    const ROW_ACTION_ROWS: usize = 2;
    let mut confirming = use_signal(|| false);
    let mut deleting = use_signal(|| false);
    // the server's reason for refusing this row's delete.
    let mut delete_error = use_signal(String::new);
    // gate the row Delete while the server is unreachable. Edit is
    // pure navigation and stays enabled.
    let can_mutate = crate::hooks::use_can_mutate();
    // ReadOnly staff: both menu entries are mutating, so drop the whole trigger.
    let can_write = crate::hooks::use_auth().read().can_write();
    if !can_write {
        return rsx! {};
    }

    // Keep the trigger visible while its menu is open; otherwise reveal it only
    // on row hover (or keyboard focus within the cell, for accessibility).
    let trigger_class = if nav.is_open() {
        "opacity-100"
    } else {
        "opacity-0 group-hover:opacity-100 focus-within:opacity-100"
    };

    let path = delete_path.clone();
    let on_confirm_delete = move |_: ()| {
        if deleting() {
            return;
        }
        deleting.set(true);
        delete_error.set(String::new());
        let path = path.clone();
        spawn(async move {
            #[cfg(feature = "app")]
            {
                // this row menu deletes whatever `delete_path`
                // points at, so it inherits every refusal the detail pages get.
                // It used to leave the dialog open on failure with the spinner
                // simply stopped, which reads as a hung request rather than a
                // decision the server made.
                match crate::hooks::fetch::api::delete_authed(&path).await {
                    Ok(()) => {
                        // bump sibling resources before caller refresh fires.
                        if path.starts_with("/contacts/contacts/") {
                            crate::hooks::fetch::bump_contacts_generation();
                        } else if path.starts_with("/contacts/companies/") {
                            crate::hooks::fetch::bump_companies_generation();
                        }
                        confirming.set(false);
                        nav.close();
                        on_deleted.call(());
                    }
                    Err(err) => delete_error.set(err),
                }
            }
            deleting.set(false);
        });
    };

    rsx! {
        div { class: "flex justify-end transition-opacity {trigger_class}",
            crate::components::Popover {
                open: nav.is_open(),
                label: "Row actions",
                role: crate::components::PopoverRole::Menu,
                title: "Actions",
                trigger_class: "px-2 py-1 text-muted hover:text-content rounded",
                trigger: rsx! { span { aria_hidden: "true", "\u{22EF}" } },
                width: "w-32",
                ontoggle: move |e: MouseEvent| {
                    e.stop_propagation();
                    if nav.is_open() {
                        nav.close();
                    } else {
                        nav.open();
                    }
                },
                onclose: move |e: MouseEvent| {
                    e.stop_propagation();
                    nav.close();
                },
                onkeydown: move |e: KeyboardEvent| {
                    nav.keydown_menu(&e, ROW_ACTION_ROWS);
                },
                div { class: "flex flex-col",
                    crate::components::MenuItemButton {
                        onclick: move |e: MouseEvent| {
                            e.stop_propagation();
                            nav.close();
                            on_edit.call(());
                        },
                        "Edit"
                    }
                    crate::components::MenuItemButton {
                        class: "text-red-600 dark:text-red-400".to_string(),
                        // block delete while the server is down.
                        disabled: !can_mutate,
                        title: (!can_mutate).then(|| "Can't delete while the server is unreachable".to_string()),
                        onclick: move |e: MouseEvent| {
                            e.stop_propagation();
                            nav.close();
                            confirming.set(true);
                        },
                        "Delete"
                    }
                }
            }
        }
        crate::components::ConfirmDialog {
            open: confirming(),
            title: format!("Delete {delete_label}"),
            message: format!("Delete this {delete_label}? This cannot be undone."),
            confirm_text: "Delete".to_string(),
            cancel_text: "Cancel".to_string(),
            destructive: true,
            error: delete_error.read().clone(),
            loading: deleting(),
            onconfirm: on_confirm_delete,
            oncancel: move |_| {
                if !deleting() {
                    confirming.set(false);
                    delete_error.set(String::new());
                }
            },
        }
    }
}

#[component]
fn CompanyContactsCard(
    company_id: String,
    company_name: String,
    /// the company's billing contact, marked in its row.
    billing_contact_id: Option<uuid::Uuid>,
    mut contacts_resource: Resource<Option<PaginatedContacts>>,
) -> Element {
    let snap = contacts_resource.read_unchecked();
    // full count from the capped preview envelope feeds the
    // collapsible header badge.
    let count = match &*snap {
        Some(Some(page)) => Some(page.meta.total),
        _ => None,
    };
    // "Add Contact" now opens a picker that can attach an
    // *existing* contact to this company (search/select), with create-new
    // still offered inside the same modal.
    let mut show_add = use_signal(|| false);
    let navigator = use_navigator();
    // "View All" stays inside this company by carrying its id to the
    // scoped contact list. a routed `Link`, like every other
    // query-param navigation in this file; a raw anchor is inert in the
    // desktop webview.
    let view_all_href = format!("/contacts?company_id={}", urlencoding_minimal(&company_id));
    // Direct "create a new contact scoped to this Company" affordance
    // that skips the picker modal. The modal still hosts the
    // attach-existing flow and its own "create instead" fallback link;
    // this is a first-class button so the create path is one click,
    // not two.
    //
    // The earlier hard-nav `window.location.set_href` is what made this
    // feel like a full page refresh -
    // the whole bundle reparses, scroll and view state go with it, and
    // the "server unresponsive" banner used to flash on the way through.
    // Client-side navigation via the router is one lifecycle instead.
    //
    // The Dioxus 0.7 router still calls `history.replaceState()` on a
    // mount whose `#[route(...)]` pattern declares no query params
    // (`/contacts/new`), so a URL query would be stripped before the
    // destination reads it. Stash the prefill in `sessionStorage`
    // instead, and let `read_company_prefill_from_url` pick it up on
    // mount. `sessionStorage` survives the client-side navigation, is
    // scoped to this tab, and clears itself on first read so a later
    // unrelated visit to `/contacts/new` does not see it.
    let nav = use_navigator();
    let go_new_contact = {
        let company_id = company_id.clone();
        let company_name = company_name.clone();
        move |_| {
            stash_contact_new_prefill(&company_id, &company_name);
            nav.push(Route::ContactNew {});
        }
    };
    // ReadOnly staff: hide "+ New Contact" and "Attach Existing"; keep "View All".
    let can_write = crate::hooks::use_auth().read().can_write();
    rsx! {
        CollapsibleCard {
            title: "Contacts",
            count,
            actions: rsx! {
                if can_write {
                    Button {
                        variant: ButtonVariant::Link,
                        onclick: go_new_contact,
                        "+ New Contact"
                    }
                    Button {
                        variant: ButtonVariant::Link,
                        onclick: move |_| show_add.set(true),
                        "Attach Existing"
                    }
                }
                Link {
                    to: view_all_href.clone(),
                    class: "text-sm text-accent hover:opacity-90",
                    "View All"
                }
            },
            padding: false,
            Table {
                TableHead {
                    TableRow {
                        TableHeader { "Name" }
                        TableHeader { "Email" }
                        TableHeader { "Phone" }
                        TableHeader { "Role" }
                        TableHeader { span { class: "sr-only", "Actions" } }
                    }
                }
                match &*snap {
                    None => rsx! { TableLoading { columns: 5, rows: 3 } },
                    Some(None) => rsx! { TableEmpty { columns: 5, message: "Could not load contacts.".to_string() } },
                    Some(Some(page)) if page.data.is_empty() => rsx! {
                        TableEmpty { columns: 5, message: "No contacts at this company yet.".to_string() }
                    },
                    Some(Some(page)) => {
                        // cap the preview at three rows; "View All" is
                        // the path to the full set.
                        let rows: Vec<_> = page.data.iter().take(3).cloned().collect();
                        rsx! {
                            TableBody {
                                for contact in rows.into_iter() {
                                    {
                                        let id = contact.id.to_string();
                                        let edit_id = id.clone();
                                        let delete_path = format!("/contacts/contacts/{id}");
                                        let name = format!("{} {}", contact.first_name, contact.last_name).trim().to_string();
                                        let email = contact.email.clone().unwrap_or_default();
                                        // the same primary-with-its-type cell as the
                                        // contacts list, so every Phone column reads alike.
                                        let phone = primary_phone_label(
                                            &contact.phones,
                                            contact.phone.as_deref().unwrap_or_default(),
                                        );
                                        let role = humanize_contact_type(
                                            contact.contact_type.as_deref().unwrap_or_default(),
                                        );
                                        let is_billing = billing_contact_id == Some(contact.id);
                                        rsx! {
                                            TableRow { key: "{id}", class: "group",
                                                TableCell {
                                                    Link {
                                                        to: Route::ContactDetail { id: id.clone() },
                                                        class: "font-medium text-accent hover:opacity-90",
                                                        "{name}"
                                                    }
                                                    // where this company's invoices go.
                                                    if is_billing {
                                                        Badge { variant: BadgeVariant::Blue, class: "ml-2", "Billing" }
                                                    }
                                                }
                                                TableCell { "{email}" }
                                                TableCell { "{phone}" }
                                                TableCell { "{role}" }
                                                TableCell { class: "w-10",
                                                    RowActions {
                                                        on_edit: move |_| { navigator.push(Route::ContactEdit { id: edit_id.clone() }); },
                                                        delete_path,
                                                        delete_label: "contact".to_string(),
                                                        on_deleted: move |_| { contacts_resource.restart(); },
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

        if show_add() {
            AddContactModal {
                company_id: company_id.clone(),
                company_name: company_name.clone(),
                onclose: move |_| { show_add.set(false); },
                onsaved: move |_| {
                    show_add.set(false);
                    contacts_resource.restart();
                },
            }
        }
    }
}

/// company-level entry point for granting / revoking client-portal
/// access. Lists every contact under the company with a per-row toggle so an
/// admin onboarding a customer with several employees does not need to drill
/// into each contact detail page in turn. Both grant and revoke fire the same
/// `PUT /contacts/contacts/{id}` the per-contact card at
/// [`ContactPortalCard`] uses (`{"is_portal_user": bool}`); no new endpoints.
///
/// Fetches its own uncapped roster (per_page=200) rather than sharing the
/// [`CompanyContactsCard`] resource, which is capped at 5 for preview purposes.
/// Companies with more than ~20 contacts are rare; the ceiling is a soft cap
/// to keep the roster inline.
// SPEC-7.4.7/SPEC-7.6.4: Invite disabled with no email; every mutation
// disabled while unreachable; per-row toggling isolated by contact id.
#[component]
fn CompanyPortalAccessCard(
    company_id: String,
    #[props(default)] portal_id: Option<i64>,
    #[props(default)] portal_slug: Option<String>,
    #[props(default)] portal_enabled: bool,
    company_resource: Resource<Option<CompanyDetail>>,
) -> Element {
    let id_for_resource = company_id.clone();
    // per_page-cap guard: walk the whole roster through the
    // shared pager rather than passing `per_page=200` (server clamps to
    // 100 and returns a truncated page, so the operator would see only
    // the first hundred contacts of a large Company without knowing).
    let mut roster = use_resource(move || {
        let id = id_for_resource.clone();
        async move {
            let _gen = crate::hooks::fetch::active_tenant_generation();
            let _gen_c = crate::hooks::fetch::active_contacts_generation();
            let _reachable = crate::hooks::use_server_reachable();
            #[cfg(feature = "app")]
            {
                crate::hooks::fetch::api::get_all_authed::<RemoteContact>(&format!(
                    "/contacts/companies/{id}/contacts"
                ))
                .await
                .inspect_err(|e| {
                    tracing::error!("company contact roster load failed for {id}: {e}")
                })
                .ok()
            }
            #[cfg(not(feature = "app"))]
            {
                let _ = id;
                None::<Vec<RemoteContact>>
            }
        }
    });
    // tenant portal-role lookup used to translate the per-
    // contact role_id lists into readable role names. Fetched once for
    // the whole card. Uses the double-nested URL prompt 003 shipped
    // (matches server route `.route("/contacts/portal-roles")` inside
    // contact_routes nested at `/api/v1/contacts`).
    let all_roles = use_resource(|| async {
        let _gen = crate::hooks::fetch::active_tenant_generation();
        crate::hooks::fetch::api::get_authed::<Vec<PortalRoleSummaryWire>>(
            "/contacts/contacts/portal-roles",
        )
        .await
    });
    let can_mutate = crate::hooks::use_can_mutate();
    // ReadOnly staff: hide the enable toggle, per-row Invite/Revoke, and Edit roles.
    let can_write = crate::hooks::use_auth().read().can_write();
    // Per-row spinner tracking: whichever contact is mid-toggle disables its
    // own button rather than freezing the whole card. Uuid keys the map.
    let mut toggling: Signal<std::collections::HashSet<uuid::Uuid>> =
        use_signal(std::collections::HashSet::new);
    let snap = roster.read_unchecked();
    // Keep the raw resource around so the EditPortalRolesButton can tell an
    // empty catalog ("No portal roles configured yet") from a failed load
    // ("couldn't load the role list").
    let all_roles_raw = all_roles.read_unchecked().clone();
    let all_roles_snap: Vec<PortalRoleSummaryWire> = match &all_roles_raw {
        Some(Ok(v)) => v.clone(),
        _ => Vec::new(),
    };
    let all_roles_error: Option<String> = match &all_roles_raw {
        Some(Err(e)) => Some(e.to_string()),
        _ => None,
    };
    let count = match &*snap {
        Some(Some(rows)) => Some(rows.len() as u64),
        _ => None,
    };
    // Portal ID + copy-link affordance rendered whenever
    // the Company has been through at least one grant. Before this
    // fix, staff could only see the Portal ID + setup URL on the
    // response to a fresh grant/roles-edit mutation - a routine
    // "what's their portal URL?" question required re-issuing the
    // setup email. Sourced from the CompanyResponse (server-side)
    // so it stays visible after any page reload.
    let portal_login_path = portal_id
        .map(|pid| format!("/portal/{pid}/login"))
        .or_else(|| {
            portal_slug
                .clone()
                .map(|slug| format!("/portal/{slug}/login"))
        });
    let portal_login_absolute = portal_login_path.as_ref().and_then(|p| {
        #[cfg(target_arch = "wasm32")]
        {
            web_sys::window()
                .and_then(|w| w.location().origin().ok())
                .map(|origin| format!("{}{}", origin.trim_end_matches('/'), p))
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = p;
            None::<String>
        }
    });
    let portal_login_for_copy = portal_login_absolute.clone();

    // tier-2 toggle. PATCHes
    // `portal_enabled` on this Company and refetches so the toggle
    // reflects server truth. The server refuses tier-2 = TRUE while
    // tier-1 is FALSE (400 with an actionable message); we surface
    // that message inline so an operator hitting the button from a
    // stale UI state understands the ordering constraint.
    let company_id_for_toggle = company_id.clone();
    let mut tier2_saving = use_signal(|| false);
    let mut tier2_error: Signal<String> = use_signal(String::new);
    let mut on_toggle_tier2 = move |next: bool| {
        if tier2_saving() {
            return;
        }
        tier2_saving.set(true);
        tier2_error.set(String::new());
        let id = company_id_for_toggle.clone();
        spawn(async move {
            let path = format!("/contacts/companies/{id}");
            let body = UpdateCompanyBody {
                portal_enabled: Some(next),
                ..UpdateCompanyBody::default()
            };
            match crate::hooks::fetch::api::put_authed::<serde_json::Value, _>(&path, &body).await {
                Ok(_) => {
                    crate::hooks::toast::push_toast(
                        crate::components::AlertType::Success,
                        if next {
                            "Portal enabled for this Company.".to_string()
                        } else {
                            "Portal disabled for this Company. Live sessions end on next request."
                                .to_string()
                        },
                    );
                    company_resource.restart();
                }
                Err(e) => {
                    tier2_error.set(e.to_string());
                }
            }
            tier2_saving.set(false);
        });
    };

    rsx! {
        CollapsibleCard {
            title: "Portal Access",
            count,
            padding: false,
            // tier-2 toggle sits above the Company ID +
            // grant-per-contact rows since it gates whether any of
            // those affordances mean anything at all.
            if can_write {
                div { class: "px-6 py-3 border-b border-line",
                    Checkbox {
                        name: format!("portal_enabled_{company_id}"),
                        label: "Portal enabled for this Company",
                        checked: portal_enabled,
                        help: if portal_enabled {
                            "Turning this off signs out every portal user for this Company on their next request."
                        } else {
                            "Turn this on so contacts under this Company can be granted portal access. Enable the portal module for this tenant first if the toggle refuses."
                        },
                        disabled: !can_mutate || tier2_saving(),
                        onchange: move |e: FormEvent| on_toggle_tier2(e.checked()),
                    }
                    if !tier2_error().is_empty() {
                        p { role: "alert", class: "mt-2 text-sm text-red-600 dark:text-red-400", "{tier2_error}" }
                    }
                }
            }
            if let Some(pid) = portal_id {
                div { class: "px-6 py-3 border-b border-line flex items-center justify-between gap-4 text-sm",
                    div {
                        span { class: "text-muted", "Company ID: " }
                        span { class: "font-mono font-medium text-content", "{pid}" }
                    }
                    if let Some(url) = portal_login_absolute {
                        div { class: "flex items-center gap-3",
                            a {
                                href: "{url}",
                                target: "_blank",
                                rel: "noopener",
                                class: "text-accent hover:underline",
                                "Open portal login"
                            }
                            Button {
                                variant: ButtonVariant::Secondary,
                                onclick: move |_| {
                                    let u = portal_login_for_copy.clone().unwrap_or_default();
                                    #[cfg(target_arch = "wasm32")]
                                    if let Some(win) = web_sys::window() {
                                        let _ = win
                                            .navigator()
                                            .clipboard()
                                            .write_text(&u);
                                        crate::hooks::toast::push_toast(
                                            crate::components::AlertType::Success,
                                            "Portal login URL copied to clipboard.".to_string(),
                                        );
                                    }
                                    #[cfg(not(target_arch = "wasm32"))]
                                    let _ = u;
                                },
                                "Copy link"
                            }
                        }
                    }
                }
            }
            Table {
                TableHead {
                    TableRow {
                        TableHeader { "Contact" }
                        TableHeader { "Email" }
                        TableHeader { "Status" }
                        // assigned portal roles per contact
                        // so the operator can see who holds Billing /
                        // Support / Read-Only / any Company-scoped
                        // custom role without opening the contact
                        // detail.
                        TableHeader { "Roles" }
                        TableHeader { span { class: "sr-only", "Actions" } }
                    }
                }
                match &*snap {
                    None => rsx! { TableLoading { columns: 5, rows: 3 } },
                    Some(None) => rsx! { TableEmpty { columns: 5, message: "Could not load contacts.".to_string() } },
                    Some(Some(rows)) if rows.is_empty() => rsx! {
                        TableEmpty { columns: 5, message: "No contacts at this company yet. Add one to grant portal access.".to_string() }
                    },
                    Some(Some(page_rows)) => {
                        let rows: Vec<_> = page_rows.to_vec();
                        rsx! {
                            TableBody {
                                for contact in rows.into_iter() {
                                    {
                                        let contact_id = contact.id;
                                        let contact_id_str = contact_id.to_string();
                                        let name = format!("{} {}", contact.first_name, contact.last_name).trim().to_string();
                                        let email = contact.email.clone().unwrap_or_default();
                                        let has_email = !email.trim().is_empty();
                                        let is_portal_user = contact.is_portal_user;
                                        let is_toggling = toggling.read().contains(&contact_id);
                                        rsx! {
                                            TableRow { key: "{contact_id_str}",
                                                TableCell {
                                                    Link {
                                                        to: Route::ContactDetail { id: contact_id_str.clone() },
                                                        class: "font-medium text-accent hover:opacity-90",
                                                        "{name}"
                                                    }
                                                }
                                                TableCell { "{email}" }
                                                TableCell {
                                                    if is_portal_user {
                                                        Badge { variant: BadgeVariant::Green, "Granted" }
                                                    } else {
                                                        Badge { variant: BadgeVariant::Gray, "Not granted" }
                                                    }
                                                }
                                                TableCell {
                                                    if is_portal_user {
                                                        ContactRoleBadges {
                                                            contact_id: contact_id_str.clone(),
                                                            all_roles: all_roles_snap.clone(),
                                                            // server-sent names
                                                            // skip the per-row portal-roles
                                                            // fetch. Empty vec means an older
                                                            // server; the component falls back
                                                            // to the fetch in that case.
                                                            sent_names: contact.portal_role_names.clone(),
                                                        }
                                                    } else {
                                                        span { class: "text-xs text-muted", "-" }
                                                    }
                                                }
                                                TableCell { class: "text-right w-56",
                                                    if !can_write {
                                                        span { class: "text-xs text-muted", "-" }
                                                    } else if is_portal_user {
                                                        div { class: "flex justify-end gap-2",
                                                            EditPortalRolesButton {
                                                                contact_id: contact_id_str.clone(),
                                                                all_roles: all_roles_snap.clone(),
                                                                all_roles_error: all_roles_error.clone(),
                                                                disabled: is_toggling || !can_mutate,
                                                                on_saved: move |_| {
                                                                    crate::hooks::fetch::bump_portal_roles_generation();
                                                                    roster.restart();
                                                                },
                                                            }
                                                            Button {
                                                                variant: ButtonVariant::Secondary,
                                                                loading: is_toggling,
                                                                disabled: is_toggling || !can_mutate,
                                                                onclick: move |_| {
                                                                    let path = format!("/contacts/contacts/{contact_id_str}");
                                                                    toggling.write().insert(contact_id);
                                                                    spawn(async move {
                                                                        let body = UpdateContactBody {
                                                                            is_portal_user: Some(false),
                                                                            ..UpdateContactBody::default()
                                                                        };
                                                                        match crate::hooks::fetch::api::put_authed::<serde_json::Value, _>(&path, &body).await {
                                                                            Ok(_) => {
                                                                                crate::hooks::toast::push_toast(
                                                                                    crate::components::AlertType::Success,
                                                                                    "Portal access revoked.",
                                                                                );
                                                                                crate::hooks::fetch::bump_portal_roles_generation();
                                                                                roster.restart();
                                                                            }
                                                                            Err(err) => crate::hooks::toast::push_toast(
                                                                                crate::components::AlertType::Error,
                                                                                format!("Could not revoke portal access: {err}"),
                                                                            ),
                                                                        }
                                                                        toggling.write().remove(&contact_id);
                                                                    });
                                                                },
                                                                "Revoke"
                                                            }
                                                        }
                                                    } else if !has_email {
                                                        // Mirror the per-contact card's guard: no email = no
                                                        // portal grant, because the setup link has nowhere to go.
                                                        Button {
                                                            variant: ButtonVariant::Secondary,
                                                            disabled: true,
                                                            "Invite"
                                                        }
                                                    } else {
                                                        Button {
                                                            variant: ButtonVariant::Primary,
                                                            loading: is_toggling,
                                                            disabled: is_toggling || !can_mutate,
                                                            onclick: move |_| {
                                                                let path = format!("/contacts/contacts/{contact_id_str}");
                                                                toggling.write().insert(contact_id);
                                                                spawn(async move {
                                                                    let body = UpdateContactBody {
                                                                        is_portal_user: Some(true),
                                                                        ..UpdateContactBody::default()
                                                                    };
                                                                    match crate::hooks::fetch::api::put_authed::<serde_json::Value, _>(&path, &body).await {
                                                                        Ok(_) => {
                                                                            crate::hooks::toast::push_toast(
                                                                                crate::components::AlertType::Success,
                                                                                "Invitation sent.",
                                                                            );
                                                                            roster.restart();
                                                                        }
                                                                        Err(err) => crate::hooks::toast::push_toast(
                                                                            crate::components::AlertType::Error,
                                                                            format!("Could not send the invitation: {err}"),
                                                                        ),
                                                                    }
                                                                    toggling.write().remove(&contact_id);
                                                                });
                                                            },
                                                            "Invite"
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
    }
}

/// per-row "Edit roles" affordance on the Company Portal
/// Access card. Opens a modal seeded with the contact's currently
/// assigned role_ids and POSTs the new set to
/// `/contacts/contacts/{id}/grant-portal-access`. Server's grant path
/// fast-forwards through the token / setup-email work when the contact
/// is already credentialled and just rewrites `contact_role_assignments`
/// so a role-only edit never re-emails.
#[component]
fn EditPortalRolesButton(
    contact_id: String,
    all_roles: Vec<PortalRoleSummaryWire>,
    all_roles_error: Option<String>,
    disabled: bool,
    on_saved: EventHandler<()>,
) -> Element {
    let mut open = use_signal(|| false);
    let mut picked: Signal<Vec<uuid::Uuid>> = use_signal(Vec::new);
    let mut saving = use_signal(|| false);
    let mut error = use_signal(String::new);

    let assigned_id = contact_id.clone();
    let assigned = use_resource(move || {
        let id = assigned_id.clone();
        async move {
            let _gen = crate::hooks::fetch::active_tenant_generation();
            let _roles_gen = crate::hooks::fetch::active_portal_roles_generation();
            crate::hooks::fetch::list_or_empty(
                "assigned portal role",
                crate::hooks::fetch::api::get_authed::<Vec<uuid::Uuid>>(&format!(
                    "/contacts/contacts/{id}/portal-roles"
                ))
                .await,
            )
        }
    });
    let assigned_snap: Vec<uuid::Uuid> = assigned.read_unchecked().clone().unwrap_or_default();

    let assigned_for_seed = assigned_snap.clone();
    let open_modal = move |_| {
        picked.set(assigned_for_seed.clone());
        error.set(String::new());
        open.set(true);
    };

    let submit_id = contact_id.clone();
    let submit = move |_| {
        if saving() {
            return;
        }
        let ids = picked.read().clone();
        if ids.is_empty() {
            error.set("Pick at least one role.".to_string());
            return;
        }
        let id = submit_id.clone();
        saving.set(true);
        error.set(String::new());
        spawn(async move {
            let path = format!("/contacts/contacts/{id}/grant-portal-access");
            let body = GrantPortalAccessBody { role_ids: ids };
            match crate::hooks::fetch::api::post_authed_typed::<PortalGrantOutcomeWire, _>(
                &path, &body,
            )
            .await
            {
                Ok(_) => {
                    crate::hooks::toast::push_toast(
                        crate::components::AlertType::Success,
                        "Portal roles updated.".to_string(),
                    );
                    crate::hooks::fetch::bump_portal_roles_generation();
                    open.set(false);
                    on_saved.call(());
                }
                Err(err) => error.set(format!("{err}")),
            }
            saving.set(false);
        });
    };

    rsx! {
        Button {
            variant: ButtonVariant::Secondary,
            disabled,
            onclick: open_modal,
            "Edit roles"
        }
        if open() {
            Modal {
                open: true,
                title: "Edit portal roles".to_string(),
                onclose: move |_| { if !saving() { open.set(false); } },
                footer: rsx! {
                    Button {
                        variant: ButtonVariant::Secondary,
                        disabled: saving(),
                        onclick: move |_| open.set(false),
                        "Cancel"
                    }
                    {
                        let no_roles_configured = all_roles.is_empty();
                        let disabled_title: Option<String> = no_roles_configured
                            .then(|| "Create a portal role in Settings before assigning any.".to_string());
                        rsx! {
                            Button {
                                variant: ButtonVariant::Primary,
                                disabled: saving() || no_roles_configured,
                                loading: saving(),
                                onclick: submit,
                                title: disabled_title,
                                "Save"
                            }
                        }
                    }
                },
                div { class: "space-y-4",
                    p { class: "text-xs text-muted",
                        "Pick every role this contact should hold. Effective capabilities are the union across all picked roles."
                    }
                    if all_roles.is_empty() {
                        if let Some(err) = all_roles_error.as_deref() {
                            p { class: "text-sm text-destructive",
                                "Couldn't load the portal roles: {err}"
                            }
                        } else {
                            p { class: "text-sm text-muted",
                                "No portal roles configured yet. Open Settings, then Service & Asset Types, then Contact Roles to create one."
                            }
                        }
                    } else {
                        div { class: "space-y-2 max-h-64 overflow-y-auto",
                            for role in all_roles.iter().cloned() {
                                {
                                    let role_id = role.id;
                                    let checked = picked.read().iter().any(|p| p == &role_id);
                                    rsx! {
                                        label { key: "{role.id}", class: "flex items-start gap-2 cursor-pointer",
                                            input {
                                                r#type: "checkbox",
                                                checked,
                                                class: "mt-1",
                                                onchange: move |evt: Event<FormData>| {
                                                    let want = evt.value() == "true" || evt.value() == "on";
                                                    let mut current = picked.read().clone();
                                                    if want {
                                                        if !current.iter().any(|c| c == &role_id) {
                                                            current.push(role_id);
                                                        }
                                                    } else {
                                                        current.retain(|c| c != &role_id);
                                                    }
                                                    picked.set(current);
                                                },
                                            }
                                            span { class: "text-sm text-content",
                                                span { class: "font-medium", "{role.name}" }
                                                if role.is_builtin {
                                                    span { class: "ml-2 text-xs text-muted", "(built-in)" }
                                                }
                                                if role.company_id.is_some() {
                                                    span { class: "ml-2 text-xs text-muted", "(Company only)" }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                    if !error.read().is_empty() {
                        p { role: "alert", class: "text-sm text-red-600 dark:text-red-400", "{error}" }
                    }
                }
            }
        }
    }
}

/// render the assigned portal roles for one contact as a
/// row of small blue badges. Fetches the contact's role_ids inline via
/// `GET /contacts/contacts/{id}/portal-roles`, translates them against
/// the parent's tenant-role snapshot (name lookup by id). Rendering "-"
/// when the fetch is still loading, has failed, or has resolved to
/// zero assignments keeps the column concise for the "granted but no
/// roles yet" corner case.
#[component]
fn ContactRoleBadges(
    contact_id: String,
    all_roles: Vec<PortalRoleSummaryWire>,
    #[props(default)] sent_names: Vec<String>,
) -> Element {
    let contact_id_for_resource = contact_id.clone();
    // when the parent passes `sent_names` from the
    // server-sent `portal_role_names`, skip the per-row fetch
    // entirely. Empty means an older server; fall through to the
    // fetch so the badge still fills.
    let use_sent = !sent_names.is_empty();
    let assigned = use_resource(move || {
        let id = contact_id_for_resource.clone();
        let use_sent = use_sent;
        async move {
            if use_sent {
                return Vec::<uuid::Uuid>::new();
            }
            let _gen = crate::hooks::fetch::active_tenant_generation();
            // subscribe to the per-role-write generation
            // so a successful "Update roles" / "Grant + send email"
            // / "Revoke" forces this badge row to refetch. Without
            // it, the resource ran once on mount and never repainted.
            let _roles_gen = crate::hooks::fetch::active_portal_roles_generation();
            crate::hooks::fetch::list_or_empty(
                "assigned portal role badge",
                crate::hooks::fetch::api::get_authed::<Vec<uuid::Uuid>>(&format!(
                    "/contacts/contacts/{id}/portal-roles"
                ))
                .await,
            )
        }
    });
    let names: Vec<String> = if use_sent {
        sent_names.clone()
    } else {
        let assigned_snap: Vec<uuid::Uuid> = assigned.read_unchecked().clone().unwrap_or_default();
        assigned_snap
            .iter()
            .filter_map(|role_id| {
                all_roles
                    .iter()
                    .find(|r| r.id == *role_id)
                    .map(|r| r.name.clone())
            })
            .collect()
    };
    rsx! {
        if names.is_empty() {
            span { class: "text-xs text-muted", "-" }
        } else {
            div { class: "flex flex-wrap gap-1",
                for name in names.iter() {
                    Badge {
                        key: "{name}",
                        variant: BadgeVariant::Blue,
                        "{name}"
                    }
                }
            }
        }
    }
}

/// (prompt 012): Company detail page's Roles section.
///
/// Reads `GET /api/v1/contacts/companies/{company_id}/portal-roles`
/// (the union of tenant-wide + this Company's scoped roles), then
/// client-side-filters to `company_id.is_some()` so the card only
/// lists roles this Company owns. Tenant-wide rows returned in the
/// same envelope are still visible in Settings > Contact Roles
/// (unchanged) and in the ContactPortalCard picker's union view.
///
/// Delete gate mirrors the Settings > Contact Roles list:
///   - `contacts_count > 0` disables the button with a tooltip naming
///     the count of assignments to remove first (server also returns
///     409 with the same message; the tooltip is the pre-emptive UX).
///   - a defensive `is_builtin` guard is kept even though a scoped
///     built-in should not occur - the seeded trio stays tenant-wide.
#[component]
fn CompanyRolesCard(company_id: String) -> Element {
    let id_for_resource = company_id.clone();
    let mut resource = use_resource(move || {
        let id = id_for_resource.clone();
        async move {
            let _gen = crate::hooks::fetch::active_tenant_generation();
            let _reachable = crate::hooks::use_server_reachable();
            #[cfg(feature = "web")]
            {
                let path = format!("/contacts/companies/{id}/portal-roles");
                crate::hooks::fetch::api::get_authed_typed::<Vec<PortalRoleSummaryWire>>(&path)
                    .await
                    .inspect_err(|e| {
                        tracing::error!("company portal role list load failed for {id}: {e}")
                    })
                    .ok()
            }
            #[cfg(not(feature = "web"))]
            {
                let _ = id;
                None::<Vec<PortalRoleSummaryWire>>
            }
        }
    });

    let snap = resource.read_unchecked();
    let all_rows: Vec<PortalRoleSummaryWire> =
        snap.as_ref().and_then(|s| s.clone()).unwrap_or_default();
    // Client-side filter: the union endpoint returns tenant-wide rows
    // too, but this card only lists roles this Company owns. Tenant-wide
    // rows are managed under Settings > Contact Roles.
    let (_, scoped) = crate::pages::company_role_edit::partition_roles_by_scope(&all_rows);
    let count = Some(scoped.len() as u64);
    let can_mutate = crate::hooks::use_can_mutate();
    // ReadOnly staff: hide "+ New Role" and per-row Edit/Delete via CompanyRoleRow.
    let can_write = crate::hooks::use_auth().read().can_write();

    let new_href = format!("/companies/{company_id}/roles/new");

    rsx! {
        CollapsibleCard {
            title: "Roles",
            count,
            actions: rsx! {
                if can_write {
                    a {
                        href: "{new_href}",
                        class: "text-sm text-accent hover:opacity-90",
                        "+ New Role"
                    }
                }
            },
            padding: false,
            Table {
                TableHead {
                    TableRow {
                        TableHeader { "Name" }
                        TableHeader { "Capabilities" }
                        TableHeader { class: "text-right", "Contacts" }
                        TableHeader { class: "text-right", "Actions" }
                    }
                }
                match &*snap {
                    None => rsx! { TableLoading { columns: 4, rows: 3 } },
                    Some(None) => rsx! { TableEmpty { columns: 4, message: "Could not load roles.".to_string() } },
                    Some(Some(_)) if scoped.is_empty() => rsx! {
                        TableEmpty {
                            columns: 4,
                            message: "No Company-specific roles yet. Contacts of this Company can still hold tenant-wide roles from Settings.".to_string(),
                        }
                    },
                    Some(Some(_)) => {
                        let rows = scoped.clone();
                        let company_id = company_id.clone();
                        rsx! {
                            TableBody {
                                for row in rows.into_iter() {
                                    CompanyRoleRow {
                                        key: "{row.id}",
                                        company_id: company_id.clone(),
                                        row: row.clone(),
                                        can_mutate,
                                        on_deleted: move |_| resource.restart(),
                                    }
                                }
                            }
                        }
                    },
                }
            }
        }
    }
}

#[derive(Props, Clone, PartialEq)]
struct CompanyRoleRowProps {
    company_id: String,
    row: PortalRoleSummaryWire,
    can_mutate: bool,
    on_deleted: EventHandler<()>,
}

/// One row of the CompanyRolesCard. Pulled out into its own component
/// so the per-row delete state (loading spinner) has its own signal
/// lifecycle instead of one shared signal for the whole table (same
/// shape as `settings_contact_roles::ContactRoleRow`).
#[component]
fn CompanyRoleRow(props: CompanyRoleRowProps) -> Element {
    let row = props.row.clone();
    let can_mutate = props.can_mutate;
    // ReadOnly staff see the row but no Edit/Delete.
    let can_write = crate::hooks::use_auth().read().can_write();
    let on_deleted = props.on_deleted;
    let id_str = row.id.to_string();
    let company_id = props.company_id.clone();

    let mut deleting = use_signal(|| false);
    // destructive-confirm guard requires the DELETE to fire
    // from a ConfirmDialog's `onconfirm`, never from a bare `onclick`.
    let mut confirming = use_signal(|| false);
    let mut delete_error = use_signal(String::new);

    // Delete gate: still-in-use is the common case for a scoped role;
    // a defensive built-in guard is included even though a scoped
    // built-in should not occur (the seeded trio stays tenant-wide).
    let is_builtin = row.is_builtin;
    let contacts_count = row.contacts_count.unwrap_or(0);
    let in_use = contacts_count > 0;
    let disabled_reason: Option<String> = if is_builtin {
        Some("Built-in roles cannot be deleted.".to_string())
    } else if in_use {
        Some(format!(
            "{contacts_count} contact{plural} hold this role; remove those assignments first.",
            plural = if contacts_count == 1 { "" } else { "s" }
        ))
    } else if !can_mutate {
        Some("Can't delete while the server is unreachable.".to_string())
    } else {
        None
    };
    let can_delete = disabled_reason.is_none();

    // Comma-list of capability keys, truncated to ~60 characters so
    // the row stays one line at typical grid widths. Matches the
    // shape used by Settings > Contact Roles (kept local so this
    // module does not reach across into `settings_contact_roles`).
    let caps_display = truncate_capability_list_for_row(&row.capabilities);
    let contacts_display = match row.contacts_count {
        Some(n) => n.to_string(),
        None => "-".to_string(),
    };

    let edit_href = format!("/companies/{company_id}/roles/{id_str}");
    let delete_company_id = company_id.clone();
    let delete_id = id_str.clone();
    let role_display_name = row.name.clone();
    let on_confirm_delete = move |_: ()| {
        if *deleting.read() {
            return;
        }
        let cid = delete_company_id.clone();
        let id = delete_id.clone();
        deleting.set(true);
        delete_error.set(String::new());
        spawn(async move {
            #[cfg(feature = "web")]
            {
                let path = format!("/contacts/companies/{cid}/portal-roles/{id}");
                match crate::hooks::fetch::api::delete_authed_typed(&path).await {
                    Ok(()) => {
                        crate::hooks::toast::push_toast(
                            crate::components::AlertType::Success,
                            "Role deleted.".to_string(),
                        );
                        confirming.set(false);
                        on_deleted.call(());
                    }
                    Err(err) => {
                        // 409 (in-use) carries a server-side count message;
                        // surface it inside the still-open dialog so the
                        // operator sees the refusal next to the button that
                        // produced it.
                        delete_error.set(err.user_message());
                    }
                }
            }
            #[cfg(not(feature = "web"))]
            {
                let _ = (cid, id);
            }
            deleting.set(false);
        });
    };

    rsx! {
        TableRow {
            TableCell {
                span { class: "font-medium text-content", "{row.name}" }
            }
            TableCell {
                span {
                    class: "text-sm text-muted",
                    title: row.capabilities.join(", "),
                    if caps_display.is_empty() {
                        "-"
                    } else {
                        "{caps_display}"
                    }
                }
            }
            TableCell { class: "text-right", "{contacts_display}" }
            TableCell { class: "text-right",
                if can_write {
                    div { class: "flex justify-end gap-2",
                        a {
                            href: "{edit_href}",
                            class: "inline-flex items-center justify-center rounded-md bg-surface-2 text-content border border-line px-2.5 py-1.5 text-xs font-medium hover:opacity-90",
                            "Edit"
                        }
                        Button {
                            variant: ButtonVariant::Danger,
                            size: crate::components::ButtonSize::Small,
                            disabled: !can_delete,
                            loading: *deleting.read(),
                            title: disabled_reason.clone(),
                            onclick: move |_| {
                                if can_delete {
                                    delete_error.set(String::new());
                                    confirming.set(true);
                                }
                            },
                            "Delete"
                        }
                    }
                }
            }
        }
        crate::components::ConfirmDialog {
            open: confirming(),
            title: format!("Delete role \"{role_display_name}\""),
            message: "This cannot be undone.".to_string(),
            confirm_text: "Delete".to_string(),
            cancel_text: "Cancel".to_string(),
            destructive: true,
            error: delete_error.read().clone(),
            loading: deleting(),
            onconfirm: on_confirm_delete,
            oncancel: move |_| {
                if !deleting() {
                    confirming.set(false);
                    delete_error.set(String::new());
                }
            },
        }
    }
}

/// Capability-list truncation for the CompanyRolesCard's "Capabilities"
/// column. Local (not shared with `settings_contact_roles`) so a future
/// tweak here does not affect the Settings list, and so this module
/// does not depend on a private helper across the module boundary.
fn truncate_capability_list_for_row(caps: &[String]) -> String {
    const CAP_TRUNCATE: usize = 60;
    let joined = caps.join(", ");
    if joined.chars().count() <= CAP_TRUNCATE {
        return joined;
    }
    let mut out = String::new();
    for c in joined.chars() {
        if out.chars().count() >= CAP_TRUNCATE {
            break;
        }
        out.push(c);
    }
    out.push_str("...");
    out
}

/// "Add Contact" modal for a company. Lets the user search and
/// select an existing contact (attaching it to this company via a PUT that
/// sets `company_id`), or fall through to the full new-contact form with
/// the company pre-filled.
/// set or change the company's billing contact, the fallback
/// recipient for every invoice that names no contact of its own.
///
/// Scoped to the company's contacts, because a billing contact at another
/// company would be a foreign address on this company's invoices. No clear:
/// the server leaves an absent value unchanged, and "no billing contact" is
/// the state this page exists to make visible rather than easy to return to.
#[component]
fn SetBillingContactModal(
    company_id: String,
    current_id: Option<String>,
    current_name: String,
    onclose: EventHandler<()>,
    onsaved: EventHandler<()>,
) -> Element {
    let mut selected_id = use_signal(|| current_id.clone().unwrap_or_default());
    let mut selected_name = use_signal(|| current_name.clone());
    let mut saving = use_signal(|| false);
    let mut error = use_signal(String::new);
    let can_mutate = crate::hooks::use_can_mutate();

    let picker_selected_id: Option<String> =
        if uuid::Uuid::parse_str(selected_id.read().as_str()).is_ok() {
            Some(selected_id.read().clone())
        } else {
            None
        };
    let unchanged = current_id.as_deref() == Some(selected_id.read().as_str());

    let company_id_for_save = company_id.clone();
    let on_save = move |_| {
        let Ok(contact_uuid) = uuid::Uuid::parse_str(selected_id.read().as_str()) else {
            error.set("Pick a contact.".to_string());
            return;
        };
        if saving() {
            return;
        }
        saving.set(true);
        error.set(String::new());
        let path = format!("/contacts/companies/{company_id_for_save}");
        spawn(async move {
            #[cfg(feature = "app")]
            {
                // `UpdateCompanyRequest` is all-optional; a one-field PUT
                // writes only this column.
                let body = UpdateCompanyBody {
                    default_billing_contact_id: Some(contact_uuid),
                    ..UpdateCompanyBody::default()
                };
                match crate::hooks::fetch::api::put_authed::<serde_json::Value, _>(&path, &body)
                    .await
                {
                    Ok(_) => onsaved.call(()),
                    Err(err) => error.set(format!("Could not set the billing contact: {err}")),
                }
            }
            #[cfg(not(feature = "app"))]
            {
                let _ = (path, contact_uuid);
            }
            saving.set(false);
        });
    };

    rsx! {
        Modal {
            open: true,
            title: "Billing contact".to_string(),
            onclose: move |_| {
                if !saving() {
                    onclose.call(());
                }
            },
            footer: rsx! {
                Button {
                    variant: ButtonVariant::Secondary,
                    onclick: move |_| {
                        if !saving() {
                            onclose.call(());
                        }
                    },
                    "Cancel"
                }
                Button {
                    variant: ButtonVariant::Primary,
                    loading: saving(),
                    disabled: !can_mutate || unchanged || picker_selected_id.is_none(),
                    title: (!can_mutate).then(|| "Can't save while the server is unreachable".to_string()),
                    onclick: on_save,
                    "Save"
                }
            },
            div { class: "space-y-4",
                if !error.read().is_empty() {
                    p { class: "text-sm text-red-600 dark:text-red-400", "{error}" }
                }
                crate::components::ContactPicker {
                    value: selected_name.read().clone(),
                    selected_id: picker_selected_id,
                    label: "Billing contact".to_string(),
                    required: true,
                    company_filter: Some(company_id.clone()),
                    onselect: move |(id, name): (String, String)| {
                        selected_id.set(id);
                        selected_name.set(name);
                    },
                    onclear: move |_| {
                        selected_id.set(String::new());
                        selected_name.set(String::new());
                    },
                }
                p { class: "text-xs text-muted",
                    "Invoices for this company are emailed to this contact unless the invoice names its own. Only contacts at this company are offered, and the contact needs an email address for a send to go through."
                }
            }
        }
    }
}

#[component]
fn AddContactModal(
    company_id: String,
    company_name: String,
    onclose: EventHandler<()>,
    onsaved: EventHandler<()>,
) -> Element {
    let mut selected_id = use_signal(String::new);
    let mut selected_name = use_signal(String::new);
    // The picked contact's current company, carried through from the
    // picker so the move-vs-cancel prompt knows what to show, without
    // a second GET.
    let mut selected_company_id = use_signal(|| None::<uuid::Uuid>);
    let mut selected_company_name = use_signal(|| None::<String>);
    let saving = use_signal(|| false);
    let error = use_signal(String::new);
    let mut confirming_move = use_signal(|| false);
    // block the attach write while the server is unreachable.
    let can_mutate = crate::hooks::use_can_mutate();

    let new_href = format!(
        "/contacts/new?company_id={}&company_name={}",
        urlencoding_minimal(&company_id),
        urlencoding_minimal(&company_name)
    );

    let picker_selected_id: Option<String> =
        if uuid::Uuid::parse_str(selected_id.read().as_str()).is_ok() {
            Some(selected_id.read().clone())
        } else {
            None
        };

    let company_id_for_attach = company_id.clone();
    let company_id_for_confirm = company_id.clone();
    // The actual PUT. Inlined into both the plain-Add path and the
    // move-confirm path, since a single closure cannot be reused:
    // `error`'s String makes the capture non-Copy.
    let run_attach = move |company_id_str: String,
                           mut saving: Signal<bool>,
                           mut error: Signal<String>,
                           mut confirming_move: Signal<bool>,
                           selected_id: Signal<String>,
                           onsaved: EventHandler<()>| {
        let Ok(contact_uuid) = uuid::Uuid::parse_str(selected_id.read().as_str()) else {
            error.set("Pick a contact to attach.".to_string());
            return;
        };
        let Ok(company_uuid) = uuid::Uuid::parse_str(company_id_str.as_str()) else {
            error.set("Invalid company.".to_string());
            return;
        };
        if saving() {
            return;
        }
        saving.set(true);
        error.set(String::new());
        spawn(async move {
            #[cfg(feature = "app")]
            {
                let body = UpdateContactBody {
                    company_id: Some(company_uuid),
                    ..UpdateContactBody::default()
                };
                let path = format!("/contacts/contacts/{contact_uuid}");
                #[derive(serde::Deserialize)]
                struct ContactId {
                    #[allow(dead_code)]
                    id: uuid::Uuid,
                }
                match crate::hooks::fetch::api::put_authed::<ContactId, _>(&path, &body).await {
                    Ok(_) => {
                        // Every sibling view of this contact or its old
                        // and new company must re-render without a reload.
                        crate::hooks::fetch::bump_contacts_generation();
                        crate::hooks::fetch::bump_companies_generation();
                        confirming_move.set(false);
                        onsaved.call(());
                    }
                    Err(err) => {
                        error.set(format!("Could not attach contact: {err}"));
                    }
                }
            }
            saving.set(false);
        });
    };
    let run_attach_for_button = run_attach;
    let run_attach_for_confirm = run_attach;
    let on_attach = move |_| {
        // Picked contact already belongs to a different company? Open
        // the move-vs-cancel prompt instead of PUTing silently (P1-2).
        let current = *selected_company_id.read();
        let target = uuid::Uuid::parse_str(company_id.as_str()).ok();
        match (current, target) {
            (Some(cur), Some(tgt)) if cur != tgt => {
                confirming_move.set(true);
            }
            _ => run_attach_for_button(
                company_id_for_attach.clone(),
                saving,
                error,
                confirming_move,
                selected_id,
                onsaved,
            ),
        }
    };

    rsx! {
        Modal {
            open: true,
            title: "Add Contact".to_string(),
            onclose: move |_| {
                if !saving() {
                    onclose.call(());
                }
            },
            footer: rsx! {
                Button {
                    variant: ButtonVariant::Secondary,
                    onclick: move |_| {
                        if !saving() {
                            onclose.call(());
                        }
                    },
                    "Cancel"
                }
                Button {
                    variant: ButtonVariant::Primary,
                    loading: saving(),
                    // block attach while the server is down.
                    disabled: !can_mutate,
                    title: (!can_mutate).then(|| "Can't attach while the server is unreachable".to_string()),
                    onclick: on_attach,
                    "Add Contact"
                }
            },
            div { class: "space-y-4",
                if !error.read().is_empty() {
                    p { class: "text-sm text-red-600 dark:text-red-400", "{error}" }
                }
                crate::components::ContactPicker {
                    value: selected_name.read().clone(),
                    selected_id: picker_selected_id,
                    label: "Existing contact".to_string(),
                    onselect: move |(id, name): (String, String)| {
                        selected_id.set(id);
                        selected_name.set(name);
                    },
                    onselect_with_company: move |(_, _, cid, cname): (String, String, Option<uuid::Uuid>, Option<String>)| {
                        selected_company_id.set(cid);
                        selected_company_name.set(cname);
                    },
                    onclear: move |_| {
                        selected_id.set(String::new());
                        selected_name.set(String::new());
                        selected_company_id.set(None);
                        selected_company_name.set(None);
                    },
                }
                p { class: "text-xs text-muted",
                    "Search for a contact to attach to this company. If the contact already belongs to another company, you will be asked before moving it."
                }
                div { class: "border-t border-line pt-3",
                    // a routed `Link`, not a raw `<a href>` - the
                    // desktop webview refuses an internal navigation, so the
                    // link would silently do nothing there.
                    //
                    // The wasm arm of the `onclick` below keeps the
                    // hard nav on the web: the Dioxus 0.7 router
                    // `history.replaceState()`s the query away on mount for a
                    // route whose pattern declares none, so only a full page
                    // load leaves `?company_id=` where the destination can read
                    // it. On desktop that arm compiles out and the `Link` does
                    // the navigation, query included.
                    Link {
                        to: new_href.clone(),
                        class: "text-sm text-accent hover:opacity-90",
                        onclick: {
                            let href = new_href.clone();
                            move |_| {
                                #[cfg(target_arch = "wasm32")]
                                if let Some(win) = web_sys::window() {
                                    let _ = win.location().set_href(&href);
                                }
                                #[cfg(not(target_arch = "wasm32"))]
                                let _ = &href;
                            }
                        },
                        "+ Create a new contact instead"
                    }
                }
            }
        }
        // Move-vs-cancel prompt when the picked contact already belongs
        // to a different company. P1-2: the old flow quietly moved the
        // contact with no warning.
        if confirming_move() {
            {
                let old_company = selected_company_name
                    .read()
                    .clone()
                    .unwrap_or_else(|| "another company".to_string());
                let target_company = company_name.clone();
                let picked_name = selected_name.read().clone();
                let message = format!(
                    "{picked_name} currently belongs to {old_company}. Moving will make {target_company} the contact's company instead."
                );
                rsx! {
                    crate::components::ConfirmDialog {
                        open: true,
                        title: "Move contact?".to_string(),
                        message,
                        confirm_text: format!("Move to {target_company}"),
                        cancel_text: "Cancel".to_string(),
                        destructive: false,
                        loading: *saving.read(),
                        error: error.read().clone(),
                        onconfirm: move |_| run_attach_for_confirm(
                            company_id_for_confirm.clone(),
                            saving,
                            error,
                            confirming_move,
                            selected_id,
                            onsaved,
                        ),
                        oncancel: move |_| {
                            if !saving() {
                                confirming_move.set(false);
                            }
                        },
                    }
                }
            }
        }
    }
}

#[component]
fn CompanySitesCard(
    company_id: String,
    mut sites_resource: Resource<Option<Vec<SiteSummary>>>,
    // The Statistics counters (Sites, Contacts, Open Tickets) read denormalized
    // counts off `company_resource`, not the child table resources. Restart it
    // after an add so the Sites counter refreshes in the same render cycle
    // instead of staying stale until a manual reload.
    mut company_resource: Resource<Option<CompanyDetail>>,
) -> Element {
    let snap = sites_resource.read_unchecked();
    // every site is fetched, so the row count IS the full count
    // that feeds the collapsible header badge.
    let count = match &*snap {
        Some(Some(rows)) => Some(rows.len() as u64),
        _ => None,
    };
    let mut editing = use_signal(|| None::<SiteFormState>);
    // ReadOnly staff: hide "New Site" + the row-name editor + per-row actions.
    let can_write = crate::hooks::use_auth().read().can_write();

    rsx! {
        CollapsibleCard {
            title: "Sites",
            // say what a site IS, on the card that introduces them.
            // The word was read as "web sites", which this page invites by
            // carrying a Website field a few inches away. "Site" stays because
            // it is what ConnectWise, HaloPSA and Atera call this and so is the
            // word the audience already has; "Location" is taken by the
            // appointment field, and "Office" is wrong for a warehouse or a
            // datacenter. See the ticket for the rename that was rejected.
            subtitle: "Offices, warehouses and other addresses where this company operates.",
            count,
            actions: rsx! {
                if can_write {
                    Button {
                        variant: ButtonVariant::Link,
                        onclick: {
                            let company_id = company_id.clone();
                            move |_| {
                                editing.set(Some(SiteFormState::new_for_company(&company_id)));
                            }
                        },
                        "New Site"
                    }
                }
            },
            padding: false,
            Table {
                TableHead {
                    TableRow {
                        TableHeader { "Name" }
                        TableHeader { "Address" }
                        TableHeader { "Primary" }
                        TableHeader { span { class: "sr-only", "Actions" } }
                    }
                }
                match &*snap {
                    None => rsx! { TableLoading { columns: 4, rows: 2 } },
                    Some(None) => rsx! { TableEmpty { columns: 4, message: "Could not load sites.".to_string() } },
                    Some(Some(page)) if page.is_empty() => rsx! {
                        // an empty state is where a reader who does
                        // not know what a site is meets the word. Saying only
                        // that there are none teaches them nothing; this says
                        // what to add and why they would.
                        TableEmpty {
                            columns: 4,
                            message: "No locations recorded yet. Add the addresses you visit or support."
                                .to_string(),
                        }
                    },
                    Some(Some(page)) => {
                        // render every site the fetch
                        // returned. Sites per company are small;
                        // the previous `.take(3)` capped the user
                        // out of seeing the rest because Sites has
                        // no "View all" escape link.
                        let rows: Vec<_> = page.clone();
                        let company_id = company_id.clone();
                        rsx! {
                            TableBody {
                                for site in rows.into_iter() {
                                    {
                                        let key = site.id.to_string();
                                        let delete_path = format!("/contacts/sites/{key}");
                                        let parts: Vec<String> = [
                                            site.address.line1.clone(),
                                            site.address.city.clone(),
                                            site.address.state.clone(),
                                        ]
                                        .into_iter()
                                        .flatten()
                                        .filter(|s| !s.is_empty())
                                        .collect();
                                        let addr = parts.join(", ");
                                        let is_primary = site.is_primary;
                                        let site_for_edit = site.clone();
                                        let company_id_for_edit = company_id.clone();
                                        let site_for_actions = site.clone();
                                        let company_id_for_actions = company_id.clone();
                                        rsx! {
                                            TableRow { key: "{key}", class: "group",
                                                TableCell {
                                                    if can_write {
                                                        Button {
                                                            variant: ButtonVariant::Link,
                                                            class: "text-left".to_string(),
                                                            onclick: move |_| {
                                                                editing.set(Some(SiteFormState::from_existing(
                                                                    &company_id_for_edit,
                                                                    &site_for_edit,
                                                                )));
                                                            },
                                                            "{site.name}"
                                                        }
                                                    } else {
                                                        span { class: "font-medium text-content", "{site.name}" }
                                                    }
                                                }
                                                TableCell { class: "text-muted", "{addr}" }
                                                TableCell {
                                                    if is_primary {
                                                        Badge { variant: BadgeVariant::Blue, "Primary" }
                                                    }
                                                }
                                                TableCell { class: "w-10",
                                                    RowActions {
                                                        on_edit: move |_| {
                                                            editing.set(Some(SiteFormState::from_existing(
                                                                &company_id_for_actions,
                                                                &site_for_actions,
                                                            )));
                                                        },
                                                        delete_path,
                                                        delete_label: "site".to_string(),
                                                        // SPEC-7.6.5: restart both resources on delete too.
                                                        on_deleted: move |_| {
                                                            sites_resource.restart();
                                                            company_resource.restart();
                                                        },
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

        if let Some(state) = editing.read().clone() {
            SiteFormModal {
                state,
                onclose: move |_| { editing.set(None); },
                // SPEC-7.6.5: restart both resources on save so the site
                // count updates without a manual reload.
                onsaved: move |_| {
                    editing.set(None);
                    sites_resource.restart();
                    // Refresh the denormalized counts so the Sites counter in
                    // the Statistics card updates without a manual reload.
                    company_resource.restart();
                },
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
struct SiteFormState {
    company_id: String,
    /// Some => edit existing site
    site_id: Option<String>,
    name: String,
    line1: String,
    line2: String,
    city: String,
    state: String,
    postal_code: String,
    country: String,
    phone: String,
    is_primary: bool,
    timezone: String,
}

impl SiteFormState {
    fn new_for_company(company_id: &str) -> Self {
        Self {
            company_id: company_id.to_string(),
            site_id: None,
            name: String::new(),
            line1: String::new(),
            line2: String::new(),
            city: String::new(),
            state: String::new(),
            postal_code: String::new(),
            country: String::new(),
            phone: String::new(),
            is_primary: false,
            timezone: String::new(),
        }
    }

    fn from_existing(company_id: &str, site: &SiteSummary) -> Self {
        Self {
            company_id: company_id.to_string(),
            site_id: Some(site.id.to_string()),
            name: site.name.clone(),
            line1: site.address.line1.clone().unwrap_or_default(),
            line2: site.address.line2.clone().unwrap_or_default(),
            city: site.address.city.clone().unwrap_or_default(),
            state: site.address.state.clone().unwrap_or_default(),
            postal_code: site.address.postal_code.clone().unwrap_or_default(),
            country: site.address.country.clone().unwrap_or_default(),
            phone: site.phone.clone().unwrap_or_default(),
            is_primary: site.is_primary,
            timezone: site.timezone.clone().unwrap_or_default(),
        }
    }
}

#[derive(Props, Clone, PartialEq)]
struct SiteFormModalProps {
    state: SiteFormState,
    onclose: EventHandler<()>,
    onsaved: EventHandler<()>,
}

#[component]
fn SiteFormModal(props: SiteFormModalProps) -> Element {
    let initial = props.state.clone();
    let is_edit = initial.site_id.is_some();
    let modal_title = if is_edit { "Edit Site" } else { "New Site" };

    let mut name = use_signal(|| initial.name.clone());
    let mut line1 = use_signal(|| initial.line1.clone());
    let mut line2 = use_signal(|| initial.line2.clone());
    let mut city = use_signal(|| initial.city.clone());
    let mut state = use_signal(|| initial.state.clone());
    let postal = use_signal(|| initial.postal_code.clone());
    let country = use_signal(|| initial.country.clone());
    let phone = use_signal(|| initial.phone.clone());
    let timezone = use_signal(|| initial.timezone.clone());
    let mut is_primary = use_signal(|| initial.is_primary);
    let mut saving = use_signal(|| false);
    let mut deleting = use_signal(|| false);
    let mut error = use_signal(String::new);
    // Per-field inline validation errors.
    let mut phone_err = use_signal(String::new);
    let mut tz_err = use_signal(String::new);
    let mut postal_err = use_signal(String::new);
    let mut country_err = use_signal(String::new);
    // block the site create / save / delete writes while the server
    // is unreachable. Reactive: re-enables on reconnect.
    let can_mutate = crate::hooks::use_can_mutate();

    let onclose = props.onclose;
    let onsaved = props.onsaved;

    let save_state = initial.clone();
    let handle_save = move |_| {
        if saving() || deleting() {
            return;
        }
        error.set(String::new());
        phone_err.set(String::new());
        tz_err.set(String::new());
        postal_err.set(String::new());
        country_err.set(String::new());
        // validate all fields and report every failure at once, then
        // focus the first invalid (in on-screen order). Name has no inline slot,
        // so it stays on the banner; the rest use their per-field slots. The
        // bespoke validators that parse-and-return are kept and unwrapped past
        // the single bail.
        // SPEC-7.5.4: a company_id/name parse failure routes to the banner;
        // phone/timezone/postal/country route to their own inline slots.
        let mut guard = FormGuard::new();
        if name.read().trim().is_empty() {
            error.set("Site name is required.".to_string());
            guard.note_invalid(Some("site_name"));
        }
        // `CreateSiteRequest::company_id` is a `Uuid`. The value is
        // this modal's own route parameter rather than a field, so a failure
        // has no inline slot and goes to the banner.
        let company_res = uuid::Uuid::parse_str(&save_state.company_id);
        if let Err(e) = &company_res {
            tracing::warn!(
                "site company id {} is not a uuid: {e}",
                save_state.company_id
            );
            error.set(
                "The company this site belongs to could not be read, so nothing was saved."
                    .to_string(),
            );
            guard.note_invalid(Some("site_name"));
        }
        let phone_res = validate_phone_field(&phone.read(), "Phone");
        if let Err(msg) = &phone_res {
            phone_err.set(msg.clone());
            guard.note_invalid(Some("site_phone"));
        }
        let tz_res = validate_timezone_field(&timezone.read());
        if let Err(msg) = &tz_res {
            tz_err.set(msg.clone());
            guard.note_invalid(Some("site_timezone"));
        }
        let postal_res = validate_postal_field(&postal.read());
        if let Err(msg) = &postal_res {
            postal_err.set(msg.clone());
            guard.note_invalid(Some("site_postal"));
        }
        let country_res = validate_country_field(&country.read());
        if let Err(msg) = &country_res {
            country_err.set(msg.clone());
            guard.note_invalid(Some("site_country"));
        }
        if guard.blocked() {
            return;
        }
        let company_value = company_res.expect("company id parsed above");
        let phone_value = phone_res.expect("phone validated above");
        let tz_value = tz_res.expect("timezone validated above");
        let postal_value = postal_res.expect("postal validated above");
        let country_value = country_res.expect("country validated above");
        saving.set(true);
        let body = SiteFormBody {
            company_id: company_value,
            name: name.read().trim().to_string(),
            address: Address {
                line1: optional_string(&line1.read()),
                line2: optional_string(&line2.read()),
                city: optional_string(&city.read()),
                state: optional_string(&state.read()),
                postal_code: postal_value,
                country: country_value,
            },
            phone: phone_value,
            is_primary: *is_primary.read(),
            timezone: tz_value,
        };
        let site_id = save_state.site_id.clone();
        spawn(async move {
            #[cfg(feature = "app")]
            {
                let result: Result<(), String> = match site_id {
                    None => crate::hooks::fetch::api::post_authed::<serde_json::Value, _>(
                        "/contacts/sites",
                        &body,
                    )
                    .await
                    .map(|_| ()),
                    Some(id) => {
                        let path = format!("/contacts/sites/{id}");
                        crate::hooks::fetch::api::put_authed::<serde_json::Value, _>(&path, &body)
                            .await
                            .map(|_| ())
                    }
                };
                match result {
                    Ok(()) => onsaved.call(()),
                    Err(err) => error.set(format!("Could not save site: {err}")),
                }
            }
            saving.set(false);
        });
    };

    let delete_id = initial.site_id.clone();
    let can_delete = delete_id.is_some();
    // Delete opens the styled ConfirmDialog; the DELETE runs
    // from `on_confirm_delete` once the user confirms.
    let mut confirming_delete = use_signal(|| false);
    let handle_delete = move |_| {
        if !can_delete || saving() || deleting() {
            return;
        }
        confirming_delete.set(true);
    };
    let on_confirm_delete = move |_: ()| {
        let Some(id) = delete_id.clone() else { return };
        if deleting() {
            return;
        }
        deleting.set(true);
        error.set(String::new());
        spawn(async move {
            #[cfg(feature = "app")]
            {
                let path = format!("/contacts/sites/{id}");
                match crate::hooks::fetch::api::delete_authed(&path).await {
                    Ok(()) => onsaved.call(()),
                    Err(err) => error.set(format!("Could not delete site: {err}")),
                }
            }
            deleting.set(false);
            confirming_delete.set(false);
        });
    };

    let footer = rsx! {
        if is_edit {
            Button {
                variant: ButtonVariant::Danger,
                loading: *deleting.read(),
                // block delete while the server is down.
                disabled: !can_mutate,
                title: (!can_mutate).then(|| "Can't delete while the server is unreachable".to_string()),
                onclick: handle_delete,
                "Delete"
            }
        }
        div { class: "flex-1" }
        Button {
            variant: ButtonVariant::Secondary,
            onclick: move |_| onclose.call(()),
            "Cancel"
        }
        Button {
            variant: ButtonVariant::Primary,
            loading: *saving.read(),
            // block save while the server is down.
            disabled: !can_mutate,
            title: (!can_mutate).then(|| "Can't save while the server is unreachable".to_string()),
            onclick: handle_save,
            if is_edit { "Save Changes" } else { "Create Site" }
        }
    };

    rsx! {
        Modal {
            open: true,
            title: modal_title,
            size: crate::components::ModalSize::Large,
            onclose: move |_| onclose.call(()),
            footer,
            div { class: "space-y-4",
                // the same sentence the card carries, once, where
                // somebody is about to type an address into the form. Only on
                // the create path: an edit already has the answer in front of it.
                if !is_edit {
                    p { class: "text-sm text-muted",
                        "A site is an office, warehouse or other address where this company operates."
                    }
                }
                if !error.read().is_empty() {
                    ErrorBanner { "{error.read()}" }
                }
                crate::components::Input {
                    name: "site_name",
                    label: "Name",
                    placeholder: "e.g. Main Office",
                    required: true,
                    value: name.read().clone(),
                    oninput: move |e: FormEvent| name.set(e.value()),
                }
                div { class: "grid grid-cols-1 gap-4 sm:grid-cols-2",
                    crate::components::Input {
                        name: "site_line1",
                        label: "Street",
                        value: line1.read().clone(),
                        oninput: move |e: FormEvent| line1.set(e.value()),
                    }
                    crate::components::Input {
                        name: "site_line2",
                        label: "Street (line 2)",
                        value: line2.read().clone(),
                        oninput: move |e: FormEvent| line2.set(e.value()),
                    }
                    crate::components::Input {
                        name: "site_city",
                        label: "City",
                        value: city.read().clone(),
                        oninput: move |e: FormEvent| city.set(e.value()),
                    }
                    crate::components::Input {
                        name: "site_state",
                        label: "State / Region",
                        value: state.read().clone(),
                        oninput: move |e: FormEvent| state.set(e.value()),
                    }
                    crate::components::Input {
                        name: "site_postal",
                        label: "Postal Code",
                        value: postal.read().clone(),
                        error: postal_err(),
                        oninput: clear_on_edit(postal, postal_err),
                    }
                    crate::components::Input {
                        name: "site_country",
                        label: "Country",
                        placeholder: "US",
                        value: country.read().clone(),
                        error: country_err(),
                        oninput: clear_on_edit(country, country_err),
                    }
                    crate::components::Input {
                        name: "site_phone",
                        label: "Phone",
                        r#type: "tel",
                        inputmode: "tel",
                        autocomplete: "tel",
                        value: phone.read().clone(),
                        error: phone_err(),
                        oninput: clear_on_edit(phone, phone_err),
                    }
                    crate::components::Input {
                        name: "site_timezone",
                        label: "Timezone",
                        placeholder: "e.g. America/New_York",
                        value: timezone.read().clone(),
                        error: tz_err(),
                        oninput: clear_on_edit(timezone, tz_err),
                    }
                }
                crate::components::Checkbox {
                    name: "site_is_primary",
                    label: "Primary site",
                    checked: *is_primary.read(),
                    help: "Marks this as the main location for the company.",
                    onchange: move |_| {
                        let next = !*is_primary.read();
                        is_primary.set(next);
                    },
                }
            }
        }
        crate::components::ConfirmDialog {
            open: confirming_delete(),
            title: "Delete site".to_string(),
            message: "Delete this site? This cannot be undone.".to_string(),
            confirm_text: "Delete".to_string(),
            cancel_text: "Cancel".to_string(),
            destructive: true,
            loading: *deleting.read(),
            onconfirm: on_confirm_delete,
            oncancel: move |_| {
                if !*deleting.read() {
                    confirming_delete.set(false);
                }
            },
        }
    }
}

#[component]
fn CompanyTicketsCard(
    company_id: String,
    company_name: String,
    mut tickets_resource: Resource<Option<PaginatedTicketSummaries>>,
) -> Element {
    let snap = tickets_resource.read_unchecked();
    let count = match &*snap {
        Some(Some(page)) => Some(page.meta.total),
        _ => None,
    };
    let navigator = use_navigator();
    // offer a "New Ticket" path straight from the company so a
    // user no longer has to leave for the global ticket list to start one.
    // The query params pre-fill the company on the New Ticket form.
    let new_ticket_href = format!(
        "/tickets/new?company_id={}&company_name={}",
        urlencoding_minimal(&company_id),
        urlencoding_minimal(&company_name)
    );
    // "View All" stays scoped to this company.
    let view_all_href = format!("/tickets?company_id={}", urlencoding_minimal(&company_id));
    // ReadOnly staff: hide "New Ticket" shortcut; keep list + View All.
    let can_write = crate::hooks::use_auth().read().can_write();
    rsx! {
        CollapsibleCard {
            title: "Recent Tickets",
            count,
            actions: rsx! {
                if can_write {
                    Link {
                        to: new_ticket_href.clone(),
                        class: "text-sm text-accent hover:opacity-90",
                        "New Ticket"
                    }
                }
                Link {
                    to: view_all_href.clone(),
                    class: "text-sm text-accent hover:opacity-90",
                    "View All"
                }
            },
            padding: false,
            Table {
                TableHead {
                    TableRow {
                        TableHeader { "Ticket" }
                        TableHeader { "Status" }
                        TableHeader { span { class: "sr-only", "Actions" } }
                    }
                }
                match &*snap {
                    None => rsx! { TableLoading { columns: 3, rows: 3 } },
                    Some(None) => rsx! { TableEmpty { columns: 3, message: "Could not load tickets.".to_string() } },
                    Some(Some(page)) if page.data.is_empty() => rsx! {
                        TableEmpty { columns: 3, message: "No tickets for this company yet.".to_string() }
                    },
                    Some(Some(page)) => {
                        // cap the preview at three rows.
                        let rows: Vec<_> = page.data.iter().take(3).cloned().collect();
                        rsx! {
                            TableBody {
                                for ticket in rows.into_iter() {
                                    {
                                        let id = ticket.id.to_string();
                                        let key = id.clone();
                                        let edit_id = id.clone();
                                        let delete_path = format!("/tickets/{id}");
                                        let number = ticket.ticket_number.clone();
                                        let title = ticket.title.clone();
                                        let status_name = ticket.status.name.clone();
                                        let variant = if ticket.status.is_closed {
                                            BadgeVariant::Gray
                                        } else {
                                            BadgeVariant::Blue
                                        };
                                        rsx! {
                                            TableRow { key: "{key}", class: "group",
                                                TableCell {
                                                    div {
                                                        Link {
                                                            to: Route::TicketDetail { id: id.clone() },
                                                            class: "font-medium text-accent hover:opacity-90",
                                                            "{number}"
                                                        }
                                                        p { class: "text-sm text-muted", "{title}" }
                                                    }
                                                }
                                                TableCell {
                                                    Badge { variant, "{status_name}" }
                                                }
                                                TableCell { class: "w-10",
                                                    RowActions {
                                                        on_edit: move |_| { navigator.push(Route::TicketDetail { id: edit_id.clone() }); },
                                                        delete_path,
                                                        delete_label: "ticket".to_string(),
                                                        on_deleted: move |_| { tickets_resource.restart(); },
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
    }
}

// ============================================================================
// company-scoped relationship cards (Contracts, Projects, Invoices,
// Assets). Each decodes a lightweight subset of its module's list response.
// Status/money helpers are kept local (the per-module versions are private)
// so this stays a single-file change.
// ============================================================================

/// Read the `meta.total` of a list resource, defaulting to 0 while loading or
/// on fetch failure. Feeds the Statistics counts without a separate count call.
fn paginated_total<T: 'static>(res: &Resource<Option<Paginated<T>>>) -> u64 {
    match &*res.read_unchecked() {
        Some(Some(p)) => p.meta.total,
        _ => 0,
    }
}

/// Money fields arrive either as a JSON string (rust_decimal's serde form) or
/// a bare number depending on the endpoint. Decode either into the raw string
/// so `format_money_str` can render it; absent -> `None`.
fn de_money_opt<'de, D>(d: D) -> Result<Option<String>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Ok(match Option::<serde_json::Value>::deserialize(d)? {
        Some(serde_json::Value::String(s)) => Some(s),
        Some(serde_json::Value::Number(n)) => Some(n.to_string()),
        _ => None,
    })
}

/// Render an optional money string; `None` -> `-`.
fn money_label(v: &Option<String>) -> String {
    match v {
        Some(s) => format_money_str(s),
        None => "-".to_string(),
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
struct ContractSummary {
    id: uuid::Uuid,
    #[serde(default)]
    name: String,
    #[serde(default)]
    status: String,
    #[serde(default, deserialize_with = "de_money_opt")]
    billing_amount: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
struct ProjectSummary {
    id: uuid::Uuid,
    #[serde(default)]
    name: String,
    #[serde(default)]
    status: String,
    #[serde(default, deserialize_with = "de_money_opt")]
    budget_amount: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
struct InvoiceSummary {
    id: uuid::Uuid,
    #[serde(default)]
    invoice_number: String,
    #[serde(default)]
    status: String,
    #[serde(default, deserialize_with = "de_money_opt")]
    balance_due: Option<String>,
    /// overdue is DERIVED by the server and is not a `status`
    /// (server): `status` stays `sent` while the balance goes past
    /// its due date, so a panel that read only `status` showed "Sent" for an
    /// invoice weeks overdue, and a user on this page could not tell an issued
    /// invoice from an overdue one. These two are what carries it, and they
    /// are the tenant's day rather than the browser's, which is why the client
    /// renders what it is told instead of comparing `due_date` itself.
    #[serde(default)]
    is_overdue: bool,
    #[serde(default)]
    days_overdue: i64,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
struct AssetSummary {
    id: uuid::Uuid,
    #[serde(default)]
    name: String,
    #[serde(default)]
    asset_type_id: Option<uuid::Uuid>,
    #[serde(default)]
    status: String,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
struct CompanyBackupStatusWire {
    #[serde(default)]
    systems: Vec<CompanySystemBackupWire>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
struct CompanySystemBackupWire {
    monitored_system_id: uuid::Uuid,
    #[serde(default)]
    system_name: String,
    #[serde(default)]
    latest: Option<CurrentObservationWire>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
struct CurrentObservationWire {
    #[serde(default)]
    outcome: String,
    observed_at: chrono::DateTime<chrono::Utc>,
}

fn backup_outcome_badge(outcome: &str) -> (BadgeVariant, &'static str) {
    match outcome {
        "success" => (BadgeVariant::Green, "Succeeded"),
        "warning" => (BadgeVariant::Yellow, "Warning"),
        "failure" => (BadgeVariant::Red, "Failed"),
        _ => (BadgeVariant::Gray, "Unknown"),
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
struct OpportunityWire {
    id: uuid::Uuid,
    #[serde(default)]
    title: String,
    #[serde(default)]
    stage: String,
    #[serde(default)]
    value_amount: Option<rust_decimal::Decimal>,
    #[serde(default)]
    currency: String,
    #[serde(default)]
    expected_close_date: Option<chrono::NaiveDate>,
}

fn opportunity_stage_badge(stage: &str) -> (BadgeVariant, &'static str) {
    match stage {
        "lead" => (BadgeVariant::Gray, "Lead"),
        "qualified" => (BadgeVariant::Blue, "Qualified"),
        "proposal" => (BadgeVariant::Yellow, "Proposal"),
        "negotiation" => (BadgeVariant::Orange, "Negotiation"),
        "won" => (BadgeVariant::Green, "Won"),
        "lost" => (BadgeVariant::Red, "Lost"),
        _ => (BadgeVariant::Gray, "Unknown"),
    }
}

#[component]
fn CompanyOpportunitiesCard(resource: Resource<Option<Vec<OpportunityWire>>>) -> Element {
    let snap = resource.read_unchecked();
    let count = match &*snap {
        Some(Some(rows)) => Some(rows.len() as u64),
        _ => None,
    };
    rsx! {
        CollapsibleCard {
            title: "Opportunities",
            count,
            padding: false,
            Table {
                TableHead {
                    TableRow {
                        TableHeader { "Title" }
                        TableHeader { "Stage" }
                        TableHeader { "Value" }
                        TableHeader { "Expected Close" }
                    }
                }
                match &*snap {
                    None => rsx! { TableLoading { columns: 4, rows: 3 } },
                    Some(None) => rsx! {
                        TableEmpty { columns: 4, message: "Could not load opportunities.".to_string() }
                    },
                    Some(Some(rows)) if rows.is_empty() => rsx! {
                        TableEmpty { columns: 4, message: "No open opportunities for this client yet.".to_string() }
                    },
                    Some(Some(rows)) => {
                        let rows = rows.to_vec();
                        rsx! {
                            TableBody {
                                for opp in rows.into_iter() {
                                    {
                                        let key = opp.id.to_string();
                                        let title = if opp.title.trim().is_empty() {
                                            "Untitled".to_string()
                                        } else {
                                            opp.title.clone()
                                        };
                                        let (variant, stage_label) = opportunity_stage_badge(&opp.stage);
                                        let value = crate::utils::money::format_money_opt(opp.value_amount);
                                        let close = match opp.expected_close_date {
                                            Some(d) => d.format("%Y-%m-%d").to_string(),
                                            None => "-".to_string(),
                                        };
                                        rsx! {
                                            TableRow { key: "{key}",
                                                TableCell { class: "font-medium", "{title}" }
                                                TableCell { Badge { variant, "{stage_label}" } }
                                                TableCell { class: "text-muted", "{value}" }
                                                TableCell { class: "text-muted", "{close}" }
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
    }
}

/// Articles scoped to this company. Self-fetching with the `?company_id=`
/// filter added, so the detail page does not have to thread a
/// resource through for it. Shows the first few; a "View all" link opens
/// the per-company KB view (`/kb/companies/:id`).
#[component]
fn CompanyKbCard(company_id: String) -> Element {
    let id_for_fetch = company_id.clone();
    let articles = use_resource(use_reactive!(|id_for_fetch| async move {
        let _gen = crate::hooks::fetch::active_tenant_generation();
        let _reachable = crate::hooks::use_server_reachable();
        let token = crate::hooks::fetch::api::current_access_token()?;
        let path = format!("/kb/articles?company_id={id_for_fetch}&page=1&per_page=5");
        crate::hooks::fetch::api::get_with_auth::<Paginated<crate::modules::kb::KbArticle>>(
            &path, &token,
        )
        .await
        .inspect_err(|e| tracing::warn!("company KB card load failed for {id_for_fetch}: {e}"))
        .ok()
    }));
    let snap = articles.read_unchecked();
    let count: Option<u64> = match &*snap {
        Some(Some(page)) => Some(page.meta.total),
        _ => None,
    };
    let view_all_href = format!("/kb/companies/{company_id}");
    rsx! {
        CollapsibleCard {
            title: "Knowledge Base",
            count,
            actions: rsx! {
                Link {
                    to: view_all_href,
                    class: "text-sm text-accent hover:opacity-90",
                    "View All"
                }
            },
            padding: false,
            Table {
                TableHead {
                    TableRow {
                        TableHeader { "Title" }
                        TableHeader { "Updated" }
                    }
                }
                match &*snap {
                    None => rsx! { TableLoading { columns: 2, rows: 3 } },
                    Some(None) => rsx! {
                        TableEmpty { columns: 2, message: "Could not load articles.".to_string() }
                    },
                    Some(Some(page)) if page.data.is_empty() => rsx! {
                        TableEmpty { columns: 2, message: "No KB articles scoped to this company yet.".to_string() }
                    },
                    Some(Some(page)) => {
                        let rows: Vec<_> = page.data.iter().take(5).cloned().collect();
                        rsx! {
                            TableBody {
                                for article in rows.into_iter() {
                                    {
                                        let id = article.id.to_string();
                                        let key = id.clone();
                                        let title = article.title.clone();
                                        let updated = article
                                            .updated_at
                                            .map(|d| d.format("%Y-%m-%d").to_string())
                                            .unwrap_or_default();
                                        rsx! {
                                            TableRow { key: "{key}",
                                                TableCell {
                                                    Link {
                                                        to: Route::KBArticleDetail { id: id.clone() },
                                                        class: "font-medium text-accent hover:opacity-90",
                                                        "{title}"
                                                    }
                                                }
                                                TableCell { class: "text-muted", "{updated}" }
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
    }
}

#[component]
fn CompanyBackupStatusCard(resource: Resource<Option<CompanyBackupStatusWire>>) -> Element {
    let snap = resource.read_unchecked();
    let count = match &*snap {
        Some(Some(wire)) => Some(wire.systems.len() as u64),
        _ => None,
    };
    rsx! {
        CollapsibleCard {
            title: "Backup Status",
            count,
            padding: false,
            Table {
                TableHead {
                    TableRow {
                        TableHeader { "System" }
                        TableHeader { "Backup" }
                        TableHeader { "Last Observed" }
                    }
                }
                match &*snap {
                    None => rsx! { TableLoading { columns: 3, rows: 3 } },
                    Some(None) => rsx! {
                        TableEmpty { columns: 3, message: "Could not load backup status.".to_string() }
                    },
                    Some(Some(wire)) if wire.systems.is_empty() => rsx! {
                        TableEmpty { columns: 3, message: "No monitored systems for this client yet.".to_string() }
                    },
                    Some(Some(wire)) => {
                        let rows = wire.systems.to_vec();
                        rsx! {
                            TableBody {
                                for system in rows.into_iter() {
                                    {
                                        let key = system.monitored_system_id.to_string();
                                        let name = if system.system_name.trim().is_empty() {
                                            key.clone()
                                        } else {
                                            system.system_name.clone()
                                        };
                                        let (variant, label, observed) = match system.latest.as_ref() {
                                            Some(obs) => {
                                                let (v, l) = backup_outcome_badge(&obs.outcome);
                                                let when = crate::utils::datetime::fmt_relative(obs.observed_at);
                                                (v, l, when)
                                            }
                                            None => (BadgeVariant::Gray, "No data", "-".to_string()),
                                        };
                                        rsx! {
                                            TableRow { key: "{key}",
                                                TableCell { class: "font-medium", "{name}" }
                                                TableCell { Badge { variant, "{label}" } }
                                                TableCell { class: "text-muted", "{observed}" }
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
    }
}

#[component]
fn CompanyContractsCard(
    company_id: String,
    mut contracts_resource: Resource<Option<Paginated<ContractSummary>>>,
) -> Element {
    let snap = contracts_resource.read_unchecked();
    let count = match &*snap {
        Some(Some(page)) => Some(page.meta.total),
        _ => None,
    };
    let navigator = use_navigator();
    let view_all_href = format!("/contracts?company_id={}", urlencoding_minimal(&company_id));
    // "New Contract" CTA pre-fills this company on the create form
    // (Company appears in the create URL as `?company_id=<uuid>` and the
    // destination form reads it - see `ContractNewPage`).
    let new_contract_href = format!(
        "/contracts/new?company_id={}",
        urlencoding_minimal(&company_id)
    );
    // ReadOnly staff: hide "New Contract"; keep View All.
    let can_write = crate::hooks::use_auth().read().can_write();
    rsx! {
        CollapsibleCard {
            title: "Contracts",
            count,
            actions: rsx! {
                if can_write {
                    Link {
                        to: new_contract_href.clone(),
                        class: "text-sm text-accent hover:opacity-90",
                        "New Contract"
                    }
                }
                Link {
                    to: view_all_href.clone(),
                    class: "text-sm text-accent hover:opacity-90",
                    "View All"
                }
            },
            padding: false,
            Table {
                TableHead {
                    TableRow {
                        TableHeader { "Contract" }
                        TableHeader { "Value" }
                        TableHeader { "Status" }
                        TableHeader { span { class: "sr-only", "Actions" } }
                    }
                }
                match &*snap {
                    None => rsx! { TableLoading { columns: 4, rows: 3 } },
                    Some(None) => rsx! { TableEmpty { columns: 4, message: "Could not load contracts.".to_string() } },
                    Some(Some(page)) if page.data.is_empty() => rsx! {
                        TableEmpty { columns: 4, message: "No contracts for this company yet.".to_string() }
                    },
                    Some(Some(page)) => {
                        let rows: Vec<_> = page.data.iter().take(3).cloned().collect();
                        rsx! {
                            TableBody {
                                for contract in rows.into_iter() {
                                    {
                                        let id = contract.id.to_string();
                                        let key = id.clone();
                                        let edit_id = id.clone();
                                        let delete_path = format!("/contracts/{id}");
                                        let name = contract.name.clone();
                                        let value = money_label(&contract.billing_amount);
                                        let (variant, label) = contract_status_badge(&contract.status);
                                        rsx! {
                                            TableRow { key: "{key}", class: "group",
                                                TableCell {
                                                    Link {
                                                        to: Route::ContractDetail { id: id.clone() },
                                                        class: "font-medium text-accent hover:opacity-90",
                                                        "{name}"
                                                    }
                                                }
                                                TableCell { class: "font-medium", "{value}" }
                                                TableCell { Badge { variant, "{label}" } }
                                                TableCell { class: "w-10",
                                                    RowActions {
                                                        on_edit: move |_| { navigator.push(Route::ContractEdit { id: edit_id.clone() }); },
                                                        delete_path,
                                                        delete_label: "contract".to_string(),
                                                        on_deleted: move |_| { contracts_resource.restart(); },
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
    }
}

#[component]
fn CompanyProjectsCard(
    company_id: String,
    mut projects_resource: Resource<Option<Paginated<ProjectSummary>>>,
) -> Element {
    let snap = projects_resource.read_unchecked();
    let count = match &*snap {
        Some(Some(page)) => Some(page.meta.total),
        _ => None,
    };
    let navigator = use_navigator();
    let view_all_href = format!("/projects?company_id={}", urlencoding_minimal(&company_id));
    // "New Project" CTA pre-fills this company on the create form.
    let new_project_href = format!(
        "/projects/new?company_id={}",
        urlencoding_minimal(&company_id)
    );
    // ReadOnly staff: hide "New Project"; keep View All.
    let can_write = crate::hooks::use_auth().read().can_write();
    rsx! {
        CollapsibleCard {
            title: "Projects",
            count,
            actions: rsx! {
                if can_write {
                    Link {
                        to: new_project_href.clone(),
                        class: "text-sm text-accent hover:opacity-90",
                        "New Project"
                    }
                }
                Link {
                    to: view_all_href.clone(),
                    class: "text-sm text-accent hover:opacity-90",
                    "View All"
                }
            },
            padding: false,
            Table {
                TableHead {
                    TableRow {
                        TableHeader { "Project" }
                        TableHeader { "Budget" }
                        TableHeader { "Status" }
                        TableHeader { span { class: "sr-only", "Actions" } }
                    }
                }
                match &*snap {
                    None => rsx! { TableLoading { columns: 4, rows: 3 } },
                    Some(None) => rsx! { TableEmpty { columns: 4, message: "Could not load projects.".to_string() } },
                    Some(Some(page)) if page.data.is_empty() => rsx! {
                        TableEmpty { columns: 4, message: "No projects for this company yet.".to_string() }
                    },
                    Some(Some(page)) => {
                        let rows: Vec<_> = page.data.iter().take(3).cloned().collect();
                        rsx! {
                            TableBody {
                                for project in rows.into_iter() {
                                    {
                                        let id = project.id.to_string();
                                        let key = id.clone();
                                        let edit_id = id.clone();
                                        let delete_path = format!("/projects/{id}");
                                        let name = project.name.clone();
                                        let budget = money_label(&project.budget_amount);
                                        let (variant, label) = project_status_badge(&project.status);
                                        rsx! {
                                            TableRow { key: "{key}", class: "group",
                                                TableCell {
                                                    Link {
                                                        to: Route::ProjectDetail { id: id.clone() },
                                                        class: "font-medium text-accent hover:opacity-90",
                                                        "{name}"
                                                    }
                                                }
                                                TableCell { class: "font-medium", "{budget}" }
                                                TableCell { Badge { variant, "{label}" } }
                                                TableCell { class: "w-10",
                                                    RowActions {
                                                        on_edit: move |_| { navigator.push(Route::ProjectDetail { id: edit_id.clone() }); },
                                                        delete_path,
                                                        delete_label: "project".to_string(),
                                                        on_deleted: move |_| { projects_resource.restart(); },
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
    }
}

#[component]
fn CompanyInvoicesCard(
    company_id: String,
    mut invoices_resource: Resource<Option<Paginated<InvoiceSummary>>>,
) -> Element {
    let snap = invoices_resource.read_unchecked();
    let count = match &*snap {
        Some(Some(page)) => Some(page.meta.total),
        _ => None,
    };
    let navigator = use_navigator();
    let view_all_href = format!("/invoices?company_id={}", urlencoding_minimal(&company_id));
    // "New Invoice" CTA pre-fills this company on the create form.
    let new_invoice_href = format!(
        "/invoices/new?company_id={}",
        urlencoding_minimal(&company_id)
    );
    // the company's account over a period, seeded with this
    // company the same way View All is.
    let statement_href = format!(
        "/statements?company_id={}",
        urlencoding_minimal(&company_id)
    );
    // ReadOnly staff: hide "New Invoice"; Statement + View All stay visible.
    let can_write = crate::hooks::use_auth().read().can_write();
    rsx! {
        CollapsibleCard {
            title: "Invoices",
            count,
            actions: rsx! {
                if can_write {
                    Link {
                        to: new_invoice_href.clone(),
                        class: "text-sm text-accent hover:opacity-90",
                        "New Invoice"
                    }
                }
                Link {
                    to: statement_href.clone(),
                    class: "text-sm text-accent hover:opacity-90",
                    "Statement"
                }
                Link {
                    to: view_all_href.clone(),
                    class: "text-sm text-accent hover:opacity-90",
                    "View All"
                }
            },
            padding: false,
            Table {
                TableHead {
                    TableRow {
                        TableHeader { "Invoice" }
                        TableHeader { "Balance" }
                        TableHeader { "Status" }
                        TableHeader { span { class: "sr-only", "Actions" } }
                    }
                }
                match &*snap {
                    None => rsx! { TableLoading { columns: 4, rows: 3 } },
                    Some(None) => rsx! { TableEmpty { columns: 4, message: "Could not load invoices.".to_string() } },
                    Some(Some(page)) if page.data.is_empty() => rsx! {
                        TableEmpty { columns: 4, message: "No invoices for this company yet.".to_string() }
                    },
                    Some(Some(page)) => {
                        let rows: Vec<_> = page.data.iter().take(3).cloned().collect();
                        rsx! {
                            TableBody {
                                for invoice in rows.into_iter() {
                                    {
                                        let id = invoice.id.to_string();
                                        let key = id.clone();
                                        let edit_id = id.clone();
                                        let delete_path = format!("/invoices/{id}");
                                        let number = invoice.invoice_number.clone();
                                        let balance = money_label(&invoice.balance_due);
                                        let (variant, label) = invoice_status_badge(&invoice.status);
                                        let overdue_days =
                                            invoice.is_overdue.then_some(invoice.days_overdue);
                                        rsx! {
                                            TableRow { key: "{key}", class: "group",
                                                TableCell {
                                                    Link {
                                                        to: Route::InvoiceDetail { id: id.clone() },
                                                        class: "font-medium text-accent hover:opacity-90",
                                                        "{number}"
                                                    }
                                                }
                                                TableCell { class: "font-medium", "{balance}" }
                                                TableCell {
                                                    // The same pair the invoices list renders
                                                    // (`InvoiceRow`): the lifecycle status, plus
                                                    // the derived overdue badge beside it rather
                                                    // than replacing it, because "sent and three
                                                    // weeks late" is two facts and collapsing
                                                    // them loses the one the page is for.
                                                    div { class: "flex flex-wrap items-center gap-1",
                                                        Badge { variant, "{label}" }
                                                        if let Some(days) = overdue_days {
                                                            Badge {
                                                                variant: BadgeVariant::Orange,
                                                                "{overdue_label(days)}"
                                                            }
                                                        }
                                                    }
                                                }
                                                TableCell { class: "w-10",
                                                    RowActions {
                                                        on_edit: move |_| { navigator.push(Route::InvoiceDetail { id: edit_id.clone() }); },
                                                        delete_path,
                                                        delete_label: "invoice".to_string(),
                                                        on_deleted: move |_| { invoices_resource.restart(); },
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
    }
}

#[component]
fn CompanyAssetsCard(
    company_id: String,
    mut assets_resource: Resource<Option<Paginated<AssetSummary>>>,
    asset_types_resource: Resource<Vec<crate::hooks::AssetTypeRow>>,
) -> Element {
    let snap = assets_resource.read_unchecked();
    let count = match &*snap {
        Some(Some(page)) => Some(page.meta.total),
        _ => None,
    };
    let navigator = use_navigator();
    let view_all_href = format!("/assets?company_id={}", urlencoding_minimal(&company_id));
    // "New Asset" CTA pre-fills this company on the create form.
    let new_asset_href = format!(
        "/assets/new?company_id={}",
        urlencoding_minimal(&company_id)
    );
    let types_snap = asset_types_resource
        .read_unchecked()
        .clone()
        .unwrap_or_default();
    // Build an id -> type-name lookup from the (best-effort) shared type list.
    let type_name = |id: &Option<uuid::Uuid>| -> String {
        match id {
            Some(tid) => types_snap
                .iter()
                .find(|t| &t.id == tid)
                .map(|t| t.name.clone())
                .unwrap_or_default(),
            None => String::new(),
        }
    };
    // ReadOnly staff: hide "New Asset"; keep View All.
    let can_write = crate::hooks::use_auth().read().can_write();
    rsx! {
        CollapsibleCard {
            title: "Assets",
            count,
            actions: rsx! {
                if can_write {
                    Link {
                        to: new_asset_href.clone(),
                        class: "text-sm text-accent hover:opacity-90",
                        "New Asset"
                    }
                }
                Link {
                    to: view_all_href.clone(),
                    class: "text-sm text-accent hover:opacity-90",
                    "View All"
                }
            },
            padding: false,
            Table {
                TableHead {
                    TableRow {
                        TableHeader { "Asset" }
                        TableHeader { "Type" }
                        TableHeader { "Status" }
                        TableHeader { span { class: "sr-only", "Actions" } }
                    }
                }
                match &*snap {
                    None => rsx! { TableLoading { columns: 4, rows: 3 } },
                    Some(None) => rsx! { TableEmpty { columns: 4, message: "Could not load assets.".to_string() } },
                    Some(Some(page)) if page.data.is_empty() => rsx! {
                        TableEmpty { columns: 4, message: "No assets for this company yet.".to_string() }
                    },
                    Some(Some(page)) => {
                        let rows: Vec<_> = page.data.iter().take(3).cloned().collect();
                        rsx! {
                            TableBody {
                                for asset in rows.into_iter() {
                                    {
                                        let id = asset.id.to_string();
                                        let key = id.clone();
                                        let edit_id = id.clone();
                                        let delete_path = format!("/assets/{id}");
                                        let name = asset.name.clone();
                                        let tname = type_name(&asset.asset_type_id);
                                        let (variant, label) = asset_status_badge(&asset.status);
                                        rsx! {
                                            TableRow { key: "{key}", class: "group",
                                                TableCell {
                                                    Link {
                                                        to: Route::AssetDetail { id: id.clone() },
                                                        class: "font-medium text-accent hover:opacity-90",
                                                        "{name}"
                                                    }
                                                }
                                                TableCell { class: "text-muted", "{tname}" }
                                                TableCell { Badge { variant, "{label}" } }
                                                TableCell { class: "w-10",
                                                    RowActions {
                                                        on_edit: move |_| { navigator.push(Route::AssetDetail { id: edit_id.clone() }); },
                                                        delete_path,
                                                        delete_label: "asset".to_string(),
                                                        on_deleted: move |_| { assets_resource.restart(); },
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
    }
}

/// (mokosh-branding prompt 003): per-Company branding
/// editor rendered as a card on the Company detail page. Loads the
/// tenant defaults so the shared `BrandingEditor` can render the
/// "Inherits from MSP default: X" hints per field. Save PUTs the
/// Company with a JSONB-merge branding patch; existing tenant-level
/// mutation gates apply (staff `role.is_admin()` on the server).
#[component]
fn CompanyBrandingCard(
    company_id: String,
    current: crate::hooks::branding::CompanyBranding,
    tenant_defaults_resource: Resource<Option<crate::hooks::branding::TenantBranding>>,
    mut company_resource: Resource<Option<CompanyDetail>>,
) -> Element {
    use crate::hooks::branding::CompanyBranding;
    let can_mutate = crate::hooks::use_can_mutate();
    // ReadOnly staff: show the current branding but keep the editor's save disabled.
    let can_write = crate::hooks::use_auth().read().can_write();
    let mut saving = use_signal(|| false);
    let mut error: Signal<String> = use_signal(String::new);
    let tenant_snap = tenant_defaults_resource.read_unchecked();
    let tenant_defaults = tenant_snap.clone().flatten().unwrap_or_default();
    let id = company_id.clone();
    // SPEC-7.6.6: ignore a second submit while one is still in flight.
    let on_save = move |block: CompanyBranding| {
        if saving() {
            return;
        }
        saving.set(true);
        error.set(String::new());
        let id = id.clone();
        spawn(async move {
            let patch = UpdateCompanyBody {
                branding: Some(block),
                ..UpdateCompanyBody::default()
            };
            match crate::hooks::fetch::api::put_authed_typed::<serde_json::Value, _>(
                &format!("/contacts/companies/{id}"),
                &patch,
            )
            .await
            {
                Ok(_) => {
                    // shared toast infra.
                    crate::hooks::toast::push_toast(
                        crate::components::AlertType::Success,
                        "Branding saved.".to_string(),
                    );
                    company_resource.restart();
                }
                Err(e) => {
                    error.set(format!("Save failed: {e}"));
                }
            }
            saving.set(false);
        });
    };
    let id_for_asset = company_id.clone();
    rsx! {
        div { class: "space-y-3",
            crate::components::BrandingEditor {
                current,
                tenant_defaults,
                plane: crate::components::BrandingPlane::Staff { company_id: id_for_asset },
                disabled: !can_mutate || saving() || !can_write,
                on_save,
                on_asset_saved: move |_| {
                    company_resource.restart();
                    crate::hooks::toast::push_toast(
                        crate::components::AlertType::Success,
                        "Asset saved.".to_string(),
                    );
                },
            }
            if !error().is_empty() {
                p { role: "alert", class: "text-sm text-red-600 dark:text-red-400", "{error}" }
            }
        }
    }
}

/// Contact list page
// SPEC-7.1.5: same filtered-vs-empty distinction as CompanyListPage (SPEC-7.1.1).
#[component]
pub fn ContactListPage() -> Element {
    let mut search = use_signal(String::new);
    let mut contact_type_filter = use_signal(String::new);
    let mut portal_filter = use_signal(String::new);
    // where the contact came from (the `origin` field).
    let mut origin_filter = use_signal(String::new);
    let mut sort = use_signal(|| None::<(ContactSortKey, SortDirection)>);
    let mut page = use_signal(|| 1usize);

    let type_options = vec![
        SelectOption::new("", "All Types"),
        SelectOption::new("primary", "Primary"),
        SelectOption::new("technical", "Technical"),
        SelectOption::new("billing", "Billing"),
        SelectOption::new("other", "Other"),
    ];
    let portal_options = vec![
        SelectOption::new("", "All Contacts"),
        SelectOption::new("true", "Portal users only"),
        SelectOption::new("false", "Non-portal only"),
    ];
    let origin_options = vec![
        SelectOption::new("", "Any source"),
        SelectOption::new("google", "Imported from Google"),
        // an uploaded.vcf file.
        SelectOption::new("vcard", "Imported from a vCard file"),
        SelectOption::new("manual", "Entered in Mokosh"),
    ];

    let search_text = search.read().trim().to_string();
    let type_text = contact_type_filter.read().clone();
    let portal_text = portal_filter.read().clone();
    let origin_text = origin_filter.read().clone();
    let current_page = (*page.read()).max(1);
    let sort_snapshot = *sort.read();

    // read page/filters/sort INSIDE the resource closure so the
    // resource subscribes to them and re-fetches when they change. Values
    // captured by value never re-trigger a Dioxus resource, which is why
    // paging only moved the footer label and never loaded the next page.
    // debounce the search dependency so a burst of keystrokes
    // fires one full-page refetch per pause in typing rather than one per
    // keystroke.
    // SPEC-7.6.3: 300ms debounce; search/filter changes reset page to 1.
    let search_debounced = crate::hooks::use_debounced_signal(search, 300);
    let contacts_resource = use_resource(move || {
        let q = search_debounced.read().trim().to_string();
        let contact_type = contact_type_filter.read().clone();
        let portal = portal_filter.read().clone();
        let origin = origin_filter.read().clone();
        let sort = contact_sort_query(*sort.read());
        let current_page = (*page.read()).max(1);
        async move {
            let _gen = crate::hooks::fetch::active_tenant_generation();
            // Re-fetch on any contact or company mutation (company
            // rename flows through to the denormalized company_name
            // column on each row).
            let _gen_c = crate::hooks::fetch::active_contacts_generation();
            let _gen_co = crate::hooks::fetch::active_companies_generation();
            // subscribe to reachability so the list auto-refetches
            // the instant the server comes back (paired with the recovery poll).
            let _reachable = crate::hooks::use_server_reachable();
            let token = crate::hooks::fetch::api::current_access_token()?;
            // SPEC-7.7.2: contact pages' endpoint set, listed in full at
            // the spec id, not repeated at every call site below.
            let mut path = format!("/contacts/contacts?page={current_page}&per_page={PER_PAGE}");
            // scope to one company when a context card's "View All"
            // passes `?company_id=<uuid>`.
            if let Some(company_id) = crate::utils::url::current_query_param("company_id") {
                path.push_str(&format!("&company_id={}", urlencoding_minimal(&company_id)));
            }
            if !q.is_empty() {
                path.push_str(&format!("&q={}", urlencoding_minimal(&q)));
            }
            if !contact_type.is_empty() {
                path.push_str(&format!(
                    "&contact_type={}",
                    urlencoding_minimal(&contact_type)
                ));
            }
            if !portal.is_empty() {
                path.push_str(&format!("&is_portal_user={portal}"));
            }
            if !origin.is_empty() {
                path.push_str(&format!("&origin={}", urlencoding_minimal(&origin)));
            }
            if let Some((field, dir)) = sort {
                path.push_str(&format!("&sort={field}&sort_dir={dir}"));
            }
            crate::hooks::fetch::api::get_with_auth::<PaginatedContacts>(&path, &token)
                .await
                .inspect_err(|e| tracing::error!("contact list load failed: {e}"))
                .ok()
        }
    });

    let resource_snapshot = contacts_resource.read_unchecked();
    let is_loading = resource_snapshot.is_none();
    let fetch_failed = matches!(*resource_snapshot, Some(None));
    let (page_rows, total): (Vec<RemoteContact>, u64) = match &*resource_snapshot {
        Some(Some(resp)) => (resp.data.clone(), resp.meta.total),
        _ => (Vec::new(), 0),
    };
    let has_filters = !search_text.is_empty()
        || !type_text.is_empty()
        || !portal_text.is_empty()
        || !origin_text.is_empty();

    use_page_title("Contacts");

    // `contacts_resource` is this page's primary resource. It stays
    // a hand-rolled `use_resource` (rather than `use_remote_resource`) because
    // the page needs the loading / failed / `meta.total` distinction from the
    // `Option<PaginatedContacts>` envelope (which is not `Default`). A failed
    // load while the server is flagged down is an outage, not an empty list:
    // render the honest unavailable state instead of an empty contacts table.
    // A 4xx while still reachable keeps the inline banner below. There are no
    // write controls on this page (New = nav, Clear filters = filter reset).
    let reachable = crate::hooks::use_server_reachable();
    // ReadOnly staff see list + filters but not the New Contact / import-review affordances.
    let can_write = crate::hooks::use_auth().read().can_write();
    if fetch_failed && !reachable {
        return rsx! {
            crate::components::ContentUnavailable { title: "Contacts".to_string() }
        };
    }

    rsx! {
        PageHeader {
            title: "Contacts",
            subtitle: "Manage customer contacts",
            actions: rsx! {
                if can_write {
                    // shown only while Google contacts wait for review.
                    div { class: "flex flex-wrap items-center gap-3",
                        crate::pages::contact_sync_review::ImportReviewLink {}
                        LinkButton {
                            to: Route::ContactNew {},
                                variant: ButtonVariant::Primary,
                                PlusIcon { size: IconSize::Small, class: "mr-2".to_string() }
                                "New Contact"
                            }
                    }
                }
            },
        }

        // scope indicator.
        crate::components::ContextFilterBanner {
            scope: crate::components::ContextFilterScope::Contacts,
        }

        // de-boxed. Search + type controls sit directly on the
        // page; the surrounding Card was much larger than the controls it held.
        div { class: "mb-6",
            div { class: "flex flex-col sm:flex-row gap-4",
                div { class: "flex-1",
                    SearchInput {
                        value: search.read().clone(),
                        placeholder: "Search contacts…",
                        oninput: move |e: FormEvent| {
                            search.set(e.value());
                            page.set(1);
                        },
                    }
                }
                Select {
                    name: "contact_type",
                    options: type_options,
                    value: contact_type_filter.read().clone(),
                    onchange: move |e: FormEvent| {
                        contact_type_filter.set(e.value());
                        page.set(1);
                    },
                }
                Select {
                    name: "portal",
                    options: portal_options,
                    value: portal_filter.read().clone(),
                    onchange: move |e: FormEvent| {
                        portal_filter.set(e.value());
                        page.set(1);
                    },
                }
                Select {
                    name: "origin",
                    options: origin_options,
                    value: origin_filter.read().clone(),
                    onchange: move |e: FormEvent| {
                        origin_filter.set(e.value());
                        page.set(1);
                    },
                }
            }
        }

        if fetch_failed {
            ErrorBanner { class: "mb-3", "Could not load contacts. Refresh the page to retry." }
        }

        // Contacts table
        DataTable {
            loading: is_loading,
            total_items: total as usize,
            current_page,
            per_page: PER_PAGE,
            columns: 5,
            onpagechange: move |p| page.set(p),
            Table {
                striped: true,
                TableHead {
                    TableRow {
                        TableHeader {
                            sortable: true,
                            sort_direction: sort_dir_for(&sort_snapshot, ContactSortKey::Name),
                            onsort: move |_| toggle_sort(&mut sort, ContactSortKey::Name, &mut page),
                            "Name"
                        }
                        TableHeader { "Company" }
                        TableHeader { "Email" }
                        TableHeader { "Phone" }
                        TableHeader { "Role" }
                    }
                }
                if is_loading {
                    TableLoading { columns: 5, rows: 5 }
                } else if page_rows.is_empty() {
                    if has_filters {
                        // "Clear filters" affordance on the
                        // contacts list mirrors the companies list.
                        TableEmpty {
                            columns: 5,
                            title: "No contacts match your filters".to_string(),
                            description: "Adjust the filters above, or clear them to see every contact again.".to_string(),
                            actions: rsx! {
                                Button {
                                    variant: ButtonVariant::Secondary,
                                    onclick: move |_| {
                                        search.set(String::new());
                                        contact_type_filter.set(String::new());
                                        portal_filter.set(String::new());
                                        origin_filter.set(String::new());
                                    },
                                    "Clear filters"
                                }
                            },
                        }
                    } else {
                        TableEmpty {
                            columns: 5,
                            title: "No contacts yet".to_string(),
                            description: "Add your first contact to a company.".to_string(),
                            actions: rsx! {
                                if can_write {
                                    LinkButton {
                                        to: Route::ContactNew {},
                                            variant: ButtonVariant::Primary,
                                            PlusIcon { size: IconSize::Small, class: "mr-2".to_string() }
                                            "New Contact"
                                        }
                                }
                            },
                        }
                    }
                } else {
                    TableBody {
                        for contact in page_rows.iter().cloned() {
                            // the Company cell shows the primary
                            // link plus a "+N" for the rest, and the Phone cell
                            // the primary number with its type. Both fall back
                            // to the `company_id` / `phone` mirrors, which is
                            // also the freeform-company case (no link at all).
                            {
                                let primary_company = primary_entry(&contact.companies, |c| c.is_primary);
                                let company = primary_company
                                    .and_then(|c| c.company_name.clone())
                                    .or_else(|| contact.company_name.clone())
                                    .unwrap_or_default();
                                let company_id = primary_company
                                    .and_then(|c| c.company_id)
                                    .or(contact.company_id)
                                    .map(|id| id.to_string())
                                    .unwrap_or_default();
                                rsx! {
                                    ContactRow {
                                        key: "{contact.id}",
                                        id: contact.id.to_string(),
                                        name: format!("{} {}", contact.first_name, contact.last_name).trim().to_string(),
                                        company,
                                        company_id,
                                        company_extra: extra_company_suffix(contact.companies.len()),
                                        email: contact.email.clone().unwrap_or_default(),
                                        phone: primary_phone_label(
                                            &contact.phones,
                                            contact.phone.as_deref().unwrap_or_default(),
                                        ),
                                        role: humanize_contact_type(
                                            contact.contact_type.as_deref().unwrap_or_default(),
                                        ),
                                        origin: contact.imported_from.clone(),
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

#[derive(Props, Clone, PartialEq)]
struct ContactRowProps {
    id: String,
    name: String,
    company: String,
    company_id: String,
    /// "+N" for the company links beyond the one shown; empty when
    /// the contact links at most one.
    company_extra: String,
    email: String,
    /// the primary number already rendered with its type and
    /// separators, because the cell shows one of a list rather than a field.
    phone: String,
    role: String,
    /// the provenance badge after the name.
    #[props(default)]
    origin: Option<crate::pages::contact_provenance::ImportedFrom>,
}

#[component]
fn ContactRow(props: ContactRowProps) -> Element {
    let navigator = use_navigator();
    let id = props.id.clone();

    rsx! {
        TableRow {
            clickable: true,
            onclick: move |_| { navigator.push(Route::ContactDetail { id: id.clone() }); },
            TableCell {
                Link {
                    to: Route::ContactDetail { id: props.id.clone() },
                    class: "font-medium text-accent hover:opacity-90",
                    "{props.name}"
                }
                crate::pages::contact_provenance::ProvenanceBadge { origin: props.origin.clone() }
            }
            TableCell {
                // a freeform-only contact carries an empty company_id;
                // render its company name as plain text (no CompanyDetail link).
                if !props.company_id.is_empty() {
                    Link {
                        to: Route::CompanyDetail { id: props.company_id.clone() },
                        class: "text-muted hover:text-accent",
                        "{props.company}"
                    }
                } else {
                    span { class: "text-muted", "{props.company}" }
                    // say the name is a typed string, not a company
                    // record. Link colour alone was the only signal before.
                    if !props.company.is_empty() {
                        span { class: "text-subtle ml-1", "(typed)" }
                    }
                }
                // the contact links more companies than the one
                // shown; the detail page lists them all.
                if !props.company_extra.is_empty() {
                    span { class: "text-subtle ml-1", "{props.company_extra}" }
                }
            }
            TableCell { "{props.email}" }
            // the primary number with its type, already formatted
            // by `primary_phone_label` (which keeps the separators).
            TableCell { "{props.phone}" }
            TableCell { "{props.role}" }
        }
    }
}

/// New contact page. When linked with `?company_id=<uuid>` (the
/// "Add Contact" button on the company detail page does this) the
/// CompanyPicker pre-fills with that company and the user only has
/// to fill in the contact's own fields.
// SPEC-7.1.6: renders ContactForm in Create mode with the resolved prefill.
#[component]
pub fn ContactNewPage() -> Element {
    // N/A for a ContentUnavailable state - this page fetches no
    // primary entity (it is a blank create form; the company prefill below is
    // read from the URL, not the server). The one write control (the Create
    // submit) is disabled while the server is down inside `ContactForm`, which
    // owns the button and is shared with the edit page.
    // Resolve the prefill from window.location.search. We could
    // route through Dioxus' Route enum but that would require turning
    // the query into a typed param and refactoring every
    // `Route::ContactNew {}` link site; for a single optional prefill
    // a one-shot web-sys read keeps the change local.
    let prefill = use_signal(read_company_prefill_from_url);
    let prefill = prefill.read().clone();

    // the prefill seeds the first row of the company list rather
    // than a single company field.
    let initial = ContactFormValues {
        companies: company_rows_from_remote(
            &[],
            uuid::Uuid::parse_str(&prefill.id).ok(),
            Some(&prefill.name),
        ),
        contact_type: "other".to_string(),
        ..ContactFormValues::default()
    };

    // when prefilled from a company, the breadcrumb points back
    // to that company so "Create a new contact" leaves a way back.
    let crumbs = if prefill.id.is_empty() {
        vec![
            crate::components::BreadcrumbItem {
                label: "Contacts".to_string(),
                route: Some(Route::ContactList {}),
            },
            crate::components::BreadcrumbItem {
                label: "New Contact".to_string(),
                route: None,
            },
        ]
    } else {
        vec![
            crate::components::BreadcrumbItem {
                label: "Companies".to_string(),
                route: Some(Route::CompanyList {}),
            },
            crate::components::BreadcrumbItem {
                label: prefill.name.clone(),
                route: Some(Route::CompanyDetail {
                    id: prefill.id.clone(),
                }),
            },
            crate::components::BreadcrumbItem {
                label: "New Contact".to_string(),
                route: None,
            },
        ]
    };

    use_page_title("New Contact");

    rsx! {
        PageHeader {
            title: "New Contact",
            subtitle: "Add a new contact",
            breadcrumbs: rsx! {
                crate::components::Breadcrumbs { items: crumbs }
            },
        }
        ContactForm {
            initial,
            mode: ContactFormMode::Create,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
struct CompanyPrefill {
    id: String,
    name: String,
}

// SPEC-7.1.6/SPEC-7.3.2: tries the stash, then the live URL query, then the
// OIDC-captured initial query, in that order, falling back to no prefill.
fn read_company_prefill_from_url() -> CompanyPrefill {
    #[cfg(feature = "app")]
    {
        // sessionStorage handoff from a client-side navigation
        // (the company page's "+ New Contact" button, see
        // `stash_contact_new_prefill`). Read once and clear, so a later
        // unrelated visit to `/contacts/new` does not see it.
        if let Some(prefill) = take_stashed_contact_new_prefill() {
            return prefill;
        }
        // off the router, so the desktop reads the same
        // prefill the link carried.
        if let Some(search) = crate::platform::location::current_query() {
            let prefill = company_prefill_from(&search);
            if !prefill.id.is_empty() {
                return prefill;
            }
        }
        // on the web the live location can already be empty. The
        // Dioxus 0.7 router calls `history.replaceState()` on mount for routes
        // whose `#[route(...)]` pattern declares no query params
        // (`Route::ContactNew` is `#[route("/contacts/new")]`), which erases
        // `?company_id=X&company_name=Y` before this component renders. The
        // OIDC flow captures `window.location.search` once in `main()` for the
        // same reason (see `flow::snapshot_initial_search`); reuse that
        // snapshot so the prefill survives the strip.
        let prefill = company_prefill_from(&crate::modules::oidc::initial_search());
        if !prefill.id.is_empty() {
            return prefill;
        }
    }
    CompanyPrefill::default()
}

/// sessionStorage key the company page writes into ahead of a client-side
/// push to `Route::ContactNew`, and that `read_company_prefill_from_url`
/// reads and clears once on mount. One key, one value: the last one written
/// is what the next visit reads.
const CONTACT_NEW_PREFILL_KEY: &str = "mokosh:contact-new-prefill";

/// Write the company prefill into `sessionStorage` so the next
/// `/contacts/new` mount reads it. Best-effort: a browser with sessionStorage
/// disabled logs at `warn` and the destination falls back to the URL / OIDC
/// snapshot readers below, which is the earlier shape.
// SPEC-7.3.2: written before navigation so a stripped query string on
// mount still carries the prefill.
#[cfg_attr(not(feature = "app"), allow(dead_code))]
fn stash_contact_new_prefill(id: &str, name: &str) {
    let prefill = CompanyPrefill {
        id: id.to_string(),
        name: name.to_string(),
    };
    let encoded = match serde_json::to_string(&prefill) {
        Ok(s) => s,
        Err(e) => {
            tracing::warn!("could not encode contact-new prefill: {e}");
            return;
        }
    };
    match crate::platform::store::session() {
        Ok(store) => {
            if let Err(e) = store.set_item(CONTACT_NEW_PREFILL_KEY, &encoded) {
                tracing::warn!("could not stash contact-new prefill: {e}");
            }
        }
        Err(e) => tracing::warn!("sessionStorage unavailable, contact-new prefill dropped: {e}"),
    }
}

/// Read and clear the stashed prefill. `None` means "nothing waiting" (the
/// common case for a direct visit to `/contacts/new`); a clear failure is
/// logged and treated as "nothing to hand back" so the caller falls through
/// to the URL / OIDC snapshot readers.
// SPEC-7.9.4: removed from session storage the first time it is read,
// regardless of whether the stored value turns out to be valid.
#[cfg_attr(not(feature = "app"), allow(dead_code))]
fn take_stashed_contact_new_prefill() -> Option<CompanyPrefill> {
    let store = crate::platform::store::session().ok()?;
    let raw = match store.get_item(CONTACT_NEW_PREFILL_KEY) {
        Ok(v) => v?,
        Err(e) => {
            tracing::warn!("could not read stashed contact-new prefill: {e}");
            return None;
        }
    };
    if let Err(e) = store.remove_item(CONTACT_NEW_PREFILL_KEY) {
        tracing::warn!("could not clear stashed contact-new prefill: {e}");
    }
    match serde_json::from_str::<CompanyPrefill>(&raw) {
        Ok(p) if !p.id.is_empty() && uuid::Uuid::parse_str(&p.id).is_ok() => Some(p),
        Ok(_) => None,
        Err(e) => {
            tracing::warn!("stashed contact-new prefill is not valid JSON: {e}");
            None
        }
    }
}

/// Pure core of [`read_company_prefill_from_url`], so the rule is testable
/// without a location.
#[cfg_attr(not(feature = "app"), allow(dead_code))]
fn company_prefill_from(search: &str) -> CompanyPrefill {
    let params = crate::utils::url::QueryString::parse(search);
    let id = params.get("company_id").unwrap_or_default();
    let name = params.get("company_name").unwrap_or_default();
    if uuid::Uuid::parse_str(&id).is_ok() {
        return CompanyPrefill { id, name };
    }
    CompanyPrefill::default()
}

#[derive(Props, Clone, PartialEq)]
pub struct ContactEditPageProps {
    pub id: String,
}

// SPEC-7.1.6: renders the shared ContactForm in Edit mode.
#[component]
pub fn ContactEditPage(props: ContactEditPageProps) -> Element {
    let id_for_resource = props.id.clone();
    let id_for_form = props.id.clone();
    let detail = use_resource(move || {
        let id = id_for_resource.clone();
        async move {
            let _gen = crate::hooks::fetch::active_tenant_generation();
            // subscribe to reachability so the edited entity
            // auto-refetches once the server comes back.
            let _reachable = crate::hooks::use_server_reachable();
            crate::hooks::fetch::api::get_authed::<ContactEditPayload>(&format!(
                "/contacts/contacts/{id}"
            ))
            .await
            .inspect_err(|e| tracing::error!("contact edit load failed for {id}: {e}"))
            .ok()
        }
    });
    let snap = detail.read_unchecked();
    use_page_title("Edit Contact");
    // the fetched contact is this edit page's primary resource. A
    // failed load while the server is flagged down is an outage, not a missing
    // record - render the honest unavailable state instead of "Could not load
    // contact" (kept below for a 4xx while still reachable). The Save submit is
    // gated by `can_mutate` inside `ContactForm`.
    let fetch_failed = matches!(*snap, Some(None));
    let reachable = crate::hooks::use_server_reachable();
    if fetch_failed && !reachable {
        return rsx! {
            crate::components::ContentUnavailable { title: "Edit Contact".to_string() }
        };
    }
    // the trail this screen never had. Edit Contact was reachable from
    // the detail page and offered no way back up: the only exit was scrolling to
    // the bottom of the form and pressing Cancel, which reads as "discard" rather
    // than "go back". The record's own name appears once it loads; until then the
    // middle crumb says "Contact" so the trail is the same shape from the first
    // paint and does not reflow under the reader.
    let record_label = match &*snap {
        Some(Some(payload)) => {
            // The same composition the list, the detail journal and the company
            // card already use inline; not a new helper, because a fifth
            // spelling of one rule is worse than four.
            let name = format!("{} {}", payload.first_name, payload.last_name)
                .trim()
                .to_string();
            if name.is_empty() {
                "Contact".to_string()
            } else {
                name
            }
        }
        _ => "Contact".to_string(),
    };
    let crumbs = vec![
        crate::components::BreadcrumbItem {
            label: "Contacts".to_string(),
            route: Some(Route::ContactList {}),
        },
        crate::components::BreadcrumbItem {
            label: record_label,
            route: Some(Route::ContactDetail {
                id: props.id.clone(),
            }),
        },
        crate::components::BreadcrumbItem {
            label: "Edit".to_string(),
            route: None,
        },
    ];
    rsx! {
        PageHeader {
            title: "Edit Contact",
            breadcrumbs: rsx! {
                crate::components::Breadcrumbs { items: crumbs }
            },
        }
        match &*snap {
            None => rsx! {
                crate::components::DetailSkeleton {}
            },
            Some(None) => rsx! {
                Card {
                    div { class: "py-8 text-center",
                        ErrorBanner { class: "mb-3", "Could not load contact." }
                        Link {
                            to: Route::ContactList {},
                            class: "text-sm text-accent hover:opacity-90",
                            "Back to contacts"
                        }
                    }
                }
            },
            Some(Some(payload)) => {
                // the child lists round-trip; the freeform name is
                // seeded only when the contact links no company, which is the
                // one case it can be set in (a link plus a freeform name is a
                // 422 on the server).
                let companies = company_rows_from_remote(
                    &payload.companies,
                    payload.company_id,
                    payload.company_name.as_deref(),
                );
                let initial = ContactFormValues {
                    first_name: payload.first_name.clone(),
                    last_name: payload.last_name.clone(),
                    email: payload.email.clone().unwrap_or_default(),
                    title: payload.title.clone().unwrap_or_default(),
                    department: payload.department.clone().unwrap_or_default(),
                    contact_type: if payload.contact_type.is_empty() {
                        "other".to_string()
                    } else {
                        payload.contact_type.clone()
                    },
                    company_name: if companies.is_empty() {
                        payload.company_name.clone().unwrap_or_default()
                    } else {
                        String::new()
                    },
                    phones: phone_rows_from_remote(
                        &payload.phones,
                        payload.phone.as_deref(),
                        payload.mobile.as_deref(),
                    ),
                    companies,
                    notes: payload.notes.clone().unwrap_or_default(),
                };
                let id = id_for_form.clone();
                rsx! {
                    ContactForm {
                        initial,
                        mode: ContactFormMode::Edit { id },
                    }
                }
            },
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
struct ContactEditPayload {
    #[serde(default)]
    first_name: String,
    #[serde(default)]
    last_name: String,
    #[serde(default)]
    email: Option<String>,
    #[serde(default)]
    phone: Option<String>,
    #[serde(default)]
    mobile: Option<String>,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    department: Option<String>,
    #[serde(default)]
    contact_type: String,
    // the free-text note, held and rendered as Markdown.
    #[serde(default)]
    notes: Option<String>,
    // optional so a freeform-company contact (company_name only,
    // no FK) deserializes without a null/absent company_id panicking.
    #[serde(default)]
    company_id: Option<uuid::Uuid>,
    #[serde(default)]
    company_name: Option<String>,
    // `#[serde(default)]` so a earlier response still decodes
    // and the form falls back to the scalar mirrors above.
    #[serde(default)]
    phones: Vec<RemotePhone>,
    #[serde(default)]
    companies: Vec<RemoteCompanyLink>,
}

/// one editable row of the contact form's phone list. `error` is
/// the row's own inline slot, so one bad number never masks another's message
/// (see the repeating-child-row rules in `docs/form-conventions.md`).
#[derive(Clone, Debug, Default, PartialEq)]
struct PhoneRow {
    phone_type: String,
    number: String,
    extension: String,
    is_primary: bool,
    error: String,
}

/// one editable row of the contact form's company list. Always a
/// linked CRM company; the freeform typed name is the no-linked-company case
/// and lives in its own signal.
#[derive(Clone, Debug, Default, PartialEq)]
struct CompanyRow {
    company_id: String,
    company_name: String,
    title: String,
    is_primary: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
struct ContactFormValues {
    first_name: String,
    last_name: String,
    email: String,
    title: String,
    department: String,
    contact_type: String,
    /// the freeform typed company name, which is the
    /// no-linked-company case and so is only ever set while `companies` is
    /// empty.
    company_name: String,
    phones: Vec<PhoneRow>,
    companies: Vec<CompanyRow>,
    notes: String,
}

/// seed the form's phone rows from a loaded contact. The
/// list wins; a response that carries none (a server that predates it) falls
/// back to the `phone` / `mobile` mirrors so an edit does not silently drop
/// the numbers already on the record.
fn phone_rows_from_remote(
    phones: &[RemotePhone],
    phone: Option<&str>,
    mobile: Option<&str>,
) -> Vec<PhoneRow> {
    if !phones.is_empty() {
        return phones
            .iter()
            .map(|p| PhoneRow {
                phone_type: normalize_phone_type(&p.phone_type).as_str().to_string(),
                number: p.number.clone(),
                extension: p.extension.clone().unwrap_or_default(),
                is_primary: p.is_primary,
                error: String::new(),
            })
            .collect();
    }
    let mut rows = Vec::new();
    for (value, phone_type) in [(phone, "work"), (mobile, "mobile")] {
        let number = value.unwrap_or_default().trim();
        if !number.is_empty() {
            rows.push(PhoneRow {
                phone_type: phone_type.to_string(),
                number: number.to_string(),
                is_primary: rows.is_empty(),
                ..PhoneRow::default()
            });
        }
    }
    rows
}

/// seed the form's company rows from a loaded contact. As with
/// phones, the list wins and the single `company_id` mirror is the
/// fallback. A freeform-only contact has neither and stays on the typed-name
/// path.
fn company_rows_from_remote(
    companies: &[RemoteCompanyLink],
    company_id: Option<uuid::Uuid>,
    company_name: Option<&str>,
) -> Vec<CompanyRow> {
    if !companies.is_empty() {
        return companies
            .iter()
            .filter_map(|c| {
                Some(CompanyRow {
                    company_id: c.company_id?.to_string(),
                    company_name: c.company_name.clone().unwrap_or_default(),
                    title: c.title.clone().unwrap_or_default(),
                    is_primary: c.is_primary,
                })
            })
            .collect();
    }
    match company_id {
        Some(id) => vec![CompanyRow {
            company_id: id.to_string(),
            company_name: company_name.unwrap_or_default().to_string(),
            title: String::new(),
            is_primary: true,
        }],
        None => Vec::new(),
    }
}

/// validate every phone row and build the request's `phones`
/// array. Evaluates ALL rows before bailing and returns one message per row
/// (empty where the row passed), so no row's failure masks another's, per the
/// every-required-field rule in `docs/form-conventions.md`.
///
/// A row whose number is blank is dropped rather than rejected: an added row
/// the user left empty is not a number, and a contact with none is valid.
/// The surviving entries keep their form order, which is the `sort_order`
/// derives from the array index, and exactly one carries
/// `is_primary` - the flagged row, or the first when none is flagged.
/// The surviving entries plus the UI row index each one was built from.
/// `row_indexes[i]` is the UI row index that produced `entries[i]`, so a
/// server 422 on `phones[i]` can be routed back to the row the user sees.
#[derive(Debug, Default)]
struct ValidatedPhones {
    entries: Vec<ContactPhoneBody>,
    row_indexes: Vec<usize>,
}

fn validate_phone_rows(rows: &[PhoneRow]) -> Result<ValidatedPhones, Vec<String>> {
    let mut errors = vec![String::new(); rows.len()];
    let mut entries: Vec<ContactPhoneBody> = Vec::new();
    let mut row_indexes: Vec<usize> = Vec::new();
    let mut primary_at: Option<usize> = None;

    for (index, row) in rows.iter().enumerate() {
        // The message lands in this row's own slot, so "Number" is the whole
        // label the reader needs.
        match validate_phone_field(&row.number, "Number") {
            Err(message) => errors[index] = message,
            // Blank row: nothing to send.
            Ok(None) => {}
            Ok(Some(number)) => {
                if row.is_primary && primary_at.is_none() {
                    primary_at = Some(entries.len());
                }
                entries.push(ContactPhoneBody {
                    phone_type: normalize_phone_type(&row.phone_type),
                    number,
                    extension: optional_string(&row.extension),
                    is_primary: false,
                });
                row_indexes.push(index);
            }
        }
    }

    if errors.iter().any(|e| !e.is_empty()) {
        return Err(errors);
    }
    // Send the promotion explicitly instead of leaning on the server's
    // promote-the-first rule, so the saved primary is the one the form shows.
    if let Some(index) = primary_at.or(if entries.is_empty() { None } else { Some(0) }) {
        entries[index].is_primary = true;
    }
    Ok(ValidatedPhones {
        entries,
        row_indexes,
    })
}

/// build the request's `companies` array from the form's rows,
/// applying the same single-primary rule as [`validate_phone_rows`]. Rows carry
/// an already-picked company id, so the only thing left to check is that it
/// reads as the `Uuid` `ContactCompanyLinkInput` declares. The
/// picker cannot produce anything else, so a failure names the row for the
/// banner rather than getting a slot of its own.
fn company_link_entries(rows: &[CompanyRow]) -> Result<Vec<ContactCompanyLinkBody>, String> {
    let mut entries: Vec<ContactCompanyLinkBody> = Vec::new();
    let mut primary_at: Option<usize> = None;
    for row in rows {
        let company_id = uuid::Uuid::parse_str(row.company_id.trim()).map_err(|e| {
            tracing::warn!("linked company id {:?} is not a uuid: {e}", row.company_id);
            let label = if row.company_name.trim().is_empty() {
                "A linked company".to_string()
            } else {
                row.company_name.trim().to_string()
            };
            format!("{label} could not be read, so nothing was saved.")
        })?;
        if row.is_primary && primary_at.is_none() {
            primary_at = Some(entries.len());
        }
        entries.push(ContactCompanyLinkBody {
            company_id,
            title: optional_string(&row.title),
            is_primary: false,
        });
    }
    if let Some(index) = primary_at.or(if entries.is_empty() { None } else { Some(0) }) {
        entries[index].is_primary = true;
    }
    Ok(entries)
}

/// Decoded row of `GET /contacts/contacts?company_id=...`, just enough to
/// compare against a freshly typed name and email and to link to on "Use
/// existing".
#[derive(Clone, Debug, Deserialize)]
struct DuplicateCandidate {
    id: uuid::Uuid,
    #[serde(default)]
    full_name: String,
    #[serde(default)]
    first_name: String,
    #[serde(default)]
    last_name: String,
    #[serde(default)]
    email: Option<String>,
}

impl DuplicateCandidate {
    fn display_name(&self) -> String {
        let name = self.full_name.trim();
        if !name.is_empty() {
            return name.to_string();
        }
        format!("{} {}", self.first_name, self.last_name)
            .trim()
            .to_string()
    }

    /// Name and email folded together into one key, so a match requires
    /// both to agree (modulo case, punctuation and whitespace) rather than
    /// a same-named contact with a different email tripping the guard.
    fn duplicate_key(&self) -> String {
        format!(
            "{}|{}",
            self.display_name(),
            self.email.clone().unwrap_or_default()
        )
    }
}

#[derive(Clone, Debug, Deserialize)]
struct DuplicateCandidatePage {
    data: Vec<DuplicateCandidate>,
}

/// Looks for an existing contact of `company_id` whose name and email match
/// `body`'s, modulo case, punctuation and whitespace (the same fold
/// `find_match_in_rows` uses), so the New Contact form can offer "Use
/// existing" before POSTing a duplicate (the live P0-6 bug: same first /
/// last / email as an existing contact of the picked company saved a second
/// one with no warning). Only the first page the server already returns for
/// this company is checked, the same page a picker search would show.
#[cfg(feature = "app")]
async fn find_existing_contact(
    company_id: uuid::Uuid,
    body: &ContactFormBody,
) -> Result<Option<(String, String)>, String> {
    let path = format!("/contacts/contacts?company_id={company_id}&per_page=20");
    let page = crate::hooks::fetch::api::get_authed::<DuplicateCandidatePage>(&path).await?;
    let query_key = format!(
        "{} {}|{}",
        body.first_name,
        body.last_name,
        body.email.clone().unwrap_or_default()
    );
    let keys: Vec<String> = page
        .data
        .iter()
        .map(DuplicateCandidate::duplicate_key)
        .collect();
    Ok(
        crate::hooks::find_match_in_rows(&query_key, &keys, |k| k.as_str()).map(|index| {
            (
                page.data[index].id.to_string(),
                page.data[index].display_name(),
            )
        }),
    )
}

/// Fetches the single contact `existing_contact_id` named on a
/// `DUPLICATE_CONTACT` 409, so the "Use existing" prompt can be populated
/// straight from the id the server already resolved, with no dependency on
/// that contact being inside any page the company's contact list returns.
/// Decodes into [`DuplicateCandidate`] (the same shape `find_existing_contact`
/// already uses for this resource) rather than the full [`RemoteContact`]:
/// only `(id, display name)` is needed here.
#[cfg(feature = "app")]
async fn fetch_duplicate_contact(id: uuid::Uuid) -> Result<(String, String), String> {
    let path = format!("/contacts/contacts/{id}");
    let found = crate::hooks::fetch::api::get_authed::<DuplicateCandidate>(&path).await?;
    Ok((found.id.to_string(), found.display_name()))
}

/// marks a company name that is a typed string rather than a
/// `companies` row, so link colour is not the only signal.
///
/// took the path that CREATES one of these off the contact form, so
/// this note now only ever describes a name saved by an earlier release. Both
/// places that render it sit beside the one click that turns the name into a
/// real company.
const FREEFORM_COMPANY_NOTE: &str = "Typed name - not a company record.";

/// what the one company control on the contact form does, said
/// once under the box. Search, pick a match, or create the company you typed:
/// three outcomes of one interaction rather than three controls.
const COMPANY_SEARCH_HELP: &str =
    "Search for the company. Pick a match to link it, or create it under the name you typed.";

#[derive(Clone, Debug, PartialEq)]
enum ContactFormMode {
    Create,
    Edit { id: String },
}

#[derive(Props, Clone, PartialEq)]
struct ContactFormProps {
    initial: ContactFormValues,
    mode: ContactFormMode,
}

/// The signals [`submit_contact_mutation`] writes into on success, on a
/// mapped 422 field error, or into the duplicate-save prompt on a 409.
#[cfg(feature = "app")]
#[derive(Clone, Copy)]
struct ContactSubmitSignals {
    phones: Signal<Vec<PhoneRow>>,
    first_name_err: Signal<String>,
    last_name_err: Signal<String>,
    email_err: Signal<String>,
    error: Signal<String>,
    duplicate_match: Signal<Option<(String, String)>>,
    pending_create: Signal<Option<(ContactFormBody, Vec<usize>)>>,
}

/// Sends the create/update request and routes the outcome: a success
/// toast and navigation, server-side field errors onto their inline slots,
/// or (Create only) a 409 landing on the same "Use existing" prompt as the
/// client-side check instead of a raw banner. The 409 body's
/// `existing_contact_id` (set on both the pre-check and the race-condition
/// fallback) is read directly and that one contact fetched by id;
/// `find_existing_contact`'s page-capped re-query only runs as a fallback
/// for a 409 that, for some reason, did not carry the field.
#[cfg(feature = "app")]
async fn submit_contact_mutation(
    body: ContactFormBody,
    mode: ContactFormMode,
    navigator: dioxus::router::Navigator,
    phone_row_indexes: Vec<usize>,
    signals: ContactSubmitSignals,
    dup_company_id: Option<uuid::Uuid>,
) {
    let ContactSubmitSignals {
        mut phones,
        mut first_name_err,
        mut last_name_err,
        mut email_err,
        mut error,
        mut duplicate_match,
        mut pending_create,
    } = signals;
    #[derive(serde::Deserialize)]
    struct ContactId {
        id: uuid::Uuid,
    }
    let result = match &mode {
        ContactFormMode::Create => {
            crate::hooks::fetch::api::post_authed_typed::<ContactId, _>("/contacts/contacts", &body)
                .await
                .map(|c| c.id.to_string())
        }
        ContactFormMode::Edit { id } => {
            let path = format!("/contacts/contacts/{id}");
            crate::hooks::fetch::api::put_authed_typed::<ContactId, _>(&path, &body)
                .await
                .map(|_| id.clone())
        }
    };
    match result {
        Ok(id) => {
            // sibling contact views must repaint before navigation.
            crate::hooks::fetch::bump_contacts_generation();
            // confirming success toast.
            let msg = match mode {
                ContactFormMode::Create => "Contact created.",
                ContactFormMode::Edit { .. } => "Contact saved.",
            };
            crate::hooks::toast::push_toast(crate::components::AlertType::Success, msg);
            navigator.push(Route::ContactDetail { id });
        }
        Err(err) => {
            if matches!(mode, ContactFormMode::Create) && err.status_code() == Some(409) {
                if let Some(existing_id) = err.existing_contact_id() {
                    if let Ok(found) = fetch_duplicate_contact(existing_id).await {
                        duplicate_match.set(Some(found));
                        pending_create.set(Some((body, phone_row_indexes)));
                        return;
                    }
                } else if let Some(company_id) = dup_company_id {
                    if let Ok(Some(found)) = find_existing_contact(company_id, &body).await {
                        duplicate_match.set(Some(found));
                        pending_create.set(Some((body, phone_row_indexes)));
                        return;
                    }
                }
            }
            // map server-side field errors from the 422
            // `errors[]` envelope onto their inline fields so the cue
            // persists after a failed submit; unmatched fields or a
            // non-422 failure fall back to the top-of-form banner.
            // SPEC-7.5.3: a named 422 field routes inline; an
            // unmapped error routes to the top banner.
            let fields = err.field_errors();
            if fields.is_empty() {
                error.set(format!("Could not save contact: {}", err.user_message()));
            } else {
                let mut leftover = Vec::new();
                for fe in fields {
                    // names a bad entry
                    // `phones[i].number`, so translate the posted
                    // index through the submit-time map to the UI
                    // row that produced it and mark that row's own
                    // slot. Blank rows are dropped before send, so
                    // the posted index is not always the UI index.
                    if let Some(ui_index) = mapped_phone_row_index(&fe.field, &phone_row_indexes) {
                        let mut rows = phones.write();
                        if let Some(row) = rows.get_mut(ui_index) {
                            row.error = fe.message.clone();
                            continue;
                        }
                    }
                    match fe.field.as_str() {
                        "first_name" => first_name_err.set(fe.message.clone()),
                        "last_name" => last_name_err.set(fe.message.clone()),
                        "email" => email_err.set(fe.message.clone()),
                        _ => leftover.push(fe.message.clone()),
                    }
                }
                if !leftover.is_empty() {
                    error.set(format!("Could not save contact: {}", leftover.join("; ")));
                }
            }
        }
    }
}

#[component]
fn ContactForm(props: ContactFormProps) -> Element {
    let initial = props.initial.clone();
    let mode = props.mode.clone();
    let first_name = use_signal(|| initial.first_name.clone());
    let last_name = use_signal(|| initial.last_name.clone());
    let email = use_signal(|| initial.email.clone());
    let mut title = use_signal(|| initial.title.clone());
    let mut department = use_signal(|| initial.department.clone());
    let mut contact_type = use_signal(|| {
        if initial.contact_type.is_empty() {
            "other".to_string()
        } else {
            initial.contact_type.clone()
        }
    });
    // a typed company name saved by an earlier release, kept so
    // that editing any other field cannot silently drop it. The form offers
    // no way to enter a NEW one; what it offers is keeping or removing the
    // one already on the record, and the detail page's "Create this company"
    // is the way to turn it into a real row.
    let mut legacy_company_name = use_signal(|| {
        if initial.companies.is_empty() {
            initial.company_name.trim().to_string()
        } else {
            String::new()
        }
    });
    // single-shot "create contact + grant portal
    // access" checkbox. Only wired in Create mode (Edit uses the
    // dedicated ContactPortalCard toggle on the detail page, which the
    // server already mints a setup token from on the false->true
    // transition). When ticked, the POST body carries
    // `create_portal_access: true` and the server mints the setup token
    // and dispatches the auth.welcome email in the same transaction.
    let mut create_portal_access = use_signal(|| false);
    // the two child collections. Row order is the order the server
    // stores (it derives `sort_order` from the array index).
    let mut phones = use_signal(|| initial.phones.clone());
    let mut companies = use_signal(|| initial.companies.clone());
    let mut notes = use_signal(|| initial.notes.clone());
    // the inline note for picking a company already in the list.
    let mut company_add_note = use_signal(String::new);
    let mut is_submitting = use_signal(|| false);
    let mut error = use_signal(String::new);
    // Duplicate-save guard (Create only): the matched existing contact's
    // `(id, display name)`, shown as a "Use existing" prompt before the
    // POST fires, and the drafted body a "Create anyway" click resubmits
    // unchecked.
    let mut duplicate_match = use_signal(|| None::<(String, String)>);
    let mut pending_create = use_signal(|| None::<(ContactFormBody, Vec<usize>)>);
    // Per-field inline validation errors. Phone errors
    // live on their own row, not in a shared slot.
    let mut first_name_err = use_signal(String::new);
    let mut last_name_err = use_signal(String::new);
    let mut email_err = use_signal(String::new);
    // the select whose value is an enum on the request DTO.
    let mut contact_type_err = use_signal(String::new);

    let type_options = vec![
        SelectOption::new("primary", "Primary"),
        SelectOption::new("technical", "Technical"),
        SelectOption::new("billing", "Billing"),
        SelectOption::new("other", "Other"),
    ];
    let phone_type_options: Vec<SelectOption> = PHONE_TYPES
        .iter()
        .map(|(value, label)| SelectOption::new(*value, *label))
        .collect();

    let navigator = use_navigator();
    // block the Create / Save submit while the server is
    // unreachable. Reactive: re-enables on reconnect.
    let can_mutate = crate::hooks::use_can_mutate();
    // ReadOnly staff: hide the Save submit; form body stays viewable.
    let can_write = crate::hooks::use_auth().read().can_write();
    let submit_label = match &mode {
        ContactFormMode::Create => "Create Contact",
        ContactFormMode::Edit { .. } => "Save Changes",
    };
    // Cancel returns to what the user was editing, not to the list.
    let cancel_route = match &mode {
        ContactFormMode::Create => Route::ContactList {},
        ContactFormMode::Edit { id } => Route::ContactDetail { id: id.clone() },
    };

    let handle_submit = move |e: FormEvent| {
        e.prevent_default();
        error.set(String::new());
        first_name_err.set(String::new());
        last_name_err.set(String::new());
        email_err.set(String::new());
        contact_type_err.set(String::new());
        // clear every phone row's own slot, same as the fixed
        // fields it replaced.
        for row in phones.write().iter_mut() {
            row.error.clear();
        }

        // trim required name fields client-side so a
        // whitespace-only value cannot satisfy the browser's native
        // `required` check (which passes any non-empty string, including
        // "   "). Without this the request reached the server and surfaced
        // a raw 422 banner with no field-level error. Reject inline first
        // so the user sees which field failed.
        // validate every field and report all failures at once, then
        // focus the first invalid field (in on-screen order). note_invalid keeps
        // the first id it is given, so the calls below run in field order.
        // SPEC-7.5.2: collect every field's failure in one pass, then focus
        // the first invalid field in on-screen order.
        let mut guard = FormGuard::new();

        // trim required names so a whitespace-only value cannot satisfy
        // the browser's native `required` (which passes any non-empty string).
        if first_name.read().trim().is_empty() {
            first_name_err.set("First name is required.".to_string());
            guard.note_invalid(Some("first_name"));
        }
        if last_name.read().trim().is_empty() {
            last_name_err.set("Last name is required.".to_string());
            guard.note_invalid(Some("last_name"));
        }

        // the request DTO types this as `ContactType`, so the
        // select's string is read here rather than sent for the server to
        // reject.
        let type_res = parse_contact_type(&contact_type.read());
        if let Err(msg) = &type_res {
            tracing::warn!("contact type \"{}\" is unknown here", contact_type.read());
            contact_type_err.set(msg.clone());
            guard.note_invalid(Some("contact_type"));
        }

        // company is optional - any number of linked
        // companies, or nothing. the form can no longer produce the
        // typed-name-plus-link pair the server 422s on, because linking one
        // drops the carried-over name (see the picker's `onselect` below).
        let company_rows = companies.read().clone();

        // every phone row is validated and every failure lands in
        // that row's own slot before the submit bails once.
        let phone_rows = phones.read().clone();
        let phone_validated = match validate_phone_rows(&phone_rows) {
            Ok(validated) => Some(validated),
            Err(messages) => {
                let mut rows = phones.write();
                for (index, message) in messages.iter().enumerate() {
                    if message.is_empty() {
                        continue;
                    }
                    rows[index].error = message.clone();
                    guard.note_invalid(Some(&format!("phone_number_{index}")));
                }
                None
            }
        };

        // the picked company ids, read as the `Uuid` the DTO
        // declares. The failure has no slot of its own, so it goes to the
        // banner alongside the XOR message above.
        let company_entries = match company_link_entries(&company_rows) {
            Ok(entries) => Some(entries),
            Err(message) => {
                error.set(message);
                guard.note_invalid(Some("company_search"));
                None
            }
        };

        if guard.blocked() {
            return;
        }
        let ValidatedPhones {
            entries: phone_entries,
            row_indexes: phone_row_indexes,
        } = phone_validated.expect("phone rows validated above");
        let company_entries = company_entries.expect("company rows read above");
        let type_value = type_res.expect("contact type validated above");
        is_submitting.set(true);
        // The duplicate-save guard only has a company to search under when
        // one is linked, so it checks the first linked company and skips
        // the lookup (and any "Use existing" prompt) when none is picked.
        let dup_company_id = company_entries.first().map(|c| c.company_id);

        let has_links = !company_entries.is_empty();
        // opt-in single-shot "create + grant portal
        // access". Only sent on Create (the PUT's DTO has no such field; the
        // detail page's Portal Access card owns the grant / revoke there).
        let create_portal_access = (matches!(mode, ContactFormMode::Create)
            && *create_portal_access.read())
        .then_some(true);
        let body = ContactFormBody {
            first_name: first_name.read().trim().to_string(),
            last_name: last_name.read().trim().to_string(),
            email: optional_string(&email.read()),
            title: optional_string(&title.read()),
            department: optional_string(&department.read()),
            contact_type: type_value,
            phones: phone_entries,
            companies: company_entries,
            // the typed name is the no-linked-company case. Sent as
            // `""` whenever a company is linked, which clears any name stored
            // by an earlier save (a link plus a name is a 422). the
            // only value this can carry now is one an earlier release stored,
            // resent unchanged so that editing a phone number does not wipe it.
            company_name: if has_links {
                String::new()
            } else {
                legacy_company_name.read().trim().to_string()
            },
            notes: clearable_string(&notes.read()),
            create_portal_access,
        };
        let mode = mode.clone();
        spawn(async move {
            #[cfg(feature = "app")]
            {
                // Duplicate-save guard (Create only): a typed first + last
                // name and email matching an existing contact of the picked
                // company is offered as "Use existing" before the POST
                // fires, instead of silently creating a duplicate.
                if matches!(mode, ContactFormMode::Create) {
                    if let Some(company_id) = dup_company_id {
                        match find_existing_contact(company_id, &body).await {
                            Ok(Some(found)) => {
                                duplicate_match.set(Some(found));
                                pending_create.set(Some((body, phone_row_indexes)));
                                is_submitting.set(false);
                                return;
                            }
                            Ok(None) => {}
                            Err(err) => {
                                tracing::warn!("duplicate contact lookup failed: {err}");
                            }
                        }
                    }
                }
                submit_contact_mutation(
                    body,
                    mode,
                    navigator,
                    phone_row_indexes,
                    ContactSubmitSignals {
                        phones,
                        first_name_err,
                        last_name_err,
                        email_err,
                        error,
                        duplicate_match,
                        pending_create,
                    },
                    dup_company_id,
                )
                .await;
            }
            is_submitting.set(false);
        });
    };

    // snapshots, so the rsx below holds no signal borrow while a
    // row handler writes back into the same signal.
    let phone_rows = phones.read().clone();
    let company_rows = companies.read().clone();

    rsx! {
        if let Some((existing_id, existing_name)) = duplicate_match.read().clone() {
            Modal {
                open: true,
                title: "Use existing contact?".to_string(),
                onclose: move |_| {
                    duplicate_match.set(None);
                    pending_create.set(None);
                },
                footer: rsx! {
                    Button {
                        variant: ButtonVariant::Secondary,
                        onclick: move |_| {
                            duplicate_match.set(None);
                            pending_create.set(None);
                        },
                        "Cancel"
                    }
                    Button {
                        variant: ButtonVariant::Secondary,
                        onclick: move |_| {
                            duplicate_match.set(None);
                            let taken = pending_create.write().take();
                            if let Some((body, phone_row_indexes)) = taken {
                                is_submitting.set(true);
                                spawn(async move {
                                    #[cfg(feature = "app")]
                                    submit_contact_mutation(
                                        body,
                                        ContactFormMode::Create,
                                        navigator,
                                        phone_row_indexes,
                                        ContactSubmitSignals {
                                            phones,
                                            first_name_err,
                                            last_name_err,
                                            email_err,
                                            error,
                                            duplicate_match,
                                            pending_create,
                                        },
                                        None,
                                    )
                                    .await;
                                    is_submitting.set(false);
                                });
                            }
                        },
                        "Create anyway"
                    }
                    Button {
                        variant: ButtonVariant::Primary,
                        onclick: move |_| {
                            pending_create.set(None);
                            duplicate_match.set(None);
                            navigator.push(Route::ContactDetail { id: existing_id.clone() });
                        },
                        "Use existing"
                    }
                },
                p { class: "text-sm text-content",
                    "A contact named \"{existing_name}\" already exists for this company. Use the existing contact instead of creating a duplicate?"
                }
            }
        }
        Card {
            form {
                class: "space-y-6",
                onsubmit: handle_submit,

                if !error.read().is_empty() {
                    ErrorBanner { "{error.read()}" }
                }

                div { class: "grid grid-cols-1 gap-6 sm:grid-cols-2",
                    crate::components::Input {
                        name: "first_name",
                        label: "First Name",
                        required: true,
                        value: first_name.read().clone(),
                        error: first_name_err(),
                        oninput: clear_on_edit(first_name, first_name_err),
                    }
                    crate::components::Input {
                        name: "last_name",
                        label: "Last Name",
                        required: true,
                        value: last_name.read().clone(),
                        error: last_name_err(),
                        oninput: clear_on_edit(last_name, last_name_err),
                    }
                    crate::components::Input {
                        name: "email",
                        label: "Email",
                        r#type: "email",
                        value: email.read().clone(),
                        error: email_err(),
                        oninput: clear_on_edit(email, email_err),
                    }
                    crate::components::SuggestInput {
                        name: "title",
                        label: "Title",
                        field: "title",
                        help: "Free text. Suggestions are titles already used in your workspace.",
                        value: title.read().clone(),
                        oninput: move |v: String| title.set(v),
                    }
                    crate::components::SuggestInput {
                        name: "department",
                        label: "Department",
                        field: "department",
                        help: "Free text. Suggestions are departments already used in your workspace.",
                        value: department.read().clone(),
                        oninput: move |v: String| department.set(v),
                    }
                    Select {
                        name: "contact_type",
                        label: "Type",
                        options: type_options,
                        value: contact_type.read().clone(),
                        error: contact_type_err(),
                        onchange: move |e: FormEvent| {
                            contact_type_err.set(String::new());
                            contact_type.set(e.value());
                        },
                    }
                }

                // the phone list. Any number of typed numbers, each
                // with its own type, extension, primary radio and remove
                // control, and each with its own error slot so one bad number
                // never masks another's message. Zero rows is valid.
                fieldset { class: "space-y-2",
                    legend { class: "block text-sm font-medium text-content", "Phone Numbers" }
                    if phone_rows.is_empty() {
                        p { class: "text-xs text-muted", "No phone numbers yet. A contact can be saved without one." }
                    }
                    for (index, row) in phone_rows.iter().cloned().enumerate() {
                        div {
                            key: "{index}",
                            class: "rounded-md border border-line p-3 space-y-2",
                            div { class: "grid grid-cols-1 gap-3 sm:grid-cols-12",
                                div { class: "sm:col-span-3",
                                    Select {
                                        name: "phone_type_{index}",
                                        label: "Type",
                                        options: phone_type_options.clone(),
                                        value: row.phone_type.clone(),
                                        onchange: move |e: FormEvent| {
                                            phones.write()[index].phone_type = e.value();
                                        },
                                    }
                                }
                                div { class: "sm:col-span-6",
                                    crate::components::Input {
                                        name: "phone_number_{index}",
                                        label: "Number",
                                        r#type: "tel",
                                        inputmode: "tel",
                                        autocomplete: "tel",
                                        value: row.number.clone(),
                                        error: row.error.clone(),
                                        oninput: move |e: FormEvent| {
                                            let mut rows = phones.write();
                                            rows[index].number = e.value();
                                            rows[index].error.clear();
                                        },
                                    }
                                }
                                div { class: "sm:col-span-3",
                                    crate::components::Input {
                                        name: "phone_extension_{index}",
                                        label: "Extension",
                                        maxlength: 20,
                                        value: row.extension.clone(),
                                        oninput: move |e: FormEvent| {
                                            phones.write()[index].extension = e.value();
                                        },
                                    }
                                }
                            }
                            div { class: "flex items-center justify-between",
                                label { class: "flex items-center gap-2 text-sm text-content",
                                    input {
                                        r#type: "radio",
                                        name: "phone_primary",
                                        checked: row.is_primary,
                                        // Single-select: marking one row primary
                                        // clears the flag on every other row.
                                        onchange: move |_| {
                                            let mut rows = phones.write();
                                            for (i, r) in rows.iter_mut().enumerate() {
                                                r.is_primary = i == index;
                                            }
                                        },
                                    }
                                    "Primary"
                                }
                                crate::components::IconButton {
                                    label: "Remove phone number".to_string(),
                                    class: "p-1 text-subtle hover:text-red-600 dark:hover:text-red-400".to_string(),
                                    onclick: move |_| { phones.write().remove(index); },
                                    crate::components::TrashIcon { size: IconSize::Small }
                                }
                            }
                        }
                    }
                    Button {
                        variant: ButtonVariant::Secondary,
                        size: ButtonSize::Small,
                        onclick: move |_| {
                            // The first number added is the primary one; after
                            // that the user picks.
                            let is_first = phones.read().is_empty();
                            phones.write().push(PhoneRow {
                                phone_type: "mobile".to_string(),
                                is_primary: is_first,
                                ..PhoneRow::default()
                            });
                        },
                        PlusIcon { size: IconSize::Small, class: "mr-2".to_string() }
                        "Add phone number"
                    }
                }

                // one control. The search box is always there;
                // picking a match links that company, and a query that matches
                // nothing offers to create a company under exactly what was
                // typed. The four affordances this replaces - "Add a company",
                // "Link an existing company", "Enter a name without creating a
                // company" and the picker's own "+ New company" button - all
                // sounded like each other and three of them existed only to
                // choose between paths the user should not have to know about.
                //
                // a contact can link several companies, one of them
                // primary, each with its title at THAT company. Primary is a
                // question only once there are two, so the control appears
                // then; the first company linked is primary in silence, which
                // is also what `company_link_entries` falls back to, so a
                // contact can never end up with a mirror and no link.
                fieldset { class: "space-y-2",
                    legend { class: "block text-sm font-medium text-content", "Companies" }
                    for (index, row) in company_rows.iter().cloned().enumerate() {
                        div {
                            key: "{row.company_id}",
                            class: "rounded-md border border-line p-3 space-y-2",
                            div { class: "flex items-center justify-between gap-3",
                                span { class: "text-sm font-medium text-content", "{row.company_name}" }
                                crate::components::IconButton {
                                    label: "Remove company link".to_string(),
                                    class: "p-1 text-subtle hover:text-red-600 dark:hover:text-red-400".to_string(),
                                    onclick: move |_| {
                                        let mut rows = companies.write();
                                        rows.remove(index);
                                        // removing the primary link
                                        // must not leave the list without one,
                                        // or the radio would render with
                                        // nothing checked while the save
                                        // silently promoted the first row.
                                        if !rows.is_empty() && !rows.iter().any(|r| r.is_primary) {
                                            rows[0].is_primary = true;
                                        }
                                        drop(rows);
                                        company_add_note.set(String::new());
                                    },
                                    crate::components::TrashIcon { size: IconSize::Small }
                                }
                            }
                            crate::components::Input {
                                name: "company_title_{index}",
                                label: "Title at this company",
                                maxlength: 100,
                                help: "Optional. Leave blank to use the contact's own title.".to_string(),
                                value: row.title.clone(),
                                oninput: move |e: FormEvent| {
                                    companies.write()[index].title = e.value();
                                },
                            }
                            if company_rows.len() > 1 {
                                label { class: "flex items-center gap-2 text-sm text-content",
                                    input {
                                        r#type: "radio",
                                        name: "company_primary",
                                        checked: row.is_primary,
                                        onchange: move |_| {
                                            let mut rows = companies.write();
                                            for (i, r) in rows.iter_mut().enumerate() {
                                                r.is_primary = i == index;
                                            }
                                        },
                                    }
                                    "Primary"
                                }
                            }
                        }
                    }
                    // a typed name stored by an earlier release.
                    // Shown so the person editing this contact can see what is
                    // on the record and drop it deliberately, rather than
                    // having it disappear on the first save of an unrelated
                    // field. There is no way to type a new one: linking a
                    // company is what the box below does.
                    if company_rows.is_empty() && !legacy_company_name.read().trim().is_empty() {
                        div { class: "rounded-md border border-line p-3 space-y-1",
                            div { class: "flex items-center justify-between gap-3",
                                span { class: "text-sm font-medium text-content", "{legacy_company_name}" }
                                crate::components::IconButton {
                                    label: "Remove this company name".to_string(),
                                    class: "p-1 text-subtle hover:text-red-600 dark:hover:text-red-400".to_string(),
                                    onclick: move |_| {
                                        legacy_company_name.set(String::new());
                                        company_add_note.set(String::new());
                                    },
                                    crate::components::TrashIcon { size: IconSize::Small }
                                }
                            }
                            p { class: "text-xs text-subtle", {FREEFORM_COMPANY_NOTE} }
                        }
                    }
                    crate::components::CompanyPicker {
                        value: String::new(),
                        selected_id: None,
                        // company is no longer mandatory; a contact
                        // can be saved with no company at all.
                        required: false,
                        label: String::new(),
                        // the dropdown's create row is the
                        // third outcome of the one interaction - it opens
                        // seeded with what was typed, so a query that matches
                        // nothing becomes the name of a real `companies` row.
                        // Its own "+ New company" BUTTON stays off here: it
                        // opens the same modal, which on this form made a
                        // fourth control saying what the box already does.
                        allow_inline_create: true,
                        onselect: move |(id, name): (String, String)| {
                            // Picking a company already linked is a no-op
                            // that says so, not a duplicate row (the server
                            // 422s on a repeated company_id anyway).
                            if companies.read().iter().any(|c| c.company_id == id) {
                                company_add_note.set(format!("{name} is already linked to this contact."));
                                return;
                            }
                            let is_first = companies.read().is_empty();
                            companies.write().push(CompanyRow {
                                company_id: id,
                                company_name: name,
                                title: String::new(),
                                is_primary: is_first,
                            });
                            // Linking a company drops the carried-over typed
                            // name: the server rejects a link plus a name.
                            legacy_company_name.set(String::new());
                            company_add_note.set(String::new());
                        },
                        onclear: move |_| { company_add_note.set(String::new()); },
                    }
                    p { class: "text-xs text-muted", {COMPANY_SEARCH_HELP} }
                    if !company_add_note.read().is_empty() {
                        p { class: "text-xs text-muted", role: "status", "{company_add_note}" }
                    }
                }

                // single-shot portal-grant option. Only
                // rendered on Create; Edit uses the ContactPortalCard on the
                // detail page (which already fires the same setup-email
                // dispatch on the false->true transition).
                if matches!(&props.mode, ContactFormMode::Create) {
                    div { class: "space-y-2 rounded-md border border-line bg-surface p-4",
                        label { class: "flex items-start gap-3 cursor-pointer",
                            input {
                                r#type: "checkbox",
                                class: "mt-1 h-4 w-4 rounded border-line text-accent focus:ring-accent",
                                checked: *create_portal_access.read(),
                                oninput: move |e: FormEvent| {
                                    create_portal_access.set(e.value() == "true");
                                },
                            }
                            div {
                                span { class: "block text-sm font-medium text-content",
                                    "Invite to the portal"
                                }
                                p { class: "mt-1 text-xs text-muted",
                                    "Emails them a link to set a password and sign in to your client portal. Needs the email address above."
                                }
                            }
                        }
                    }
                }

                // the same field and the same editor as the company
                // form, because David asked for description-type fields across
                // the system rather than for one record.
                crate::components::MarkdownEditor {
                    name: "contact_notes".to_string(),
                    label: "Notes".to_string(),
                    placeholder: "Anything worth knowing about this person.".to_string(),
                    rows: 8,
                    views: true,
                    view_pref_key: "contact_notes_view_mode".to_string(),
                    disabled: !can_mutate,
                    value: notes.read().clone(),
                    oninput: move |next: String| notes.set(next),
                }

                div { class: "flex justify-end space-x-3",
                    LinkButton {
                        to: cancel_route.clone(), variant: ButtonVariant::Secondary, "Cancel" }
                    if can_write {
                        Button {
                            r#type: "submit",
                            variant: ButtonVariant::Primary,
                            loading: *is_submitting.read(),
                            // block the submit while the server is down.
                            disabled: !can_mutate,
                            title: (!can_mutate).then(|| "Can't save while the server is unreachable".to_string()),
                            "{submit_label}"
                        }
                    }
                }
            }
        }
    }
}

/// the part of the created company's `CompanyResponse` the
/// "Create this company" recovery needs to link the contact. Serde drops
/// the rest.
#[derive(Clone, Debug, Deserialize)]
struct CreatedCompanyRef {
    id: uuid::Uuid,
}

/// Contact detail page
#[derive(Props, Clone, PartialEq)]
pub struct ContactDetailPageProps {
    pub id: String,
}

// SPEC-7.1.7/SPEC-7.6.1: renders the record plus independent per-card
// resources; one card's failure or slow load must not block another's.
#[component]
#[allow(unused_variables)]
pub fn ContactDetailPage(props: ContactDetailPageProps) -> Element {
    let contact_id_str = props.id.clone();
    let id_for_resource = contact_id_str.clone();
    let id_for_tickets = contact_id_str.clone();
    // the id the ticket-notes feed is read for.
    let id_for_notes = contact_id_str.clone();
    let id_for_edit = contact_id_str.clone();
    let id_for_delete = contact_id_str.clone();
    let id_for_portal = contact_id_str.clone();
    // the id the "Create this company" recovery links the new
    // company to.
    let id_for_create_company = contact_id_str.clone();

    // the contact record is this detail page's primary resource
    // (the tickets list below is secondary and keeps degrading to its own
    // card). Subscribe to reachability so it auto-refetches on reconnect.
    // where the contact came from and which fields are locked.
    // Its own resource: a hand-entered contact answers an empty
    // link list, and the card and the lock markers both read it.
    let id_for_provenance = contact_id_str.clone();
    let mut provenance = use_resource(move || {
        let id = id_for_provenance.clone();
        async move {
            let _gen = crate::hooks::fetch::active_tenant_generation();
            crate::hooks::fetch::api::get_authed::<crate::pages::contact_provenance::Provenance>(
                &format!("/contacts/contacts/{id}/sync"),
            )
            .await
            .inspect_err(|e| tracing::warn!("contact provenance load failed for {id}: {e}"))
            .ok()
        }
    });
    let mut contact = use_resource(move || {
        let id = id_for_resource.clone();
        async move {
            let _gen = crate::hooks::fetch::active_tenant_generation();
            let _reachable = crate::hooks::use_server_reachable();
            crate::hooks::fetch::api::get_authed::<ContactDetail>(&format!(
                "/contacts/contacts/{id}"
            ))
            .await
            .inspect_err(|e| tracing::error!("contact detail load failed for {id}: {e}"))
            .ok()
        }
    });
    let tickets = use_resource(move || {
        let id = id_for_tickets.clone();
        async move {
            let _gen = crate::hooks::fetch::active_tenant_generation();
            crate::hooks::fetch::api::get_authed::<PaginatedTicketSummaries>(&format!(
                "/tickets?contact_id={id}&per_page=5&{TICKETS_RECENT_SORT}"
            ))
            .await
            .inspect_err(|e| tracing::error!("contact tickets load failed for {id}: {e}"))
            .ok()
        }
    });
    // the notes written on this contact's tickets (the agent
    // feed). Secondary like the tickets list above, but the `Result` is kept
    // rather than `.ok()`-ed so the card can report a failed read instead of
    // rendering it as an empty history.
    // SPEC-7.5.5: the Result must be kept, not discarded via .ok().
    let notes_resource = use_resource(move || {
        let id = id_for_notes.clone();
        async move {
            let _gen = crate::hooks::fetch::active_tenant_generation();
            crate::hooks::fetch::api::get_all_authed::<ContactNote>(&format!(
                "/contacts/{id}/notes"
            ))
            .await
        }
    });

    let snap = contact.read_unchecked();
    // prefer an honest "Loading…" over the generic entity
    // type while the fetch is in flight; reserve a distinct "Contact not
    // found" for a confirmed-empty resource so the user does not see a
    // blank "Contact" header that briefly looked correct.
    let header_title = match &*snap {
        Some(Some(c)) => format!("{} {}", c.first_name, c.last_name)
            .trim()
            .to_string(),
        None => "Loading…".to_string(),
        Some(None) => "Contact not found".to_string(),
    };
    use_page_title(&header_title);
    // mokosh-server locks `first_name`/`last_name` the same way as
    // the 5 fields already marked below (`contact_sync/sync.rs`'s
    // `fields::ALL`), so the name needs the same on-page indicator.
    let name_locked = provenance
        .read()
        .clone()
        .flatten()
        .is_some_and(|p| p.is_locked("first_name") || p.is_locked("last_name"));

    let navigator = use_navigator();
    let mut deleting = use_signal(|| false);
    let portal_toggling = use_signal(|| false);
    // state for "Create this company", the recovery path for a
    // contact whose company is a typed name.
    let mut creating_company = use_signal(|| false);
    let mut create_company_error = use_signal(String::new);
    // Holds the company created by a first attempt whose link then failed, so
    // the retry links that row instead of creating a duplicate.:
    // held as the `Uuid` the link request declares, so the id is never a string
    // that has to be re-read on the way back out.
    let mut created_company_id = use_signal(|| None::<uuid::Uuid>);
    let edit_id = id_for_edit.clone();
    let delete_id = id_for_delete.clone();
    let mut confirming_delete = use_signal(|| false);
    // same swallow the company delete had - hold the server's reason
    // instead of discarding it.
    let mut delete_error = use_signal(String::new);
    // gate the destructive Delete while the server is unreachable.
    let can_mutate = crate::hooks::use_can_mutate();
    // ReadOnly staff: hide Edit/Delete header actions and every card-level mutation trigger.
    let can_write = crate::hooks::use_auth().read().can_write();
    let on_confirm_delete = move |_: ()| {
        if *deleting.read() {
            return;
        }
        let id = delete_id.clone();
        deleting.set(true);
        delete_error.set(String::new());
        spawn(async move {
            #[cfg(feature = "app")]
            {
                let path = format!("/contacts/contacts/{id}");
                match crate::hooks::fetch::api::delete_authed(&path).await {
                    Ok(()) => {
                        // sibling contact views must repaint before navigation.
                        crate::hooks::fetch::bump_contacts_generation();
                        crate::hooks::toast::push_toast(
                            crate::components::AlertType::Success,
                            "Contact deleted.",
                        );
                        confirming_delete.set(false);
                        navigator.push(Route::ContactList {});
                    }
                    Err(err) => delete_error.set(err),
                }
            }
            deleting.set(false);
        });
    };

    // a failed load of the primary contact while the server is
    // flagged down is an outage, not a missing record - render the honest
    // unavailable state instead of "Could not load contact" (kept below for a
    // 4xx while still reachable).
    let fetch_failed = matches!(*snap, Some(None));
    let reachable = crate::hooks::use_server_reachable();
    if fetch_failed && !reachable {
        return rsx! {
            crate::components::ContentUnavailable { title: "Contact".to_string() }
        };
    }

    rsx! {
        crate::components::ConfirmDialog {
            open: confirming_delete(),
            title: "Delete contact".to_string(),
            message: "Delete this contact? This cannot be undone.".to_string(),
            confirm_text: "Delete".to_string(),
            cancel_text: "Cancel".to_string(),
            destructive: true,
            error: delete_error.read().clone(),
            loading: *deleting.read(),
            onconfirm: on_confirm_delete,
            oncancel: move |_| {
                if !*deleting.read() {
                    confirming_delete.set(false);
                    delete_error.set(String::new());
                }
            },
        }
        PageHeader {
            title: "{header_title}",
            // mirror the default `h1` PageHeader renders so the
            // name gets the same lock marker the other locked fields show,
            // without changing how the loading/not-found titles render.
            title_slot: matches!(*snap, Some(Some(_))).then(|| rsx! {
                h1 { class: "text-2xl font-bold leading-7 text-content sm:truncate sm:text-3xl sm:leading-9 sm:tracking-tight",
                    "{header_title}"
                    crate::pages::contact_provenance::LockMarker { locked: name_locked }
                }
            }),
            // a route back to the list, matching CompanyDetailPage.
            // The trail stays flat (`Contacts > <name>`) even though a contact
            // also belongs to a company: a company-aware parent would have to
            // depend on how the page was reached, which is a separate change.
            breadcrumbs: rsx! {
                crate::components::Breadcrumbs {
                    items: crate::components::detail_breadcrumbs("Contacts", Route::ContactList {}, &header_title),
                }
            },
            actions: rsx! {
                // Only offer Edit / Delete when the contact loaded. A
                // Not-Found header still carries can_write=true, so the
                // buttons used to render and would route to an edit page
                // that could not find its own row.
                if can_write && matches!(*snap, Some(Some(_))) {
                    LinkButton {
                        to: Route::ContactEdit { id: edit_id }, variant: ButtonVariant::Secondary, "Edit" }
                    Button {
                        variant: ButtonVariant::Danger,
                        loading: *deleting.read(),
                        // block delete while the server is down.
                        disabled: !can_mutate,
                        title: (!can_mutate).then(|| "Can't delete while the server is unreachable".to_string()),
                        onclick: move |_| {
                            if !*deleting.read() {
                                confirming_delete.set(true);
                            }
                        },
                        "Delete"
                    }
                }
            },
        }

        match &*snap {
            None => rsx! {
                crate::components::DetailSkeleton {}
            },
            Some(None) => rsx! {
                Card {
                    div { class: "py-8 text-center",
                        ErrorBanner { class: "mb-3", "Could not load contact." }
                        Link {
                            to: Route::ContactList {},
                            class: "text-sm text-accent hover:opacity-90",
                            "Back to contacts"
                        }
                    }
                }
            },
            Some(Some(c)) => {
                let company_id = c.company_id.map(|id| id.to_string());
                let company_name = c.company_name.clone().unwrap_or_default();
                let email = c.email.clone();
                let phone = c.phone.clone();
                let mobile = c.mobile.clone();
                let title = c.title.clone();
                let department = c.department.clone();
                let contact_type = c.contact_type.clone();
                let notes = c.notes.clone().unwrap_or_default();
                let is_portal_user = c.is_portal_user;
                let portal_id = id_for_portal.clone();
                // locked-field markers and the import card.
                let prov = provenance.read().clone().flatten();
                let locked = |field: &str| prov.as_ref().is_some_and(|p| p.is_locked(field));
                let (lock_email, lock_phones, lock_title, lock_department, lock_company) = (
                    locked("email"),
                    locked("phones"),
                    locked("title"),
                    locked("department"),
                    locked("company_name"),
                );
                // an imported NOTE is lockable too.
                let lock_notes = locked("notes");
                // A note that still holds what an import wrote came from an
                // untrusted file or account, so it renders as text, never as
                // Markdown's HTML. Once a person edits it the lock says it is
                // theirs, and it renders like any other note.
                let notes_as_text = prov
                    .as_ref()
                    .is_some_and(|p| !p.links.is_empty() && !p.is_locked("notes"));
                let provenance_contact_id = id_for_portal.clone();
                // every phone and every company link, each as its
                // own row. Empty lists keep the earlier scalar rendering
                // below, which is also the freeform-company path.
                let phone_entries = c.phones.clone();
                let company_entries = c.companies.clone();
                // turn a typed company name into a real `companies`
                // row and link the contact to it. Two calls, each reported: the
                // create, then the link. A create that succeeds with a failed
                // link says so, naming both facts, so the half-state is never
                // silent (the server clears the stored freeform name itself
                // once `company_id` is set).
                let create_name = company_name.clone();
                let create_contact_id = id_for_create_company.clone();
                let on_create_company = move |_| {
                    if *creating_company.read() {
                        return;
                    }
                    let name = create_name.clone();
                    let contact_id = create_contact_id.clone();
                    creating_company.set(true);
                    create_company_error.set(String::new());
                    spawn(async move {
                        #[cfg(feature = "app")]
                        {
                            // A retry after a failed link must link the company
                            // the first attempt created, not create a second one
                            // under the same name.
                            let already_created = *created_company_id.read();
                            let company_id = match already_created {
                                Some(id) => id,
                                None => {
                                    let body = CreateCompanyFromNameBody { name: name.clone() };
                                    match crate::hooks::fetch::api::post_authed::<
                                        CreatedCompanyRef,
                                        _,
                                    >("/contacts/companies", &body)
                                    .await
                                    {
                                        Ok(created) => {
                                            created_company_id.set(Some(created.id));
                                            created.id
                                        }
                                        Err(err) => {
                                            tracing::warn!(
                                                "creating company \"{name}\" from contact {contact_id} failed: {err}"
                                            );
                                            create_company_error
                                                .set(format!("Could not create {name}: {err}"));
                                            creating_company.set(false);
                                            return;
                                        }
                                    }
                                }
                            };
                            let path = format!("/contacts/contacts/{contact_id}");
                            let link_body = UpdateContactBody {
                                company_id: Some(company_id),
                                ..UpdateContactBody::default()
                            };
                            match crate::hooks::fetch::api::put_authed::<serde_json::Value, _>(
                                &path, &link_body,
                            )
                            .await
                            {
                                Ok(_) => {
                                    crate::hooks::toast::push_toast(
                                        crate::components::AlertType::Success,
                                        "Company created and linked.",
                                    );
                                    contact.restart();
                                }
                                Err(err) => {
                                    tracing::warn!(
                                        "linking contact {contact_id} to new company {company_id} failed: {err}"
                                    );
                                    create_company_error.set(format!(
                                        "{name} was created under Companies, but this contact still needs linking: {err}"
                                    ));
                                }
                            }
                        }
                        creating_company.set(false);
                    });
                };
                rsx! {
                    // the cards below each render an `h3` (via `Card`'s
                    // title prop); without this `h2` the page jumps
                    // straight from the `PageHeader`'s `h1` to that `h3`.
                    h2 { class: "sr-only", "Contact details" }
                    div { class: "grid grid-cols-1 @5xl:grid-cols-3 gap-6",
                        div { class: "@5xl:col-span-2 space-y-6",
                            ContactTicketsCard { tickets_resource: tickets }
                            // beside Recent Tickets, because the two
                            // answer different questions - which tickets exist,
                            // and what was said on them.
                            ContactNotesCard { notes_resource }
                            // near the bottom of the record, the
                            // Google Contacts placement David described.
                            // Hidden when empty, like the company card.
                            if !notes.trim().is_empty() {
                                Card { title: "Notes",
                                    if lock_notes {
                                        p { class: "mb-2",
                                            crate::pages::contact_provenance::LockMarker { locked: lock_notes }
                                        }
                                    }
                                    if notes_as_text {
                                        p { class: "whitespace-pre-wrap break-words text-sm text-content",
                                            "{notes}"
                                        }
                                    } else {
                                        crate::components::Markdown { content: notes.clone() }
                                    }
                                }
                            }
                        }
                        div { class: "space-y-6",
                            Card { title: "Contact Information",
                                dl { class: "space-y-4",
                                    if let Some(email) = email {
                                        if !email.is_empty() {
                                            div {
                                                dt { class: "text-sm text-muted", "Email",
                                                    crate::pages::contact_provenance::LockMarker { locked: lock_email }
                                                }
                                                dd { class: "mt-1",
                                                    a {
                                                        href: "mailto:{email}",
                                                        class: "text-accent hover:opacity-90",
                                                        "{email}"
                                                    }
                                                }
                                            }
                                        }
                                    }
                                    // one row per phone, labelled
                                    // with its type and marking the primary.
                                    if !phone_entries.is_empty() {
                                        for (index, entry) in phone_entries.iter().cloned().enumerate() {
                                            div { key: "{index}",
                                                dt { class: "text-sm text-muted",
                                                    {humanize_phone_type(&entry.phone_type)}
                                                    if entry.is_primary {
                                                        span { class: "text-subtle ml-1", "(primary)" }
                                                    }
                                                    crate::pages::contact_provenance::LockMarker { locked: lock_phones }
                                                }
                                                // render with separators.
                                                dd { class: "mt-1",
                                                    {format_phone_entry(&entry.number, entry.extension.as_deref())}
                                                }
                                            }
                                        }
                                    } else {
                                        if let Some(phone) = phone {
                                            if !phone.is_empty() {
                                                div {
                                                    dt { class: "text-sm text-muted", "Phone" }
                                                    // render with separators.
                                                    dd { class: "mt-1", {format_phone(&phone)} }
                                                }
                                            }
                                        }
                                        if let Some(mobile) = mobile {
                                            if !mobile.is_empty() {
                                                div {
                                                    dt { class: "text-sm text-muted", "Mobile" }
                                                    // render with separators.
                                                    dd { class: "mt-1", {format_phone(&mobile)} }
                                                }
                                            }
                                        }
                                    }
                                    if let Some(title) = title {
                                        if !title.is_empty() {
                                            div {
                                                dt { class: "text-sm text-muted", "Title",
                                                    crate::pages::contact_provenance::LockMarker { locked: lock_title }
                                                }
                                                dd { class: "mt-1", "{title}" }
                                            }
                                        }
                                    }
                                    if let Some(dept) = department {
                                        if !dept.is_empty() {
                                            div {
                                                dt { class: "text-sm text-muted", "Department",
                                                    crate::pages::contact_provenance::LockMarker { locked: lock_department }
                                                }
                                                dd { class: "mt-1", "{dept}" }
                                            }
                                        }
                                    }
                                    if !contact_type.is_empty() {
                                        div {
                                            dt { class: "text-sm text-muted", "Type" }
                                            dd { class: "mt-1",
                                                Badge { variant: BadgeVariant::Blue, "{humanize_contact_type(&contact_type)}" }
                                            }
                                        }
                                    }
                                    // one row per linked company,
                                    // each with its role at THAT company and
                                    // the primary marked.
                                    if !company_entries.is_empty() {
                                        for (index, link) in company_entries.iter().cloned().enumerate() {
                                            div { key: "{index}",
                                                dt { class: "text-sm text-muted",
                                                    "Company"
                                                    if link.is_primary {
                                                        span { class: "text-subtle ml-1", "(primary)" }
                                                    }
                                                }
                                                dd { class: "mt-1",
                                                    if let Some(cid) = link.company_id {
                                                        Link {
                                                            to: Route::CompanyDetail { id: cid.to_string() },
                                                            class: "text-accent hover:opacity-90",
                                                            {link.company_name.clone().unwrap_or_default()}
                                                        }
                                                    } else {
                                                        span { class: "text-content",
                                                            {link.company_name.clone().unwrap_or_default()}
                                                        }
                                                    }
                                                    if let Some(role) = link.title.clone().filter(|t| !t.trim().is_empty()) {
                                                        p { class: "text-xs text-subtle", "{role}" }
                                                    }
                                                }
                                            }
                                        }
                                    } else if !company_name.is_empty() {
                                        div {
                                            dt { class: "text-sm text-muted", "Company",
                                                crate::pages::contact_provenance::LockMarker { locked: lock_company }
                                            }
                                            dd { class: "mt-1",
                                                // link only when an FK-linked CRM
                                                // company exists; a freeform company name has
                                                // no `companies` row to navigate to.
                                                if let Some(cid) = company_id.clone() {
                                                    Link {
                                                        to: Route::CompanyDetail { id: cid },
                                                        class: "text-accent hover:opacity-90",
                                                        "{company_name}"
                                                    }
                                                } else {
                                                    span { class: "text-content", "{company_name}" }
                                                    // say what the name is, and
                                                    // offer the one click that turns it into
                                                    // a real `companies` row. Before this the
                                                    // only way out was retyping the name on
                                                    // the Companies form.
                                                    p { class: "text-xs text-subtle", {FREEFORM_COMPANY_NOTE} }
                                                    if !create_company_error.read().is_empty() {
                                                        p {
                                                            class: "text-xs text-red-600 dark:text-red-400 mt-1",
                                                            role: "alert",
                                                            "{create_company_error}"
                                                        }
                                                    }
                                                    if can_write {
                                                        Button {
                                                            variant: ButtonVariant::Secondary,
                                                            size: ButtonSize::Small,
                                                            class: "mt-2".to_string(),
                                                            loading: *creating_company.read(),
                                                            disabled: !can_mutate,
                                                            title: (!can_mutate).then(|| "Can't create a company while the server is unreachable".to_string()),
                                                            onclick: on_create_company,
                                                            "Create this company"
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }

                            // where it came from, what is locked,
                            // and Unlink / Remove imported data. Nothing for a
                            // hand-entered contact.
                            crate::pages::contact_provenance::ImportCard {
                                contact_id: provenance_contact_id,
                                provenance: prov.clone(),
                                on_change: move |_| {
                                    provenance.restart();
                                    contact.restart();
                                },
                            }
                            ContactPortalCard {
                                contact_id: portal_id.clone(),
                                // (prompt 012): thread the
                                // contact's Company id so the role
                                // picker fetches the scope-aware
                                // union endpoint. `None` on an
                                // unaffiliated contact falls back to
                                // the tenant-wide list.
                                company_id: company_id.clone(),
                                is_portal_user,
                                toggling: portal_toggling,
                                on_change: move |_| { contact.restart(); },
                            }
                            // assigning the billing contact is
                            // a company FK, not a portal grant: no email
                            // and no account required. Hidden on a
                            // contact with no linked Company (the FK
                            // would have nothing to update).
                            if let Some(cid) = company_id.clone() {
                                BillingContactCard {
                                    contact_id: portal_id.clone(),
                                    company_id: cid,
                                    on_change: move |_| { contact.restart(); },
                                }
                            }
                        }
                    }
                }
            },
        }
    }
}

fn humanize_contact_type(raw: &str) -> String {
    match raw {
        "primary" => "Primary".to_string(),
        "technical" => "Technical".to_string(),
        "billing" => "Billing".to_string(),
        "other" => "Other".to_string(),
        s => s.to_string(),
    }
}

#[derive(Clone, Debug, Deserialize)]
struct ContactDetail {
    #[serde(default)]
    first_name: String,
    #[serde(default)]
    last_name: String,
    #[serde(default)]
    email: Option<String>,
    #[serde(default)]
    phone: Option<String>,
    #[serde(default)]
    mobile: Option<String>,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    department: Option<String>,
    #[serde(default)]
    contact_type: String,
    // rendered as Markdown in the Notes card.
    #[serde(default)]
    notes: Option<String>,
    #[serde(default)]
    is_portal_user: bool,
    // optional FK; `None` for a freeform-company contact.
    #[serde(default)]
    company_id: Option<uuid::Uuid>,
    #[serde(default)]
    company_name: Option<String>,
    // `#[serde(default)]` so a earlier response still decodes
    // and the page keeps rendering the scalar mirrors above.
    #[serde(default)]
    phones: Vec<RemotePhone>,
    #[serde(default)]
    companies: Vec<RemoteCompanyLink>,
}

#[component]
fn ContactTicketsCard(tickets_resource: Resource<Option<PaginatedTicketSummaries>>) -> Element {
    let snap = tickets_resource.read_unchecked();
    rsx! {
        Card {
            title: "Recent Tickets",
            actions: rsx! {
                Link {
                    to: Route::TicketList {},
                    class: "text-sm text-accent hover:opacity-90",
                    "View All"
                }
            },
            padding: false,
            Table {
                TableHead {
                    TableRow {
                        TableHeader { "Ticket" }
                        TableHeader { "Status" }
                    }
                }
                match &*snap {
                    None => rsx! { TableLoading { columns: 2, rows: 3 } },
                    Some(None) => rsx! {
                        TableEmpty { columns: 2, message: "Could not load tickets.".to_string() }
                    },
                    Some(Some(page)) if page.data.is_empty() => rsx! {
                        TableEmpty { columns: 2, message: "No tickets from this contact yet.".to_string() }
                    },
                    Some(Some(page)) => {
                        let rows = page.data.clone();
                        rsx! {
                            TableBody {
                                for ticket in rows.into_iter() {
                                    {
                                        let id = ticket.id.to_string();
                                        let key = id.clone();
                                        let number = ticket.ticket_number.clone();
                                        let title = ticket.title.clone();
                                        let status_name = ticket.status.name.clone();
                                        let variant = if ticket.status.is_closed {
                                            BadgeVariant::Gray
                                        } else {
                                            BadgeVariant::Blue
                                        };
                                        rsx! {
                                            TableRow { key: "{key}",
                                                TableCell {
                                                    div {
                                                        Link {
                                                            to: Route::TicketDetail { id: id.clone() },
                                                            class: "font-medium text-accent hover:opacity-90",
                                                            "{number}"
                                                        }
                                                        p { class: "text-sm text-muted", "{title}" }
                                                    }
                                                }
                                                TableCell {
                                                    Badge { variant, "{status_name}" }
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
    }
}

/// one note off `GET /contacts/{id}/notes`, the agent-side "all
/// comments from this contact" feed added.
///
/// Read-only on this page: a note belongs to a ticket, so there is no
/// `POST /contacts/{id}/notes` and writing one still happens on ticket detail.
/// The server sends more of `TicketNoteResponse` than this decodes; serde drops
/// the rest.
#[derive(Clone, Debug, Deserialize)]
struct ContactNote {
    id: uuid::Uuid,
    #[serde(default)]
    content: String,
    #[serde(default)]
    created_by_name: String,
    /// set when a portal contact wrote it. `is_some` is the
    /// Customer / Agent distinction, the same one the portal conversation
    /// draws, rather than a name-equality guess.
    #[serde(default)]
    created_by_contact_id: Option<uuid::Uuid>,
    created_at: chrono::DateTime<chrono::Utc>,
}

/// Newest first. The server already orders `created_at DESC`, but the card
/// renders the order it states rather than inheriting one.
fn notes_newest_first(mut notes: Vec<ContactNote>) -> Vec<ContactNote> {
    notes.sort_by_key(|n| std::cmp::Reverse(n.created_at));
    notes
}

/// Who a note came from, per row.
///
/// Today's server returns only notes the contact themself wrote
/// (`list_notes_by_contact` filters on `created_by_contact_id` and
/// `note_type='public'`), so every row reads Customer; the Agent branch is what
/// keeps the labelling right if that feed widens.
fn note_origin_label(note: &ContactNote) -> &'static str {
    if note.created_by_contact_id.is_some() {
        "Customer"
    } else {
        "Agent"
    }
}

/// The author's name, or the origin label when the server sent none, so a row
/// never renders a blank byline.
fn note_author_name(note: &ContactNote) -> String {
    let name = note.created_by_name.trim();
    if name.is_empty() {
        note_origin_label(note).to_string()
    } else {
        name.to_string()
    }
}

/// Absolute timestamp for a note line, honouring the per-user format pref the
/// same way the ticket journal's `fmt_datetime` does. takes
/// `pref`/`tz` explicitly so the notes card resolves the user's timezone
/// once per render pass instead of once per note.
fn fmt_datetime(
    dt: chrono::DateTime<chrono::Utc>,
    pref: Option<&str>,
    tz: chrono_tz::Tz,
) -> String {
    crate::utils::datetime::fmt_user_dt_in(dt, pref, tz, None)
}

/// the public comments this contact has posted on tickets, so an
/// agent reads the customer's side of the conversation without opening each
/// ticket.
///
/// The feed is contact-authored only, so the title and empty state say so
/// rather than promising a two-sided history the endpoint does not serve.
///
/// The resource keeps its `Result` rather than `.ok()`-ing it: a failed fetch
/// renders the server's reason, because "no notes" and "could not read the
/// notes" are different facts.
// SPEC-7.5.5: renders a load-error message distinct from "no notes yet".
#[component]
fn ContactNotesCard(notes_resource: Resource<Result<Vec<ContactNote>, String>>) -> Element {
    // resolve once for the whole notes list, not once per note.
    let tz = crate::utils::datetime::user_timezone();
    let pref = crate::utils::datetime::user_format_pref();
    let snap = notes_resource.read_unchecked();
    rsx! {
        Card { title: "Comments From This Contact",
            match &*snap {
                None => rsx! {
                    p { class: "text-sm text-muted", "Loading comments…" }
                },
                Some(Err(err)) => rsx! {
                    p { class: "text-sm text-red-600 dark:text-red-400",
                        "Could not load comments for this contact: {err}"
                    }
                },
                Some(Ok(rows)) if rows.is_empty() => rsx! {
                    p { class: "text-sm text-muted", "This contact has not commented on any tickets yet." }
                },
                Some(Ok(rows)) => {
                    let rows = notes_newest_first(rows.clone());
                    rsx! {
                        ul { class: "space-y-4",
                            for note in rows.into_iter() {
                                {
                                    let key = note.id.to_string();
                                    let author = note_author_name(&note);
                                    let label = note_origin_label(&note);
                                    let variant = if note.created_by_contact_id.is_some() {
                                        BadgeVariant::Blue
                                    } else {
                                        BadgeVariant::Gray
                                    };
                                    let when = fmt_datetime(note.created_at, pref.as_deref(), tz);
                                    // machine-readable form for the `<time>` wrapper.
                                    let when_iso = note.created_at.to_rfc3339();
                                    rsx! {
                                        li { key: "{key}", class: "rounded-md border border-line bg-surface-2 p-4",
                                            div { class: "flex items-center justify-between mb-2 gap-2",
                                                div { class: "flex items-center gap-2",
                                                    span { class: "font-medium text-content text-sm", "{author}" }
                                                    Badge { variant, "{label}" }
                                                }
                                                span { class: "text-xs text-muted",
                                                    time { datetime: "{when_iso}", "{when}" }
                                                }
                                            }
                                            // Notes are authored with the Markdown
                                            // composer on ticket detail, so they are
                                            // rendered, not shown as raw asterisks.
                                            crate::components::Markdown { content: note.content.clone() }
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
}

#[derive(Props, Clone, PartialEq)]
struct ContactPortalCardProps {
    contact_id: String,
    /// (prompt 012): the contact's owning Company id, used
    /// to fetch the scope-aware union of portal roles
    /// (`/contacts/companies/{company_id}/portal-roles`) so the picker
    /// sees tenant-wide + this Company's own scoped roles. `None` for
    /// an unaffiliated contact (`ContactResponse.company_id = null`);
    /// the picker falls back to the earlier tenant-wide endpoint
    /// so the operator still sees the built-in roles even though an
    /// unaffiliated contact cannot hold a Company-scoped role.
    company_id: Option<String>,
    is_portal_user: bool,
    toggling: Signal<bool>,
    on_change: EventHandler<()>,
}

/// mokosh-contact-login prompt 003: response shape from POST
/// /contacts/contacts/{id}/grant-portal-access. Mirrors the server's
/// `PortalGrantOutcome`.
///
/// (prompt 011): `portal_id` is an `Option<i64>` so the
/// deserialiser accepts both a earlier body (field absent) and a
/// newer body carrying the 9-digit numeric Portal ID assigned
/// to the Company by `ensure_portal_id`. When `None`, the card falls
/// back to the legacy slug-based setup URL.
// SPEC-7.4.8: no setup link or other credential-bearing field on this wire.
#[derive(Clone, Debug, PartialEq, Deserialize)]
struct PortalGrantOutcomeWire {
    portal_slug: String,
    #[serde(default)]
    portal_id: Option<i64>,
    /// The server used to return the setup URL (`setup_link`) so this
    /// page could copy it to the clipboard, which handed password-setup
    /// capability to anyone reading the markup. The URL is gone from
    /// the wire; this flag says whether the setup email went out so
    /// the toast can still distinguish a fresh grant from a role-only
    /// edit without rendering the token.
    #[serde(default)]
    password_email_queued: bool,
}

/// mokosh-contact-login prompt 003: one row of GET
/// /contacts/portal-roles (prompt 003) or, since prompt 012, of GET
/// /contacts/companies/{company_id}/portal-roles. Mirrors the server's
/// `PortalRoleSummary`.
///
/// (prompt 012): `company_id` distinguishes tenant-wide rows
/// (`None`) from Company-scoped rows (`Some(<uuid>)`). Absent from
/// earlier server responses; `#[serde(default)]` handles the
/// transition. `contacts_count` is likewise optional so the
/// CompanyRolesCard renders a "-" when the server has not shipped
/// the field yet.
///
/// `pub(crate)` so `pages::company_role_edit` (the partition helper +
/// its tests) can consume the same shape without a second wire copy.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub(crate) struct PortalRoleSummaryWire {
    pub(crate) id: uuid::Uuid,
    pub(crate) name: String,
    pub(crate) capabilities: Vec<String>,
    pub(crate) is_builtin: bool,
    #[serde(default)]
    pub(crate) company_id: Option<uuid::Uuid>,
    #[serde(default)]
    pub(crate) contacts_count: Option<u32>,
}

/// Whether the assign-portal-roles modal should claim "no roles
/// configured". `None` is the roles resource still pending, not an
/// empty-and-error-free resolution, so it must read false like the
/// `Err` case rather than falling through to the same `true` an
/// actually-empty catalog produces.
// SPEC-7.5.7: false while pending or failed; true only once resolved empty.
fn assign_portal_roles_no_roles_configured(
    roles_snap: &Option<Result<Vec<PortalRoleSummaryWire>, String>>,
) -> bool {
    match roles_snap {
        Some(Ok(roles)) => roles.is_empty(),
        Some(Err(_)) | None => false,
    }
}

/// the action is an invitation, not a grant of access.
///
/// What changed is the words and nothing else. The button said "Grant
/// portal access", the modal's confirm said "Grant + send email", and the
/// explanation was written from the server's side ("mints a random Company
/// slug, assigns one or more portal roles, and emails the contact a
/// magic-link setup URL"). None of that is what the MSP is doing: they are
/// inviting their customer into the portal. The copy rule is the -
/// speak as the MSP to their customer, state the fact and stop.
///
/// The open question on that issue was whether an invitation could be
/// issued WITHOUT sending an email, for a contact who is already in touch
/// another way. The answer is no, and it stays no: the setup link is a
/// 72-hour magic link and the email is the only thing that
/// carries it to the person, so an invitation that sends none leaves a
/// contact holding access they cannot reach. Nothing here is a behaviour
/// change, which is also why this card still calls the same
/// `grant-portal-access` endpoint under its new label.
/// what a portal role lets the customer DO, in their terms.
///
/// A role is stored as a capability list, and the picker showed only its name.
/// An MSP setting the portal up for the first time had no way to tell which
/// role lets a customer pay an invoice, and the obvious guess is wrong: paying
/// is gated on the `invoices:pay` CAPABILITY, not on being the company's
/// billing contact, which is a different thing with almost the same name.
///
/// Only the capabilities a customer would recognise are named, in a fixed
/// order, because the point is to answer "what will this person be able to do"
/// and not to enumerate a permission model at someone who did not ask for one.
pub(crate) const ROLE_ABILITIES: &[(&str, &str)] = &[
    ("invoices:pay", "pay invoices"),
    ("invoices:read", "see invoices"),
    ("quotes:accept", "accept quotes"),
    ("quotes:read", "see quotes"),
    ("tickets:write", "raise tickets"),
    ("tickets:comment", "reply on tickets"),
    ("tickets:read", "see tickets"),
    ("contracts:read", "see contracts"),
    ("assets:read", "see assets"),
    ("projects:read", "see projects"),
    ("kb:read", "read your knowledge base"),
];

/// How many abilities to name before summarising the rest. Four is what fits
/// on one line beside a role name at the width this picker renders at.
const ROLE_ABILITY_LIMIT: usize = 4;

/// One sentence naming what `capabilities` lets a customer do.
///
/// Empty when a role carries nothing a customer would notice, so the caller
/// renders no line rather than "Can." - the lesson applied to a
/// sentence assembled here instead of in a template.
pub(crate) fn role_summary(capabilities: &[String]) -> String {
    let named: Vec<&str> = ROLE_ABILITIES
        .iter()
        .filter(|(cap, _)| capabilities.iter().any(|held| held == cap))
        .map(|(_, phrase)| *phrase)
        .collect();
    if named.is_empty() {
        return String::new();
    }
    let shown = &named[..named.len().min(ROLE_ABILITY_LIMIT)];
    let rest = named.len() - shown.len();
    let mut list = match shown {
        [only] => (*only).to_string(),
        [head @ .., last] => format!("{} and {last}", head.join(", ")),
        [] => String::new(),
    };
    if rest > 0 {
        list = format!("{list}, and {rest} more");
    }
    format!("Can {list}.")
}

/// one access request as the server sends it.
#[derive(Clone, Debug, PartialEq, serde::Deserialize)]
struct AccessRequestWire {
    id: uuid::Uuid,
    #[serde(default)]
    area: String,
    #[serde(default)]
    note: Option<String>,
    /// `open`, `granted`, `declined` or `withdrawn`.
    #[serde(default)]
    status: String,
}

/// how one request reads on the contact record.
///
/// An open request is a question waiting on the MSP and says so; a resolved
/// one is history and is stated flatly. Kept as a pure function because the
/// distinction is the point: a list where "granted" and "waiting on you" look
/// alike is a list nobody acts on.
pub(crate) fn access_request_line(area: &str, status: &str) -> String {
    match status {
        "open" => format!("Asked to see {area}"),
        "granted" => format!("Asked to see {area} - granted"),
        "declined" => format!("Asked to see {area} - declined"),
        "withdrawn" => format!("Asked to see {area} - withdrawn"),
        other => format!("Asked to see {area} - {other}"),
    }
}

/// what this contact has asked for, and the one press
/// that answers it.
///
/// Granting from here assigns the area's role and closes the request in one
/// action on the server. The alternative it replaces is "read the mail, find
/// the contact, remember which role, edit it", where the step most likely to
/// be skipped is the one that makes anything happen for the customer.
#[component]
fn AccessRequestPanel(contact_id: String) -> Element {
    let id_for_resource = contact_id.clone();
    let mut requests = use_resource(move || {
        let id = id_for_resource.clone();
        async move {
            let _gen = crate::hooks::fetch::active_tenant_generation();
            let _roles_gen = crate::hooks::fetch::active_portal_roles_generation();
            crate::hooks::fetch::list_or_empty(
                "portal access request",
                crate::hooks::fetch::api::get_authed::<Vec<AccessRequestWire>>(&format!(
                    "/contacts/contacts/{id}/access-requests"
                ))
                .await,
            )
        }
    });
    let rows: Vec<AccessRequestWire> = requests.read_unchecked().clone().unwrap_or_default();
    let mut resolving = use_signal(|| None::<uuid::Uuid>);
    let mut error = use_signal(String::new);
    let can_mutate = crate::hooks::use_can_mutate();
    // ReadOnly staff: hide Grant/Decline; the whole panel is a mutation surface,
    // so skip it entirely when there is nothing to show without those buttons.
    let can_write = crate::hooks::use_auth().read().can_write();

    // Nothing asked for is the ordinary state and needs no words on a card
    // that is already dense.
    if rows.is_empty() || !can_write {
        return rsx! {};
    }

    rsx! {
        div { class: "space-y-2 rounded-md border border-line p-3",
            span { class: "text-xs font-medium text-content block", "Access requests" }
            if !error.read().is_empty() {
                ErrorBanner { "{error}" }
            }
            for request in rows {
                {
                    let request_id = request.id;
                    let line = access_request_line(&request.area, &request.status);
                    let note = request.note.clone().unwrap_or_default();
                    let is_open = request.status == "open";
                    let busy = *resolving.read() == Some(request_id);
                    let mut resolve = move |grant: bool| {
                        if resolving.read().is_some() {
                            return;
                        }
                        resolving.set(Some(request_id));
                        error.set(String::new());
                        spawn(async move {
                            #[cfg(feature = "app")]
                            {
                                let path = format!(
                                    "/contacts/contacts/access-requests/{request_id}/resolve"
                                );
                                match crate::hooks::fetch::api::post_authed_typed::<
                                    serde_json::Value,
                                    _,
                                >(
                                    &path, &ResolveAccessRequestBody { grant }
                                )
                                .await
                                {
                                    Ok(_) => {
                                        // The grant changed the contact's
                                        // roles, so the badges beside this
                                        // panel are stale too.
                                        crate::hooks::fetch::bump_portal_roles_generation();
                                        requests.restart();
                                    }
                                    Err(err) => error.set(format!(
                                        "Could not answer this request: {}",
                                        err.user_message()
                                    )),
                                }
                            }
                            resolving.set(None);
                        });
                    };
                    rsx! {
                        div { key: "{request_id}", class: "space-y-1",
                            p { class: "text-xs text-content", "{line}" }
                            if !note.is_empty() {
                                p { class: "text-xs text-muted", "\"{note}\"" }
                            }
                            if is_open {
                                div { class: "flex gap-2",
                                    Button {
                                        variant: ButtonVariant::Primary,
                                        loading: busy,
                                        disabled: !can_mutate || busy,
                                        onclick: move |_| resolve(true),
                                        "Grant"
                                    }
                                    Button {
                                        variant: ButtonVariant::Secondary,
                                        disabled: !can_mutate || busy,
                                        onclick: move |_| resolve(false),
                                        "Decline"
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

#[component]
fn ContactPortalCard(props: ContactPortalCardProps) -> Element {
    let contact_id = props.contact_id.clone();
    let is_portal_user = props.is_portal_user;
    let mut mutating = props.toggling;
    let on_change = props.on_change;
    let can_mutate = crate::hooks::use_can_mutate();
    // ReadOnly staff: hide Change roles / Resend / Revoke / Invite buttons.
    let can_write = crate::hooks::use_auth().read().can_write();

    // mokosh-contact-login prompt 003: fetch the tenant's portal_roles
    // + the contact's current assigned role_ids so the modal below can
    // pre-check the correct boxes.
    //
    // (prompt 012): the fetch now targets the scope-aware
    // union endpoint (`/contacts/companies/{company_id}/portal-roles`)
    // so a contact of Company X sees every role available to Company X
    // (tenant-wide + Company-X-scoped). For an unaffiliated contact
    // (`props.company_id == None`) the earlier tenant-wide endpoint
    // is used as a fallback: an unaffiliated contact cannot be granted
    // a Company-scoped role anyway (the server would reject it), so
    // showing the built-in tenant-wide trio is the useful outcome.
    //
    // Preserves the Err arm (previously `.unwrap_or_default()`) so a
    // 401/403/500 renders as "Could not load portal roles: {msg}" in
    // the modal instead of the misleading "No portal roles configured
    // yet" empty-list copy.
    let roles_company_id = props.company_id.clone();
    let roles_resource = use_resource(move || {
        let company_id = roles_company_id.clone();
        async move {
            let _gen = crate::hooks::fetch::active_tenant_generation();
            let path = match company_id.as_deref() {
                Some(cid) if !cid.is_empty() => {
                    format!("/contacts/companies/{cid}/portal-roles")
                }
                // Note the double `/contacts/`: contacts routes nest at
                // /api/v1/contacts and the tenant-wide portal-roles read
                // was registered as `.route("/contacts/portal-roles",
                // ...)` inside that nest (prompt 003), so the URL is
                // `/api/v1/contacts/contacts/portal-roles`. Missing that
                // double `contacts` was the fallback path's 404 on
                // unaffiliated contacts (contact has no company_id ->
                // scoped branch skipped -> this fallback -> single
                // contacts -> unmatched route -> 404).
                _ => "/contacts/contacts/portal-roles".to_string(),
            };
            crate::hooks::fetch::api::get_authed::<Vec<PortalRoleSummaryWire>>(&path).await
        }
    });
    let assigned_id = contact_id.clone();
    let assigned_resource = use_resource(move || {
        let id = assigned_id.clone();
        async move {
            let _gen = crate::hooks::fetch::active_tenant_generation();
            crate::hooks::fetch::list_or_empty(
                "assigned portal role",
                crate::hooks::fetch::api::get_authed::<Vec<uuid::Uuid>>(&format!(
                    "/contacts/contacts/{id}/portal-roles"
                ))
                .await,
            )
        }
    });
    let roles_snap = roles_resource.read_unchecked().clone();
    let roles: Vec<PortalRoleSummaryWire> = match &roles_snap {
        Some(Ok(v)) => v.clone(),
        _ => Vec::new(),
    };
    let roles_fetch_error: Option<String> = match &roles_snap {
        Some(Err(e)) => Some(e.to_string()),
        _ => None,
    };
    // `None` means the roles resource is still pending, not
    // that the catalog resolved empty; the modal must keep showing a
    // loading state (and the submit button disabled) rather than the
    // "no roles configured" title until the fetch actually resolves.
    let no_roles_configured = assign_portal_roles_no_roles_configured(&roles_snap);
    let assigned = assigned_resource
        .read_unchecked()
        .clone()
        .unwrap_or_default();

    // Local UI state
    let mut modal_open = use_signal(|| false);
    let mut picked: Signal<Vec<uuid::Uuid>> = use_signal(Vec::new);
    let mut error = use_signal(String::new);
    // (prompt 011): captured from the grant response so the
    // card can render "Company ID: 555556666" alongside the setup link
    // once lands. `None` when the server response pre-dates
    // the field (the card falls back to showing the slug-based setup
    // link on its own).
    let mut last_portal_id: Signal<Option<i64>> = use_signal(|| None);

    // Every time we open the modal, seed `picked` with the current
    // assignment set so the operator sees pre-checked boxes.
    let assigned_for_seed = assigned.clone();
    let open_modal = move |_| {
        picked.set(assigned_for_seed.clone());
        error.set(String::new());
        modal_open.set(true);
    };

    let submit_id = contact_id.clone();
    let submit_grant = move |_| {
        if *mutating.read() {
            return;
        }
        let ids = picked.read().clone();
        if ids.is_empty() {
            error.set("Pick at least one role.".to_string());
            return;
        }
        let id = submit_id.clone();
        mutating.set(true);
        error.set(String::new());
        spawn(async move {
            let path = format!("/contacts/contacts/{id}/grant-portal-access");
            let body = GrantPortalAccessBody { role_ids: ids };
            match crate::hooks::fetch::api::post_authed_typed::<PortalGrantOutcomeWire, _>(
                &path, &body,
            )
            .await
            {
                Ok(outcome) => {
                    // SPEC-7.4.8: the server no longer returns the setup
                    // link; it says whether the invite email went out via
                    // `password_email_queued`, which stays false on a
                    // role-only edit and is what the toast keys on.
                    let is_role_only_edit = !outcome.password_email_queued;
                    last_portal_id.set(outcome.portal_id);
                    let toast_msg = if is_role_only_edit {
                        "Portal roles updated.".to_string()
                    } else {
                        "Invitation sent.".to_string()
                    };
                    crate::hooks::toast::push_toast(
                        crate::components::AlertType::Success,
                        toast_msg,
                    );
                    // bump the roles generation so the
                    // Portal Access card's ContactRoleBadges rows
                    // (each fetching per-contact role assignments)
                    // refresh with the new set on the very next
                    // render.
                    crate::hooks::fetch::bump_portal_roles_generation();
                    modal_open.set(false);
                    on_change.call(());
                }
                Err(err) => error.set(format!("{err}")),
            }
            mutating.set(false);
        });
    };

    let resend_id = contact_id.clone();
    let resend_invite = move |_| {
        if *mutating.read() {
            return;
        }
        let id = resend_id.clone();
        mutating.set(true);
        spawn(async move {
            let path = format!("/contacts/contacts/{id}/resend-portal-invite");
            match crate::hooks::fetch::api::post_authed_no_content(&path).await {
                Ok(()) => crate::hooks::toast::push_toast(
                    crate::components::AlertType::Success,
                    "Invitation sent again.".to_string(),
                ),
                Err(err) => crate::hooks::toast::push_toast(
                    crate::components::AlertType::Error,
                    format!("Could not send the invitation again: {err}"),
                ),
            }
            mutating.set(false);
        });
    };

    let revoke_id = contact_id.clone();
    let revoke_access = move |_| {
        if *mutating.read() {
            return;
        }
        #[cfg(target_arch = "wasm32")]
        let confirmed = web_sys::window()
            .and_then(|w| {
                w.confirm_with_message(
                    "Revoke portal access? Any live sessions this contact holds will die on the next request. \
                     Their password stays on file; a future re-grant reuses it.",
                )
                .ok()
            })
            .unwrap_or(false);
        #[cfg(not(target_arch = "wasm32"))]
        let confirmed = false;
        if !confirmed {
            return;
        }
        let id = revoke_id.clone();
        mutating.set(true);
        spawn(async move {
            let path = format!("/contacts/contacts/{id}/revoke-portal-access");
            match crate::hooks::fetch::api::post_authed_no_content(&path).await {
                Ok(()) => {
                    crate::hooks::toast::push_toast(
                        crate::components::AlertType::Success,
                        "Portal access revoked.".to_string(),
                    );
                    // repaint role badges on the same
                    // render as the toast.
                    crate::hooks::fetch::bump_portal_roles_generation();
                    on_change.call(());
                }
                Err(err) => crate::hooks::toast::push_toast(
                    crate::components::AlertType::Error,
                    format!("Could not revoke: {err}"),
                ),
            }
            mutating.set(false);
        });
    };

    let assigned_role_names: Vec<String> = roles
        .iter()
        .filter(|r| assigned.iter().any(|a| a == &r.id))
        .map(|r| r.name.clone())
        .collect();

    rsx! {
        Card { title: "Portal Access",
            if is_portal_user {
                div { class: "space-y-3",
                    div { class: "flex items-center justify-between",
                        span { class: "text-sm text-muted", "Status" }
                        Badge { variant: BadgeVariant::Green, "Granted" }
                    }
                    if !assigned_role_names.is_empty() {
                        div {
                            span { class: "text-xs text-muted block mb-1", "Roles" }
                            div { class: "flex flex-wrap gap-1",
                                for name in assigned_role_names.iter() {
                                    Badge { key: "{name}", variant: BadgeVariant::Blue, "{name}" }
                                }
                            }
                        }
                    }
                    // (prompt 011): render the Portal ID
                    // beside the setup link so the operator can read
                    // it back to the customer over the phone. Only
                    // shown when the grant response carried a
                    // `portal_id` (newer); earlier
                    // responses fall through to the setup-link-only
                    // shape below.
                    if let Some(pid) = *last_portal_id.read() {
                        p { class: "text-xs text-muted",
                            span { class: "font-medium text-content", "Company ID: " }
                            code { class: "text-xs", "{pid}" }
                        }
                    }
                    // The setup URL used to render here as a copy-friendly
                    // `<code>` block, but the token in it was password-set
                    // capability handed to anyone reading the markup. The
                    // link now reaches the customer only through the setup
                    // email; "Resend invitation" below re-issues it if
                    // they say nothing arrived.
                    p { class: "text-xs text-muted",
                        "This contact can sign in to your client portal. The invitation link is emailed and works for 72 hours; use Resend invitation if they never received it."
                    }
                    // what this customer has asked to
                    // see. The gap this closes was invisible from here: a
                    // contact could be designated the billing contact, mailed
                    // an invoice, and be unable to open it, with nothing on
                    // this page saying so.
                    AccessRequestPanel { contact_id: contact_id.clone() }
                    if can_write {
                        div { class: "flex flex-wrap gap-2",
                            Button {
                                variant: ButtonVariant::Secondary,
                                disabled: !can_mutate || *mutating.read(),
                                title: (!can_mutate).then(|| "Can't change portal access while the server is unreachable".to_string()),
                                onclick: open_modal,
                                "Change roles"
                            }
                            Button {
                                variant: ButtonVariant::Secondary,
                                disabled: !can_mutate || *mutating.read(),
                                title: (!can_mutate).then(|| "Can't change portal access while the server is unreachable".to_string()),
                                loading: *mutating.read(),
                                onclick: resend_invite,
                                "Resend invitation"
                            }
                            Button {
                                variant: ButtonVariant::Danger,
                                disabled: !can_mutate || *mutating.read(),
                                title: (!can_mutate).then(|| "Can't change portal access while the server is unreachable".to_string()),
                                loading: *mutating.read(),
                                onclick: revoke_access,
                                "Revoke access"
                            }
                        }
                    }
                }
            } else {
                div { class: "space-y-3",
                    div { class: "flex items-center justify-between",
                        span { class: "text-sm text-muted", "Status" }
                        Badge { variant: BadgeVariant::Gray, "Not granted" }
                    }
                    if can_write {
                        p { class: "text-xs text-muted",
                            "Emails this contact an invitation to set a password and sign in to your client portal. They need an email address and a company."
                        }
                        Button {
                            variant: ButtonVariant::Primary,
                            disabled: !can_mutate || *mutating.read(),
                            // say why the button is dead, rather than
                            // leaving the operator with a control that ignores them.
                            title: (!can_mutate).then(|| "Can't change portal access while the server is unreachable".to_string()),
                            onclick: open_modal,
                            "Invite to the portal"
                        }
                    }
                }
            }

            // Role picker modal.
            if modal_open() {
                Modal {
                    open: true,
                    title: "Assign portal roles".to_string(),
                    onclose: move |_| modal_open.set(false),
                    footer: rsx! {
                        Button {
                            variant: ButtonVariant::Secondary,
                            onclick: move |_| modal_open.set(false),
                            "Cancel"
                        }
                        {
                            let disabled_title: Option<String> = no_roles_configured.then(|| {
                                if is_portal_user {
                                    "Create a portal role in Settings before assigning any."
                                } else {
                                    "Create a portal role in Settings before inviting a contact."
                                }
                                .to_string()
                            });
                            rsx! {
                                Button {
                                    variant: ButtonVariant::Primary,
                                    disabled: !can_mutate || *mutating.read() || no_roles_configured,
                                    loading: *mutating.read(),
                                    onclick: submit_grant,
                                    title: disabled_title,
                                    if is_portal_user { "Update roles" } else { "Send invitation" }
                                }
                            }
                        }
                    },
                    div { class: "space-y-4",
                        p { class: "text-xs text-muted",
                            "Pick every role this contact should hold. They get everything the picked roles allow, combined."
                        }
                        // the two things an MSP cannot work out
                        // from this screen and has to discover by experiment.
                        p { class: "text-xs text-muted",
                            "Invoice access is company-wide: a contact who can see invoices sees every invoice for their company, not only the ones addressed to them."
                        }
                        p { class: "text-xs text-muted",
                            "Paying an invoice needs a role that allows it, such as Billing Contact. That is separate from the company's billing contact, who is simply the person invoices are emailed to."
                        }
                        if roles_snap.is_none() {
                            crate::components::DetailSkeleton { rows: 2 }
                        } else if let Some(err_msg) = roles_fetch_error.as_deref() {
                            p { role: "alert", class: "text-sm text-red-600 dark:text-red-400",
                                "Could not load portal roles: {err_msg}"
                            }
                        } else if roles.is_empty() {
                            p { class: "text-sm text-muted",
                                "No portal roles configured yet. Open Settings, then Service & Asset Types, then Contact Roles to create one."
                            }
                        } else {
                            div { class: "space-y-2 max-h-64 overflow-y-auto",
                                for role in roles.iter().cloned() {
                                    {
                                        let role_id = role.id;
                                        let checked = picked.read().iter().any(|p| p == &role_id);
                                        rsx! {
                                            label { key: "{role.id}", class: "flex items-start gap-2 cursor-pointer",
                                                input {
                                                    r#type: "checkbox",
                                                    checked,
                                                    class: "mt-1",
                                                    onchange: move |evt: Event<FormData>| {
                                                        let want = evt.value() == "true" || evt.value() == "on";
                                                        let mut current = picked.read().clone();
                                                        if want {
                                                            if !current.iter().any(|c| c == &role_id) {
                                                                current.push(role_id);
                                                            }
                                                        } else {
                                                            current.retain(|c| c != &role_id);
                                                        }
                                                        picked.set(current);
                                                    },
                                                }
                                                span { class: "text-sm text-content",
                                                    span { class: "font-medium", "{role.name}" }
                                                    if role.is_builtin {
                                                        span { class: "ml-2 text-xs text-muted", "(built-in)" }
                                                    }
                                                    // (prompt 012): label
                                                    // Company-scoped rows so the
                                                    // operator can tell them apart
                                                    // from tenant-wide rows in the
                                                    // union picker.
                                                    if role.company_id.is_some() {
                                                        span { class: "ml-2 text-xs text-muted", "(Company only)" }
                                                    }
                                                    // what the role
                                                    // actually lets them do.
                                                    {
                                                        let summary = role_summary(&role.capabilities);
                                                        if summary.is_empty() {
                                                            rsx! {}
                                                        } else {
                                                            rsx! {
                                                                span { class: "block text-xs text-muted", "{summary}" }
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
                        if !error.read().is_empty() {
                            p { role: "alert", class: "text-sm text-red-600 dark:text-red-400", "{error}" }
                        }
                    }
                }
            }
        }
    }
}

/// the sidebar card that lets a contact be made the Company's
/// billing contact without granting portal access. Fetches the Company's
/// current `default_billing_contact_id` and offers a "Make billing
/// contact" button when this contact is not it; renders a static "Billing
/// contact for {company}" badge when it is. No email, no portal account.
#[derive(Props, Clone, PartialEq)]
struct BillingContactCardProps {
    contact_id: String,
    company_id: String,
    on_change: EventHandler<()>,
}

#[derive(Clone, Debug, Deserialize)]
struct CompanyBillingContactPayload {
    #[serde(default)]
    default_billing_contact_id: Option<uuid::Uuid>,
}

#[component]
fn BillingContactCard(props: BillingContactCardProps) -> Element {
    let contact_id_for_save = props.contact_id.clone();
    let company_id_for_resource = props.company_id.clone();
    let company_id_for_save = props.company_id.clone();
    let on_change = props.on_change;

    let mut company_resource = use_resource(move || {
        let cid = company_id_for_resource.clone();
        async move {
            let _gen = crate::hooks::fetch::active_tenant_generation();
            // Billing-contact state is a per-company field; a contact
            // or company write elsewhere might have changed it.
            let _gen_co = crate::hooks::fetch::active_companies_generation();
            let _gen_c = crate::hooks::fetch::active_contacts_generation();
            crate::hooks::fetch::api::get_authed::<CompanyBillingContactPayload>(&format!(
                "/contacts/companies/{cid}"
            ))
            .await
            .inspect_err(|e| tracing::warn!("billing-contact company load failed: {e}"))
            .ok()
        }
    });

    let mut saving = use_signal(|| false);
    let can_mutate = crate::hooks::use_can_mutate();
    // ReadOnly staff: hide "Make billing contact" (the card still shows the status).
    let can_write = crate::hooks::use_auth().read().can_write();
    let contact_uuid = uuid::Uuid::parse_str(&contact_id_for_save).ok();
    let (is_billing, pending, failed) =
        billing_contact_status(company_resource.read_unchecked().as_ref(), contact_uuid);

    let on_assign = move |_| {
        if *saving.read() {
            return;
        }
        let Some(cid) = contact_uuid else {
            return;
        };
        saving.set(true);
        let path = format!("/contacts/companies/{company_id_for_save}");
        spawn(async move {
            #[cfg(feature = "app")]
            {
                let body = UpdateCompanyBody {
                    default_billing_contact_id: Some(cid),
                    ..UpdateCompanyBody::default()
                };
                match crate::hooks::fetch::api::put_authed::<serde_json::Value, _>(&path, &body)
                    .await
                {
                    Ok(_) => {
                        crate::hooks::toast::push_toast(
                            crate::components::AlertType::Success,
                            "Set as the billing contact.".to_string(),
                        );
                        company_resource.restart();
                        on_change.call(());
                    }
                    Err(err) => crate::hooks::toast::push_toast(
                        crate::components::AlertType::Error,
                        format!("Could not set the billing contact: {err}"),
                    ),
                }
            }
            #[cfg(not(feature = "app"))]
            {
                let _ = (&path, cid);
            }
            saving.set(false);
        });
    };

    if pending {
        return rsx! {
            crate::components::DetailSkeleton { rows: 1 }
        };
    }

    rsx! {
        Card { title: "Billing Contact",
            if failed {
                div { class: "space-y-3",
                    ErrorBanner { "Could not load the billing contact. Try again." }
                    Button {
                        variant: ButtonVariant::Secondary,
                        onclick: move |_| { company_resource.restart(); },
                        "Retry"
                    }
                }
            } else if is_billing {
                div { class: "flex items-center justify-between",
                    span { class: "text-sm text-muted", "Status" }
                    Badge { variant: BadgeVariant::Green, "Billing contact" }
                }
                p { class: "text-xs text-muted mt-2",
                    "Invoices for this Company are addressed to this contact. No portal account is required."
                }
            } else {
                div { class: "space-y-3",
                    div { class: "flex items-center justify-between",
                        span { class: "text-sm text-muted", "Status" }
                        Badge { variant: BadgeVariant::Gray, "Not set" }
                    }
                    if can_write {
                        p { class: "text-xs text-muted",
                            "Mark this contact as the billing contact for the Company so invoices are addressed to them. No portal account is created and no email is sent."
                        }
                        Button {
                            variant: ButtonVariant::Primary,
                            disabled: !can_mutate || *saving.read(),
                            loading: *saving.read(),
                            title: (!can_mutate).then(|| "Can't change the billing contact while the server is unreachable".to_string()),
                            onclick: on_assign,
                            "Make billing contact"
                        }
                    }
                }
            }
        }
    }
}

/// names the resource's three real states before computing
/// `is_billing`, so a pending or failed fetch cannot fall through to the same
/// `false` result as "fetch resolved but the ids don't match" and render a
/// permanently-wrong "Not set" badge.
fn billing_contact_status(
    snap: Option<&Option<CompanyBillingContactPayload>>,
    contact_uuid: Option<uuid::Uuid>,
) -> (bool, bool, bool) {
    match snap {
        None => (false, true, false),
        Some(None) => (false, false, true),
        Some(Some(p)) => (p.default_billing_contact_id == contact_uuid, false, false),
    }
}

#[cfg(test)]
mod billing_contact_card_tests {
    use super::*;

    /// The save closure writes ONLY `default_billing_contact_id` on the
    /// Company and never calls a portal-grant path, so a contact with no
    /// portal account can be made the billing contact without a side
    /// effect that creates one.
    #[test]
    fn the_assign_closure_never_touches_portal_access() {
        let src = include_str!("contacts.rs");
        let start = src
            .find("fn BillingContactCard(")
            .expect("BillingContactCard is in this file");
        let end = src[start..]
            .find("\n#[cfg(test)]")
            .unwrap_or(src.len() - start);
        let body = &src[start..start + end];
        assert!(
            body.contains("default_billing_contact_id: Some(cid)"),
            "save sets default_billing_contact_id to the contact: {body}"
        );
        assert!(
            !body.contains("grant-portal-access"),
            "save never calls the portal grant path: {body}"
        );
        assert!(
            !body.contains("is_portal_user"),
            "save never flips is_portal_user: {body}"
        );
        assert!(
            !body.contains("role_ids"),
            "save never assigns a portal role: {body}"
        );
    }

    /// the pending (`None`) and failed (`Some(None)`) resource
    /// states must not be silently treated as "fetch resolved, ids don't
    /// match" - each gets its own flag so the card can't render "Not set"
    /// while loading or after a fetch error.
    #[test]
    fn billing_contact_status_names_pending_and_failed_separately() {
        let contact_uuid = uuid::Uuid::parse_str("00000000-0000-0000-0000-000000000001").unwrap();
        let other_uuid = uuid::Uuid::parse_str("00000000-0000-0000-0000-000000000002").unwrap();

        assert_eq!(
            billing_contact_status(None, Some(contact_uuid)),
            (false, true, false),
            "pending resource must not render Not set or an actionable button"
        );
        assert_eq!(
            billing_contact_status(Some(&None), Some(contact_uuid)),
            (false, false, true),
            "a failed fetch must not be reported as Not set"
        );
        assert_eq!(
            billing_contact_status(
                Some(&Some(CompanyBillingContactPayload {
                    default_billing_contact_id: Some(contact_uuid),
                })),
                Some(contact_uuid),
            ),
            (true, false, false),
            "a resolved payload matching the viewed contact is the billing contact"
        );
        assert_eq!(
            billing_contact_status(
                Some(&Some(CompanyBillingContactPayload {
                    default_billing_contact_id: Some(other_uuid),
                })),
                Some(contact_uuid),
            ),
            (false, false, false),
            "a resolved payload for a different contact is genuinely Not set"
        );
    }
}

#[cfg(test)]
mod company_type_tests {
    use super::humanize_company_type;
    use crate::modules::contacts::CompanyType;

    /// Exhaustive over the shared enum: adding a `CompanyType` variant
    /// upstream stops this compiling, so a new variant cannot silently reach
    /// the UI as a raw snake_case tag (which is how `Internal` surfaced).
    fn expected_label(variant: CompanyType) -> &'static str {
        match variant {
            CompanyType::Client => "Client",
            CompanyType::Prospect => "Prospect",
            CompanyType::Vendor => "Vendor",
            CompanyType::Partner => "Partner",
            CompanyType::Internal => "Internal",
        }
    }

    /// every `CompanyType` the shared crate can send gets a
    /// title-case label, including the added `Internal`.
    #[test]
    fn every_shared_variant_has_a_title_case_label() {
        for variant in [
            CompanyType::Client,
            CompanyType::Prospect,
            CompanyType::Vendor,
            CompanyType::Partner,
            CompanyType::Internal,
        ] {
            assert_eq!(
                humanize_company_type(variant.as_str()),
                expected_label(variant)
            );
        }
    }

    #[test]
    fn unknown_tag_falls_through_unchanged() {
        assert_eq!(humanize_company_type("franchisee"), "franchisee");
    }
}

#[cfg(test)]
mod mailing_address_tests {
    use super::format_mailing_address;
    use crate::modules::contacts::Address;

    fn address(
        line1: Option<&str>,
        line2: Option<&str>,
        city: Option<&str>,
        state: Option<&str>,
        postal: Option<&str>,
        country: Option<&str>,
    ) -> Address {
        Address {
            line1: line1.map(str::to_string),
            line2: line2.map(str::to_string),
            city: city.map(str::to_string),
            state: state.map(str::to_string),
            postal_code: postal.map(str::to_string),
            country: country.map(str::to_string),
        }
    }

    #[test]
    fn a_fully_populated_us_address_renders_three_lines() {
        let addr = address(
            Some("120 Main St"),
            Some("Suite 200"),
            Some("Fairview"),
            Some("OH"),
            Some("43990"),
            Some("US"),
        );
        assert_eq!(
            format_mailing_address(&addr),
            vec![
                "120 Main St".to_string(),
                "Suite 200".to_string(),
                "Fairview, OH 43990".to_string(),
            ],
            "country `US` is implicit on a US-shaped block"
        );
    }

    #[test]
    fn a_missing_second_line_collapses_without_a_blank_row() {
        let addr = address(
            Some("120 Main St"),
            None,
            Some("Fairview"),
            Some("OH"),
            Some("43990"),
            Some("US"),
        );
        assert_eq!(
            format_mailing_address(&addr),
            vec!["120 Main St".to_string(), "Fairview, OH 43990".to_string(),]
        );
    }

    #[test]
    fn city_state_without_a_postal_drops_the_trailing_space() {
        let addr = address(
            Some("120 Main St"),
            None,
            Some("Fairview"),
            Some("OH"),
            None,
            None,
        );
        assert_eq!(
            format_mailing_address(&addr),
            vec!["120 Main St".to_string(), "Fairview, OH".to_string()]
        );
    }

    #[test]
    fn a_city_alone_stays_one_line() {
        let addr = address(None, None, Some("Fairview"), None, None, None);
        assert_eq!(format_mailing_address(&addr), vec!["Fairview".to_string()]);
    }

    #[test]
    fn a_non_us_country_renders_a_fourth_line() {
        let addr = address(
            Some("1 King St W"),
            None,
            Some("Toronto"),
            Some("ON"),
            Some("M5H 1A1"),
            Some("CA"),
        );
        assert_eq!(
            format_mailing_address(&addr),
            vec![
                "1 King St W".to_string(),
                "Toronto, ON M5H 1A1".to_string(),
                "CA".to_string(),
            ],
            "a non-US country identifies itself under the city/state line"
        );
    }

    #[test]
    fn an_empty_address_returns_no_lines_so_the_block_hides() {
        let addr = Address::default();
        assert!(format_mailing_address(&addr).is_empty());
    }

    #[test]
    fn whitespace_only_fields_count_as_empty() {
        let addr = address(Some("   "), None, Some(""), None, None, None);
        assert!(format_mailing_address(&addr).is_empty());
    }

    #[test]
    fn country_matches_us_case_insensitively() {
        let addr = address(Some("120 Main St"), None, None, None, None, Some("us"));
        assert_eq!(
            format_mailing_address(&addr),
            vec!["120 Main St".to_string()],
            "a lowercase `us` is still implicit"
        );
    }
}

#[cfg(test)]
mod validation_tests {
    use super::{
        validate_address_text, validate_country_field, validate_name_field, validate_phone_field,
        validate_postal_field, validate_timezone_field, validate_website_field, website_probe_note,
        WebsiteProbe,
    };

    /// A reachable probe of `canonical`, with every optional signal off.
    fn reached(canonical: &str) -> WebsiteProbe {
        WebsiteProbe {
            reachable: true,
            canonical_url: Some(canonical.to_string()),
            http_redirects_to_https: false,
            www_change: "none".to_string(),
            unreachable_reason: None,
            redirect_truncated: false,
        }
    }

    #[test]
    fn name_required_and_rejects_control_chars() {
        // Trims and returns the cleaned name.
        assert_eq!(validate_name_field("  Acme Co  ").unwrap(), "Acme Co");
        // Empty / whitespace-only rejected.
        assert!(validate_name_field("").is_err());
        assert!(validate_name_field("   ").is_err());
        // Control characters rejected.
        assert!(validate_name_field("Acme\tCo").is_err());
        assert!(validate_name_field("Acme\u{0007}Co").is_err());
    }

    #[test]
    fn website_requires_http_scheme_and_rejects_dangerous() {
        // Blank -> null (Website is optional).
        assert_eq!(validate_website_field("  ").unwrap(), None);
        // Valid http/https pass through unchanged.
        assert_eq!(
            validate_website_field("https://example.com").unwrap(),
            Some("https://example.com".to_string())
        );
        assert_eq!(
            validate_website_field("http://example.com/path?q=1").unwrap(),
            Some("http://example.com/path?q=1".to_string())
        );
        // Dangerous schemes are rejected before any request.
        assert!(validate_website_field("javascript:alert(1)").is_err());
        assert!(validate_website_field("java\tscript:alert(1)").is_err());
        assert!(validate_website_field("data:text/html,<script>").is_err());
        assert!(validate_website_field("vbscript:msgbox(1)").is_err());
        // Non-http schemes are rejected; a scheme-less host is accepted and
        // normalized.
        assert!(validate_website_field("mailto:a@example.com").is_err());
        assert_eq!(
            validate_website_field("example.com").unwrap(),
            Some("https://example.com".to_string())
        );
        // Malformed http(s) URLs are rejected.
        assert!(validate_website_field("http://").is_err());
        assert!(validate_website_field("https://exa mple.com").is_err());
        // Whitespace and control characters are rejected whatever the scheme.
        assert!(validate_website_field("exa mple.com").is_err());
        assert!(validate_website_field("example\u{0007}.com").is_err());
    }

    #[test]
    fn website_normalizes_a_scheme_less_host() {
        // a bare domain gets the scheme the product wants.
        assert_eq!(
            validate_website_field("ExampleCompany.com").unwrap(),
            Some("https://ExampleCompany.com".to_string())
        );
        // Path, query and fragment survive normalization.
        assert_eq!(
            validate_website_field("example.com/path?q=1").unwrap(),
            Some("https://example.com/path?q=1".to_string())
        );
        assert_eq!(
            validate_website_field("example.com/a#frag").unwrap(),
            Some("https://example.com/a#frag".to_string())
        );
        // Trimmed before normalization, so surrounding space is not baked in.
        assert_eq!(
            validate_website_field("  example.com  ").unwrap(),
            Some("https://example.com".to_string())
        );
        // A single-label host is not a public website address.
        assert!(validate_website_field("localhost").is_err());
        assert!(validate_website_field("no-dot").is_err());
        // Empty labels and non-host characters in the authority are rejected.
        assert!(validate_website_field("example.").is_err());
        assert!(validate_website_field(".com").is_err());
        assert!(validate_website_field("user@example.com").is_err());
        // A `:` before the first `/` reads as a scheme, so a scheme-less
        // host:port is rejected rather than guessed at.
        assert!(validate_website_field("example.com:8443").is_err());
    }

    #[test]
    fn website_probe_note_reports_every_state() {
        // Nothing changed: just the address that answered.
        assert_eq!(
            website_probe_note("https://example.com", &reached("https://example.com/")),
            "Resolved to https://example.com/"
        );
        // What changed is named, so a rewritten value is never silent.
        let mut probe = reached("https://www.example.com/");
        probe.http_redirects_to_https = true;
        probe.www_change = "added".to_string();
        assert_eq!(
            website_probe_note("https://example.com", &probe),
            "Resolved to https://www.example.com/ (http redirects to https, www added)"
        );
        let mut probe = reached("https://example.com/");
        probe.www_change = "removed".to_string();
        assert_eq!(
            website_probe_note("https://www.example.com", &probe),
            "Resolved to https://example.com/ (www removed)"
        );
        // A chain the server stopped following is reported as unsettled
        // rather than presented as canonical.
        let mut probe = reached("https://www.example.com/");
        probe.redirect_truncated = true;
        assert_eq!(
            website_probe_note("https://example.com", &probe),
            "Resolved to https://www.example.com/ (site redirects again; not followed)"
        );
        // Unreachable names the cause and the value that will be saved.
        let probe = WebsiteProbe {
            reachable: false,
            canonical_url: None,
            http_redirects_to_https: false,
            www_change: "none".to_string(),
            unreachable_reason: Some("timeout".to_string()),
            redirect_truncated: false,
        };
        assert_eq!(
            website_probe_note("https://example.com", &probe),
            "Could not reach example.com (timeout). Saving as https://example.com."
        );
        // An unknown reason is passed through, never dropped.
        let probe = WebsiteProbe {
            unreachable_reason: Some("teapot".to_string()),
            ..probe
        };
        assert_eq!(
            website_probe_note("https://example.com/x", &probe),
            "Could not reach example.com (teapot). Saving as https://example.com/x."
        );
    }

    #[test]
    fn phone_normalizes_and_validates() {
        // Blank -> null.
        assert_eq!(validate_phone_field("  ", "Phone").unwrap(), None);
        // Formatted -> normalized E.164.
        assert_eq!(
            validate_phone_field("+1 (415) 555-1234", "Phone").unwrap(),
            Some("+14155551234".to_string())
        );
        // Garbage / leading zero rejected.
        assert!(validate_phone_field("not-a-phone", "Phone").is_err());
        assert!(validate_phone_field("0412 345 678", "Phone").is_err());
    }

    /// was reported as "Phone rejects 919-397-4144". The value was
    /// always valid; the message on screen was a stale one from an earlier
    /// submit that the field never cleared. This pins the value so a future
    /// change to the rule cannot make the original report true after the fact.
    #[test]
    fn reported_us_phone_is_valid() {
        assert_eq!(
            validate_phone_field("919-397-4144", "Phone").unwrap(),
            Some("9193974144".to_string())
        );
    }

    #[test]
    fn country_requires_two_letters() {
        assert_eq!(validate_country_field("").unwrap(), None);
        assert_eq!(
            validate_country_field("us").unwrap(),
            Some("US".to_string())
        );
        assert!(validate_country_field("USA").is_err());
        assert!(validate_country_field("United States").is_err());
    }

    #[test]
    fn postal_permissive_rule() {
        assert_eq!(validate_postal_field("").unwrap(), None);
        assert!(validate_postal_field("K1A 0B1").is_ok());
        assert!(validate_postal_field("90210-1234").is_ok());
        assert!(validate_postal_field("X".repeat(13).as_str()).is_err());
        assert!(validate_postal_field("12_34").is_err());
    }

    #[test]
    fn timezone_light_check() {
        assert_eq!(validate_timezone_field("").unwrap(), None);
        assert!(validate_timezone_field("America/New_York").is_ok());
        assert!(validate_timezone_field("America/New York").is_err());
        assert!(validate_timezone_field("notazone").is_err());
    }

    // the list "Role" column binds humanized `contact_type`
    // (the role classification) instead of the free-text `title`.
    #[test]
    fn contact_type_humanizes_canonical_set() {
        use super::humanize_contact_type;
        assert_eq!(humanize_contact_type("primary"), "Primary");
        assert_eq!(humanize_contact_type("technical"), "Technical");
        assert_eq!(humanize_contact_type("billing"), "Billing");
        assert_eq!(humanize_contact_type("other"), "Other");
        // Unknown / absent values pass through verbatim rather than vanishing.
        assert_eq!(humanize_contact_type("escalation"), "escalation");
        assert_eq!(humanize_contact_type(""), "");
    }

    // ---- invisible characters never reach a validator, and never
    // get stored under a name that looks clean.

    /// The reported defect: `919-397-4144` with an invisible character
    /// appended rendered identically to the valid number and was rejected with
    /// a message the user could not act on. U+202F is the other half: `.trim()`
    /// removed it, but the old hardcoded `' ' | '\t' | '\u{00A0}'` strip set
    /// did not, so it reached the E.164 check as "not a digit".
    #[test]
    fn phone_accepts_a_number_carrying_an_invisible_character() {
        for suffix in [
            "\u{200B}", "\u{FEFF}", "\u{00AD}", "\u{200E}", "\u{200C}", "\u{202F}", "\u{00A0}",
            "\u{2007}", "\u{3000}", "\u{2060}", "\u{2069}",
        ] {
            let raw = format!("919-397-4144{suffix}");
            assert_eq!(
                validate_phone_field(&raw, "Phone"),
                Ok(Some("9193974144".to_string())),
                "U+{:04X} must not reject a valid number",
                suffix.chars().next().unwrap() as u32
            );
        }
        // An interior one is stripped too, not just a trailing one.
        assert_eq!(
            validate_phone_field("919-397\u{200B}-4144", "Phone"),
            Ok(Some("9193974144".to_string()))
        );
    }

    /// Stripping the invisibles must not widen what the field accepts: an
    /// extension is still not part of an E.164 number.
    #[test]
    fn phone_still_rejects_a_genuinely_invalid_number() {
        for bad in ["919-397-4144 x12", "919-397-4144x12", "abc", "1"] {
            assert!(
                validate_phone_field(bad, "Phone").is_err(),
                "{bad} must still be rejected"
            );
        }
    }

    /// The silent half of the bug: a free-text field with no format rule
    /// accepted the invisible character and stored it, so `Acme\u{200B}` became
    /// a second company indistinguishable from `Acme` in every list, search box
    /// and picker.
    #[test]
    fn a_company_name_cannot_be_saved_with_an_invisible_character() {
        let clean = validate_name_field("Acme").expect("Acme is a valid name");
        for raw in [
            "Acme\u{200B}",
            "\u{FEFF}Acme",
            "Ac\u{00AD}me",
            "Acme\u{202F}",
            "Acme\u{00A0}",
            "Acme\u{2069}",
        ] {
            assert_eq!(
                validate_name_field(raw).as_deref(),
                Ok(clean.as_str()),
                "{raw:?} must not be storable as a name distinct from \"Acme\""
            );
        }
        // A real control character is still an error: it is not invisible in
        // the same sense, and the user can remove it.
        assert!(validate_name_field("Acme\u{0007}").is_err());
    }

    /// The same hole in the address fields, which also gated on `is_control`.
    #[test]
    fn an_address_line_accepts_a_value_carrying_an_invisible_character() {
        assert_eq!(
            validate_address_text("1 Main St\u{200B}", "Address", 255),
            Ok(())
        );
        assert!(validate_address_text("1 Main St\u{0007}", "Address", 255).is_err());
    }

    /// The structured fields all take the same route.
    #[test]
    fn the_structured_fields_strip_invisible_characters() {
        assert_eq!(
            validate_country_field("US\u{200B}"),
            Ok(Some("US".to_string()))
        );
        assert_eq!(
            validate_postal_field("27519\u{FEFF}"),
            Ok(Some("27519".to_string()))
        );
        assert_eq!(
            validate_timezone_field("America/New_York\u{200E}"),
            Ok(Some("America/New_York".to_string()))
        );
        assert_eq!(
            validate_website_field("https://example.com\u{00AD}"),
            Ok(Some("https://example.com".to_string()))
        );
    }

    /// The hand-rolled strip set that could not see U+202F is gone, and the
    /// whitespace test is `char::is_whitespace`, so a new exotic space cannot
    /// reintroduce the defect.
    #[test]
    fn the_phone_strip_set_is_not_hardcoded() {
        // The function's own body, so these needles cannot match themselves
        // further down in this test.
        let src = include_str!("contacts.rs");
        let start = src
            .find("fn validate_phone_field(")
            .expect("validate_phone_field is defined in this file");
        let rest = &src[start..];
        let body = &rest[..rest.find("\n}\n").expect("the function closes")];
        assert!(
            !body.contains(r"'\u{00A0}'"),
            "the hardcoded phone strip set must not come back"
        );
        assert!(
            body.contains("!c.is_whitespace()"),
            "validate_phone_field must strip whitespace via char::is_whitespace"
        );
    }
}

/// the picker says what a role lets a customer do.
#[cfg(test)]
mod role_summary_tests {
    use super::{role_summary, ROLE_ABILITIES, ROLE_ABILITY_LIMIT};

    fn caps(list: &[&str]) -> Vec<String> {
        list.iter().map(|c| (*c).to_string()).collect()
    }

    /// The question that started this: which role lets them pay? A role
    /// carrying `invoices:pay` has to say so in the words an MSP would use.
    #[test]
    fn a_paying_role_says_it_pays() {
        let summary = role_summary(&caps(&["invoices:read", "invoices:pay"]));
        assert!(summary.contains("pay invoices"), "{summary}");
        assert!(summary.contains("see invoices"), "{summary}");
        assert!(summary.starts_with("Can "), "{summary}");
        assert!(summary.ends_with('.'), "{summary}");
    }

    /// One ability reads as a sentence, not as a list of one.
    #[test]
    fn a_single_ability_needs_no_conjunction() {
        assert_eq!(
            role_summary(&caps(&["kb:read"])),
            "Can read your knowledge base."
        );
    }

    /// Two or more are joined so the last one reads naturally.
    #[test]
    fn several_abilities_are_joined_with_and() {
        let summary = role_summary(&caps(&["tickets:read", "tickets:write"]));
        assert_eq!(summary, "Can raise tickets and see tickets.");
    }

    /// A broad role is summarised rather than turned into a permission dump:
    /// the reader asked what this person can do, not for the model.
    #[test]
    fn a_broad_role_is_summarised() {
        let everything: Vec<String> = ROLE_ABILITIES
            .iter()
            .map(|(cap, _)| (*cap).to_string())
            .collect();
        let summary = role_summary(&everything);
        assert!(summary.contains("and 7 more"), "{summary}");
        assert_eq!(
            summary.matches(", ").count(),
            ROLE_ABILITY_LIMIT - 1,
            "only the first few are named: {summary}"
        );
    }

    /// A role carrying nothing a customer would notice renders NO line, never
    /// `Can.` - the same rule had to learn about a footer: a
    /// sentence with a hole in it is worse than no sentence.
    #[test]
    fn a_role_with_nothing_notable_says_nothing() {
        assert!(role_summary(&[]).is_empty());
        assert!(role_summary(&caps(&["settings:manage_own"])).is_empty());
    }

    /// The capability spellings are the server's. A typo here is a role that
    /// silently describes itself as doing less than it does, which is worse
    /// than saying nothing.
    #[test]
    fn the_capability_names_are_the_servers() {
        for (cap, phrase) in ROLE_ABILITIES {
            assert!(cap.contains(':'), "{cap} is not a capability name");
            assert!(!phrase.is_empty());
            assert_eq!(*phrase, phrase.trim());
            assert!(
                !phrase.starts_with("Can "),
                "{phrase} is joined into one sentence, so it must not open one"
            );
        }
        assert!(ROLE_ABILITIES.iter().any(|(c, _)| *c == "invoices:pay"));
    }
}

#[cfg(test)]
mod company_source_tests {
    use super::{COMPANY_SEARCH_HELP, FREEFORM_COMPANY_NOTE};

    /// The Country select is US-only (`country_options` offers no other
    /// choice on a fresh company), so a blank saved value must not leave
    /// the control sitting on its disabled placeholder: that reads to a
    /// screen reader as no country chosen when one is already implied.
    /// Scanned from `CompanyForm`'s own body since the signal needs a
    /// mounted form to actually observe.
    #[test]
    fn a_blank_country_initializes_to_the_only_option() {
        let src = include_str!("contacts.rs");
        let start = src
            .find("fn CompanyForm(")
            .expect("CompanyForm is defined in this file");
        let rest = &src[start..];
        let body = &rest[..rest
            .find("fn clearable_string")
            .expect("CompanyForm ends before clearable_string")];
        assert!(
            body.contains("\"US\".to_string()")
                && body.contains("let mut country = use_signal(|| {"),
            "the country signal must default a blank saved value to US"
        );
    }

    /// The read side says what the name is rather than leaving link colour as
    /// the only signal.
    #[test]
    fn read_side_note_says_it_is_not_a_record() {
        assert!(FREEFORM_COMPANY_NOTE.contains("not a company record"));
    }

    /// the help under the one company control names all three
    /// outcomes of the one interaction, because a search box that quietly
    /// creates records has to say so before it does.
    #[test]
    fn the_company_help_names_search_link_and_create() {
        let lowered = COMPANY_SEARCH_HELP.to_lowercase();
        for word in ["search", "link", "create"] {
            assert!(
                lowered.contains(word),
                "the one company control says nothing about {word}: {COMPANY_SEARCH_HELP}"
            );
        }
    }

    /// the company decision on the contact form is ONE
    /// search box, and the three affordances it replaced cannot drift back.
    ///
    /// Asserted over `ContactForm`'s own body, minus comment lines: the body
    /// because these needles are literals in this test and a whole-file scan
    /// would count them, and the filter because the paragraph above the control
    /// names every retired label, so a scan that read it would pass while the
    /// labels were back on screen. What is pinned is the count (a second picker beside the first would be two
    /// controls again for one decision) and `allow_inline_create`, which is
    /// what makes "create the company you typed" the third outcome of the one
    /// interaction rather than a separate control. The picker's own "+ New
    /// company" button needs no guard here: deleted the prop, so a
    /// form asking for it does not compile.
    #[test]
    fn the_company_control_is_one_search_box() {
        // The form's own body, so a needle below cannot match itself, minus
        // comment lines, because the paragraph above the control names every
        // retired label.
        let src = include_str!("contacts.rs");
        let start = src
            .find("fn ContactForm(")
            .expect("ContactForm is defined in this file");
        let rest = &src[start..];
        let rendered = rest[..rest.find("\n}\n").expect("the form closes")]
            .lines()
            .filter(|line| !line.trim_start().starts_with("//"))
            .collect::<Vec<_>>()
            .join("\n");
        assert_eq!(
            rendered
                .matches("crate::components::CompanyPicker {")
                .count(),
            1,
            "one company control on this page, not two"
        );
        assert!(
            rendered.contains("allow_inline_create: true,"),
            "the one box must still be able to create the company that was typed"
        );
        for retired in [
            "Add a company",
            "Link an existing company",
            "Enter a name without creating",
            "don't add a company",
        ] {
            assert!(
                !rendered.contains(retired),
                "{retired:?} is back: the decision is split across controls again"
            );
        }
    }

    /// The note describes a name the record already holds; it must not read
    /// as an invitation to enter one, because the form offers no way to.
    #[test]
    fn the_note_describes_a_stored_name_rather_than_offering_one() {
        let lowered = FREEFORM_COMPANY_NOTE.to_lowercase();
        assert!(!lowered.contains("enter"), "{FREEFORM_COMPANY_NOTE}");
        assert!(!lowered.contains("type a"), "{FREEFORM_COMPANY_NOTE}");
    }
}

/// the contact form's two repeating child collections. The rules
/// under test are the ones `docs/form-conventions.md` states for any repeating
/// child row: validate every row, exactly one primary, order preserved.
#[cfg(test)]
mod contact_child_row_tests {
    use super::{
        company_link_entries, company_rows_from_remote, extra_company_suffix, humanize_phone_type,
        mapped_phone_row_index, normalize_phone_type, phone_row_index, phone_rows_from_remote,
        primary_phone_label, validate_phone_rows, CompanyRow, ContactDetail, PhoneRow, PhoneType,
        RemoteCompanyLink, RemoteContact, RemotePhone,
    };

    fn row(phone_type: &str, number: &str, is_primary: bool) -> PhoneRow {
        PhoneRow {
            phone_type: phone_type.to_string(),
            number: number.to_string(),
            is_primary,
            ..PhoneRow::default()
        }
    }

    /// Every row is evaluated before the submit bails, so a bad row two rows
    /// down still gets its own message. No row's failure masks another's.
    #[test]
    fn every_row_is_validated_not_just_the_first() {
        let rows = [
            row("work", "not-a-phone", false),
            row("mobile", "+14155551234", false),
            row("home", "0412 345 678", false),
        ];
        let errors = validate_phone_rows(&rows).expect_err("two rows are invalid");
        assert_eq!(errors.len(), 3);
        assert!(errors[0].starts_with("Number must be a valid phone number"));
        assert!(errors[1].is_empty(), "the valid row keeps a clean slot");
        assert!(errors[2].starts_with("Number must be a valid phone number"));
    }

    /// A contact with no numbers is valid, and a row the user added and left
    /// empty is not a number rather than an error.
    #[test]
    fn no_rows_and_blank_rows_both_save() {
        let empty = validate_phone_rows(&[]).expect("valid");
        assert!(empty.entries.is_empty());
        assert!(empty.row_indexes.is_empty());
        let validated = validate_phone_rows(&[row("work", "   ", false)]).expect("valid");
        assert!(validated.entries.is_empty());
        assert!(validated.row_indexes.is_empty());
    }

    /// Exactly one entry is sent primary: the flagged row, or the first when
    /// none is flagged (which is also the own promotion rule).
    #[test]
    fn exactly_one_entry_is_primary() {
        let validated = validate_phone_rows(&[
            row("work", "+14155551234", false),
            row("mobile", "+14155559999", true),
        ])
        .expect("valid");
        assert!(!validated.entries[0].is_primary);
        assert!(validated.entries[1].is_primary);

        let promoted = validate_phone_rows(&[
            row("work", "+14155551234", false),
            row("mobile", "+14155559999", false),
        ])
        .expect("valid");
        assert!(promoted.entries[0].is_primary);
        assert!(!promoted.entries[1].is_primary);
    }

    /// Row order is the payload order, which is the `sort_order`
    /// derives from the array index, and the type/extension travel with it.
    #[test]
    fn payload_keeps_row_order_and_fields() {
        let rows = [
            PhoneRow {
                phone_type: "work".to_string(),
                number: "(415) 555-1234".to_string(),
                extension: "220".to_string(),
                is_primary: false,
                error: String::new(),
            },
            row("pager", "+14155559999", false),
        ];
        let validated = validate_phone_rows(&rows).expect("valid");
        assert_eq!(validated.entries[0].phone_type, PhoneType::Work);
        // `validate_phone_field` strips the separators and keeps what was typed.
        assert_eq!(validated.entries[0].number, "4155551234");
        assert_eq!(validated.entries[0].extension.as_deref(), Some("220"));
        // An unknown type falls back to the server's own default.
        assert_eq!(validated.entries[1].phone_type, PhoneType::Other);
        assert_eq!(validated.entries[1].extension, None);
        assert_eq!(validated.row_indexes, vec![0, 1]);
    }

    /// A 422 on `phones[0].number` must mark the UI row that produced the
    /// 0th posted entry, which with a blank row at position 0 is UI row 1.
    /// Without the index map, the error would land on the blank row the
    /// user never touched.
    #[test]
    fn mapped_phone_row_index_skips_dropped_blank_rows() {
        let rows = [
            row("work", "   ", false),
            row("mobile", "+1 415 555 0100", false),
        ];
        let validated = validate_phone_rows(&rows).expect("valid");
        assert_eq!(validated.entries.len(), 1);
        assert_eq!(validated.row_indexes, vec![1]);
        assert_eq!(
            mapped_phone_row_index("phones[0].number", &validated.row_indexes),
            Some(1),
            "a 422 on the 0th posted entry routes to the UI row that produced it",
        );
        assert_eq!(
            mapped_phone_row_index("phones[1].number", &validated.row_indexes),
            None,
            "an out-of-range server index falls through to the top-of-form banner",
        );
        assert_eq!(
            mapped_phone_row_index("first_name", &validated.row_indexes),
            None,
            "a non-phones field name is not a phone mapping",
        );
    }

    #[test]
    fn phone_types_normalize_and_humanize() {
        assert_eq!(normalize_phone_type("fax"), PhoneType::Fax);
        assert_eq!(normalize_phone_type("pager"), PhoneType::Other);
        assert_eq!(normalize_phone_type(""), PhoneType::Other);
        assert_eq!(humanize_phone_type("mobile"), "Mobile");
        // Unknown values pass through rather than vanishing.
        assert_eq!(humanize_phone_type("pager"), "pager");
    }

    /// Create and edit round-trip: the server's list reloads into the form
    /// with the same rows, types, order and primary flags.
    #[test]
    fn phone_rows_round_trip_from_the_server_list() {
        let remote = [
            RemotePhone {
                phone_type: "work".to_string(),
                number: "+14155551234".to_string(),
                extension: Some("220".to_string()),
                is_primary: false,
            },
            RemotePhone {
                phone_type: "mobile".to_string(),
                number: "+14155559999".to_string(),
                extension: None,
                is_primary: true,
            },
        ];
        let rows = phone_rows_from_remote(&remote, Some("+14155551234"), None);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].phone_type, "work");
        assert_eq!(rows[0].extension, "220");
        assert!(!rows[0].is_primary);
        assert_eq!(rows[1].phone_type, "mobile");
        assert!(rows[1].is_primary);
    }

    /// A server that predates sends no list, so the scalar mirrors
    /// seed the rows instead of the edit silently dropping the numbers.
    #[test]
    fn phone_rows_fall_back_to_the_scalar_mirrors() {
        let rows = phone_rows_from_remote(&[], Some("+14155551234"), Some("+14155559999"));
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].phone_type, "work");
        assert!(rows[0].is_primary);
        assert_eq!(rows[1].phone_type, "mobile");
        assert!(!rows[1].is_primary);
        assert!(phone_rows_from_remote(&[], None, None).is_empty());
    }

    #[test]
    fn company_rows_round_trip_and_fall_back() {
        let remote = [
            RemoteCompanyLink {
                company_id: Some(uuid::Uuid::nil()),
                company_name: Some("Acme".to_string()),
                title: Some("IT Director".to_string()),
                is_primary: true,
            },
            RemoteCompanyLink {
                company_id: Some(uuid::Uuid::max()),
                company_name: Some("Globex".to_string()),
                title: None,
                is_primary: false,
            },
        ];
        let rows = company_rows_from_remote(&remote, None, None);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].company_name, "Acme");
        assert_eq!(rows[0].title, "IT Director");
        assert!(rows[0].is_primary);
        assert_eq!(rows[1].company_name, "Globex");

        // No list: the single-company mirror seeds one row.
        let mirrored = company_rows_from_remote(&[], Some(uuid::Uuid::nil()), Some("Acme"));
        assert_eq!(mirrored.len(), 1);
        assert!(mirrored[0].is_primary);
        // A freeform-only contact links nothing, so it stays on the typed path.
        assert!(company_rows_from_remote(&[], None, Some("ExampleCo")).is_empty());
    }

    #[test]
    fn company_entries_promote_exactly_one_primary() {
        let acme = uuid::Uuid::nil();
        let globex = uuid::Uuid::max();
        let rows = [
            CompanyRow {
                company_id: acme.to_string(),
                company_name: "Acme".to_string(),
                title: "  ".to_string(),
                is_primary: false,
            },
            CompanyRow {
                company_id: globex.to_string(),
                company_name: "Globex".to_string(),
                title: "Consultant".to_string(),
                is_primary: true,
            },
        ];
        let entries = company_link_entries(&rows).expect("both ids are uuids");
        assert_eq!(entries[0].company_id, acme);
        assert!(!entries[0].is_primary);
        assert_eq!(entries[0].title, None);
        assert!(entries[1].is_primary);
        assert_eq!(entries[1].title.as_deref(), Some("Consultant"));
        assert!(company_link_entries(&[]).expect("no rows").is_empty());
    }

    /// the Primary control is hidden while a contact links one
    /// company, so nothing flags that link and the fallback is what gives the
    /// contact its primary. A contact left with a mirror and no primary link
    /// is the defect, so this is the rule that makes hiding the
    /// control safe rather than a saving of one line of UI.
    #[test]
    fn a_single_link_is_primary_without_anyone_saying_so() {
        let rows = [CompanyRow {
            company_id: uuid::Uuid::nil().to_string(),
            company_name: "Acme".to_string(),
            title: String::new(),
            is_primary: false,
        }];
        let entries = company_link_entries(&rows).expect("id is a uuid");
        assert!(entries[0].is_primary);
        // And with several, exactly one still comes back primary even when the
        // user never touched the control.
        let rows = [
            CompanyRow {
                company_id: uuid::Uuid::nil().to_string(),
                company_name: "Acme".to_string(),
                title: String::new(),
                is_primary: false,
            },
            CompanyRow {
                company_id: uuid::Uuid::max().to_string(),
                company_name: "Globex".to_string(),
                title: String::new(),
                is_primary: false,
            },
        ];
        let entries = company_link_entries(&rows).expect("ids are uuids");
        assert_eq!(entries.iter().filter(|e| e.is_primary).count(), 1);
        assert!(entries[0].is_primary, "the first link is the one promoted");
    }

    /// `ContactCompanyLinkInput::company_id` is a `Uuid`, so a row
    /// that does not carry one is refused here rather than sent as a string
    /// the server has to reject.
    #[test]
    fn a_company_row_that_is_not_a_uuid_is_refused() {
        let rows = [CompanyRow {
            company_id: "not-a-uuid".to_string(),
            company_name: "Globex".to_string(),
            title: String::new(),
            is_primary: true,
        }];
        let message = company_link_entries(&rows).expect_err("refused");
        assert!(
            message.contains("Globex"),
            "the message names the row it is about: {message}"
        );
    }

    /// The list Phone cell names the type, and the Company cell counts the
    /// links the cell does not show.
    #[test]
    fn list_cells_show_the_primary_and_the_remainder() {
        let phones = [
            RemotePhone {
                phone_type: "work".to_string(),
                number: "+19042108340".to_string(),
                extension: Some("12".to_string()),
                is_primary: false,
            },
            RemotePhone {
                phone_type: "mobile".to_string(),
                number: "9042108340".to_string(),
                extension: None,
                is_primary: true,
            },
        ];
        assert_eq!(
            primary_phone_label(&phones, ""),
            "Mobile (904) 210-8340".to_string()
        );
        // No list: the `phone` mirror still fills the column.
        assert_eq!(primary_phone_label(&[], "9042108340"), "(904) 210-8340");
        assert_eq!(primary_phone_label(&[], ""), "");
        // No flag: the first entry is what the server promoted, and the
        // extension rides along.
        assert_eq!(
            primary_phone_label(&phones[..1], ""),
            "Work +1 (904) 210-8340 ext. 12".to_string()
        );

        assert_eq!(extra_company_suffix(0), "");
        assert_eq!(extra_company_suffix(1), "");
        assert_eq!(extra_company_suffix(3), "+2");
    }

    /// names a rejected entry `phones[i].number`, so the message can
    /// land in that row's own slot instead of the form-level banner.
    #[test]
    fn server_phone_field_names_resolve_to_a_row() {
        assert_eq!(phone_row_index("phones[0].number"), Some(0));
        assert_eq!(phone_row_index("phones[12].number"), Some(12));
        assert_eq!(phone_row_index("phones[].number"), None);
        assert_eq!(phone_row_index("phone"), None);
        assert_eq!(phone_row_index("first_name"), None);
    }

    /// The DTOs carry both lists with `#[serde(default)]`, so a response from
    /// a server that predates still deserializes.
    #[test]
    fn contact_dtos_decode_without_the_child_lists() {
        let body = serde_json::json!({
            "id": "00000000-0000-0000-0000-000000000001",
            "first_name": "Ada",
            "last_name": "Lovelace",
        });
        let listed: RemoteContact = serde_json::from_value(body.clone()).expect("decodes");
        assert!(listed.phones.is_empty());
        assert!(listed.companies.is_empty());
        let detail: ContactDetail = serde_json::from_value(body).expect("decodes");
        assert!(detail.phones.is_empty());
        assert!(detail.companies.is_empty());
    }
}

/// the create/edit round trip. A contact saved with three phones
/// and two companies reloads into the form with the same rows, types, order
/// and primary flags. Exercised over the pure edges of the trip (form rows ->
/// request payload, and server response -> form rows) with the payload echoed
/// back as the server would return it.
#[cfg(test)]
mod contact_round_trip_tests {
    use super::{
        company_link_entries, company_rows_from_remote, phone_rows_from_remote,
        validate_phone_rows, CompanyRow, ContactCompanyLinkBody, ContactPhoneBody, PhoneRow,
        RemoteCompanyLink, RemotePhone,
    };

    /// Turn the request entries back into the response shape the server sends
    /// for the same contact, so the reload starts from real wire values.
    ///
    /// routed through the entry's own `Serialize`, so the round trip
    /// also pins that the keys the body writes are the keys the read structs
    /// look for.
    fn echo_phones(entries: &[ContactPhoneBody]) -> Vec<RemotePhone> {
        entries
            .iter()
            .map(|entry| {
                let e = serde_json::to_value(entry).expect("the phone entry serializes");
                RemotePhone {
                    phone_type: e["phone_type"].as_str().unwrap_or_default().to_string(),
                    number: e["number"].as_str().unwrap_or_default().to_string(),
                    extension: e["extension"].as_str().map(str::to_string),
                    is_primary: e["is_primary"].as_bool().unwrap_or_default(),
                }
            })
            .collect()
    }

    fn echo_companies(
        entries: &[ContactCompanyLinkBody],
        names: &[&str],
    ) -> Vec<RemoteCompanyLink> {
        entries
            .iter()
            .zip(names)
            .map(|(entry, name)| {
                let e = serde_json::to_value(entry).expect("the company entry serializes");
                RemoteCompanyLink {
                    company_id: e["company_id"]
                        .as_str()
                        .and_then(|id| uuid::Uuid::parse_str(id).ok()),
                    company_name: Some((*name).to_string()),
                    title: e["title"].as_str().map(str::to_string),
                    is_primary: e["is_primary"].as_bool().unwrap_or_default(),
                }
            })
            .collect()
    }

    #[test]
    fn three_phones_and_two_companies_reload_unchanged() {
        let saved_phones = vec![
            PhoneRow {
                phone_type: "work".to_string(),
                number: "+14155551234".to_string(),
                extension: "220".to_string(),
                is_primary: false,
                error: String::new(),
            },
            PhoneRow {
                phone_type: "mobile".to_string(),
                number: "+14155559999".to_string(),
                extension: String::new(),
                is_primary: true,
                error: String::new(),
            },
            PhoneRow {
                phone_type: "fax".to_string(),
                number: "+14155550000".to_string(),
                extension: String::new(),
                is_primary: false,
                error: String::new(),
            },
        ];
        let acme = uuid::Uuid::nil();
        let globex = uuid::Uuid::max();
        let saved_companies = vec![
            CompanyRow {
                company_id: acme.to_string(),
                company_name: "Acme".to_string(),
                title: "IT Director".to_string(),
                is_primary: false,
            },
            CompanyRow {
                company_id: globex.to_string(),
                company_name: "Globex".to_string(),
                title: String::new(),
                is_primary: true,
            },
        ];

        let phone_validated = validate_phone_rows(&saved_phones).expect("valid");
        let company_entries = company_link_entries(&saved_companies).expect("valid");
        assert_eq!(phone_validated.entries.len(), 3);
        assert_eq!(company_entries.len(), 2);

        // The mirrors the server derives are ignored once the lists arrive.
        let reloaded_phones = phone_rows_from_remote(
            &echo_phones(&phone_validated.entries),
            Some("+14155559999"),
            None,
        );
        assert_eq!(reloaded_phones, saved_phones);

        let reloaded_companies = company_rows_from_remote(
            &echo_companies(&company_entries, &["Acme", "Globex"]),
            Some(globex),
            Some("Globex"),
        );
        assert_eq!(reloaded_companies, saved_companies);
    }
}

/// every sort key these lists can send must be one the server
/// allow-lists, or the header renders a sort the rows never got.
#[cfg(test)]
mod sort_key_tests {
    use super::{
        company_sort_query, contact_sort_query, CompanySortKey, ContactSortKey, SortDirection,
    };
    use crate::utils::sort_keys::{COMPANY_SORT_KEYS, CONTACT_SORT_KEYS};

    #[test]
    fn every_company_sort_key_is_server_accepted() {
        for key in CompanySortKey::ALL {
            let (field, _) =
                company_sort_query(Some((*key, SortDirection::Ascending))).expect("maps to a key");
            assert!(
                COMPANY_SORT_KEYS.contains(&field),
                "`{field}` is not in the server's company sort allow-list"
            );
        }
    }

    #[test]
    fn every_contact_sort_key_is_server_accepted() {
        for key in ContactSortKey::ALL {
            let (field, _) =
                contact_sort_query(Some((*key, SortDirection::Ascending))).expect("maps to a key");
            assert!(
                CONTACT_SORT_KEYS.contains(&field),
                "`{field}` is not in the server's contact sort allow-list"
            );
        }
    }

    /// The two keys withdrew. Neither is accepted, so neither may
    /// come back as a column affordance without a server change first.
    #[test]
    fn the_withdrawn_keys_are_still_not_accepted() {
        assert!(!COMPANY_SORT_KEYS.contains(&"company_type"));
        assert!(!CONTACT_SORT_KEYS.contains(&"company_name"));
    }
}

/// archiving a company is only useful if it actually takes the
/// company out of day-to-day use, and only safe if its history stays reachable.
/// Those two pull in opposite directions at every call site that lists
/// companies, so which ones narrow to `status=active` is the decision this
/// feature rests on, and it is invisible in a rendered page.
///
/// A source scan rather than SSR: each of these is a URL built inside a
/// `use_resource` closure that only runs under the `app` feature, so no host
/// test can observe the request. What is being pinned is the classification.
#[cfg(test)]
mod archive_scope_tests {
    /// Selectors that CHOOSE a company for new work. An archived company
    /// offered here goes straight back into the state it was archived to leave.
    const MUST_NARROW: &[(&str, &str)] = &[(
        "company picker (new/edit contact, tickets, time entries)",
        include_str!("../components/company_picker.rs"),
    )];

    #[test]
    fn every_company_selector_for_new_work_asks_for_active_only() {
        for (what, src) in MUST_NARROW {
            let queries: Vec<&str> = src
                .lines()
                .filter(|l| l.contains("/contacts/companies?"))
                .collect();
            assert!(
                !queries.is_empty(),
                "{what}: expected at least one companies query; did the endpoint move?"
            );
            for q in queries {
                assert!(
                    q.contains("status=active"),
                    "{what}: a selector for new work must ask for active companies only, \
                     or archiving does not remove the company from day-to-day use. Found: {q}"
                );
            }
        }
    }

    /// The counterweight. A LIST FILTER must not narrow: an archived company's
    /// contracts and quotes still exist, and being able to look at them is the
    /// reason archiving keeps history rather than deleting it. A blanket
    /// "add status=active everywhere" sweep would break exactly this, and it
    /// would look like tightening rather than like the regression it is.
    #[test]
    fn list_filters_still_offer_archived_companies() {
        for (what, src) in [
            ("contracts list filter", include_str!("contracts.rs")),
            ("quotes list filter", include_str!("quotes.rs")),
        ] {
            let unnarrowed = src
                .lines()
                .filter(|l| l.contains("/contacts/companies?"))
                .filter(|l| !l.contains("status=active"))
                .count();
            assert!(
                unnarrowed >= 1,
                "{what}: the list filter must still offer archived companies, so their \
                 kept history is reachable; every companies query in this file narrows"
            );
        }
    }

    /// The company list's own default. Active, and the value is bound to the
    /// Select, so the default is stated on screen rather than silently applied:
    /// a user who cannot find a company they archived can see the list is
    /// filtered instead of concluding it was deleted.
    #[test]
    fn the_company_list_defaults_to_active_and_says_so() {
        const SRC: &str = include_str!("contacts.rs");
        assert!(
            SRC.contains(r#"let mut status_filter = use_signal(|| "active".to_string());"#),
            "the company list must default to active"
        );
        assert!(
            SRC.contains(r#"value: status_filter.read().clone(),"#),
            "and must bind that default to the Select, so it is visible"
        );
        assert!(
            SRC.contains(r#"SelectOption::new("", "Any status")"#),
            "and must offer a way back to the archived ones"
        );
    }

    /// The default must not read as a filter, or a brand-new tenant with no
    /// companies is told "No companies match your filters" on first load and
    /// offered a Clear filters button for filters it never set.
    #[test]
    fn the_default_status_does_not_count_as_a_filter() {
        const SRC: &str = include_str!("contacts.rs");
        assert!(
            SRC.contains(
                r#"!search_text.is_empty() || !type_text.is_empty() || status_text != "active""#
            ),
            "an empty tenant must read as \"No companies yet\", not as a filtered-out list"
        );
    }
}

/// the delete dialog's decisions, none of which a rendered snapshot
/// shows. Source scans for the same reason the other page suites use them: the
/// preview fetch and the archive PUT only run under the `app` feature.
#[cfg(test)]
mod delete_dialog_tests {
    const SRC: &str = include_str!("contacts.rs");

    /// Shipping code only, whitespace-collapsed. Excludes this module, because
    /// every assertion quotes the pattern it looks for and would match itself.
    fn code_only() -> String {
        let end = SRC
            .find("mod delete_dialog_tests")
            .expect("this module is part of this file");
        SRC[..end]
            .lines()
            .map(|l| match l.find("//") {
                Some(i) => &l[..i],
                None => l,
            })
            .collect::<Vec<_>>()
            .join(" ")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// AC1, and the defect reported. The client held an English copy
    /// of the server's blocking rules; changed them and the copy went
    /// stale, so the dialog kept warning that projects, appointments and
    /// sub-companies block a delete long after they started unlinking.
    #[test]
    fn the_dialog_holds_no_copy_of_which_tables_block() {
        let code = code_only();
        for stale in [
            "cannot be deleted; remove those first",
            "appointments or sub-companies",
        ] {
            assert!(
                !code.contains(stale),
                "the dialog must not restate the server's blocking rules: found {stale:?}"
            );
        }
        assert!(
            code.contains("deletion-preview"),
            "what blocks a delete comes from the server's preview, so the two cannot drift"
        );
    }

    /// AC8. The Statistics card cannot answer this: `open_ticket_count` filters
    /// on `closed_at IS NULL` while the delete guard counts every ticket, so a
    /// company with closed tickets and none open reads as deletable there and
    /// is then refused.
    #[test]
    fn the_counts_are_not_re_derived_from_the_statistics_card() {
        let code = code_only();
        let preview_block = {
            let start = code
                .find("let deletion_preview = use_resource")
                .expect("the preview resource exists");
            &code[start..start + 600]
        };
        assert!(
            !preview_block.contains("open_ticket_count"),
            "the preview must not be built from the page's own counts"
        );
    }

    /// AC5. A refused delete offers no gate and no Delete button.
    #[test]
    fn a_blocked_delete_withholds_the_gate() {
        let code = code_only();
        assert!(
            code.contains("let blocked = known && !preview.can_delete;"),
            "blocked follows the server's own verdict"
        );
        assert!(
            code.contains("blocked,"),
            "and is passed to the dialog, which withholds the gate and the \
             confirm button"
        );
    }

    /// AC7. The delete path never depends on the preview arriving. An unknown
    /// preview degrades to the earlier behaviour rather than blocking the
    /// dialog or disabling the delete.
    #[test]
    fn an_absent_preview_does_not_block_the_delete() {
        let code = code_only();
        assert!(
            code.contains("let known = snapshot.is_some();"),
            "the dialog distinguishes 'no preview' from 'preview says blocked'"
        );
        assert!(
            code.contains("let blocked = known && !preview.can_delete;"),
            "an absent preview is NOT blocked: without the `known &&`, a failed \
             fetch would withhold the Delete button on every company"
        );
    }

    /// AC4. Archiving is a control in the dialog, not an instruction to go and
    /// find the edit form.
    #[test]
    fn a_blocked_delete_offers_archiving_in_place() {
        let code = code_only();
        assert!(
            code.contains("status: Some(CompanyStatus::Inactive),"),
            "the alternative performs the archive itself"
        );
        assert!(
            code.contains("Archive instead"),
            "and is labelled as the alternative it is"
        );
        // The own-company refusal is not solved by archiving either, so the
        // action is withheld there rather than offered and then failing.
        assert!(
            code.contains("(blocked && !preview.is_own_company).then("),
            "archiving is not offered where it would not help"
        );
    }
}

#[cfg(test)]
mod site_wording_tests {
    const SRC: &str = include_str!("contacts.rs");

    fn code_only() -> String {
        let end = SRC
            .find("mod site_wording_tests")
            .expect("this module is part of this file");
        SRC[..end].split_whitespace().collect::<Vec<_>>().join(" ")
    }

    /// the word stays, and the card says what it means.
    ///
    /// "Site" is what ConnectWise, HaloPSA and Atera call a customer's physical
    /// location, so it is the word staff arriving from those tools already
    /// have. What it lacked was any statement of what it means, on a page that
    /// also carries a Website field.
    #[test]
    fn the_sites_card_says_what_a_site_is() {
        let code = code_only();
        let card = code
            .find("CollapsibleCard { title: \"Sites\",")
            .expect("the Sites card");
        let window = &code[card..code.len().min(card + 900)];
        assert!(
            window.contains("subtitle: \"Offices, warehouses and other addresses"),
            "the card explains the term in its header: {window}"
        );
    }

    /// An empty state is where a reader who does not know the word meets it.
    /// Saying only that there are none teaches nothing.
    #[test]
    fn the_empty_state_says_what_to_add() {
        let code = code_only();
        assert!(
            !code.contains("No sites for this company yet."),
            "the bare count-of-zero message is gone"
        );
        assert!(
            code.contains("No locations recorded yet. Add the addresses you visit or support."),
            "and says what a site is for"
        );
    }

    /// The rename was investigated and rejected: "Location" is taken by the
    /// appointment field, "Office" is wrong for a warehouse or a datacenter,
    /// and "Branch" is not a term any PSA uses. Pinned because a later reader
    /// hitting the same ambiguity will reach for the same rename, and the
    /// reasons live in the ticket rather than in the diff.
    #[test]
    fn nothing_was_renamed() {
        let code = code_only();
        for kept in [
            "CollapsibleCard { title: \"Sites\",",
            "\"New Site\"",
            "\"Edit Site\"",
            "\"Create Site\"",
        ] {
            assert!(code.contains(kept), "{kept} still says Site");
        }
        assert!(
            code.contains("\"/contacts/sites\""),
            "and the API path is untouched, because this is copy and not a contract change"
        );
    }

    /// The hint belongs where somebody is about to type an address, and only
    /// there: an edit form already has the answer filled in above it.
    #[test]
    fn the_create_form_explains_itself_once() {
        let code = code_only();
        assert!(
            code.contains(
                "if !is_edit { p { class: \"text-sm text-muted\", \
                 \"A site is an office, warehouse or other address where this company operates.\" } }"
            ),
            "the create path carries the sentence and the edit path does not"
        );
    }
}

#[cfg(test)]
mod notes_as_markdown_tests {
    use super::*;

    const SRC: &str = include_str!("contacts.rs");

    /// The shipping code with runs of whitespace collapsed, excluding this
    /// module: every assertion quotes the pattern it looks for, so a scan
    /// including its own source would match itself and pass regardless.
    fn code_only() -> String {
        let end = SRC
            .find("mod notes_as_markdown_tests")
            .expect("this module is part of this file");
        SRC[..end].split_whitespace().collect::<Vec<_>>().join(" ")
    }

    /// The trap this whole field walks into, and the reason `clearable_string`
    /// exists beside `optional_string` instead of reusing it.
    ///
    /// The server adds `notes = $n` to its UPDATE only when the request
    /// carries a value (the server pins that from the other side), so a null is
    /// "leave it alone" and not "erase it". Sent through `optional_string`, a
    /// user who selects their notes, deletes them and saves would get a
    /// success toast and find the old text still on the record.
    #[test]
    fn an_emptied_note_clears_the_record_rather_than_being_ignored() {
        assert_eq!(clearable_string(""), "");
        assert_eq!(clearable_string("   "), "");
        assert_eq!(
            optional_string(""),
            None,
            "the contrast is the point: the general helper sends null, which \
             the server reads as no change"
        );
        // A real value is trimmed and sent as itself, so nothing else changes.
        assert_eq!(clearable_string("  Renews in March.  "), "Renews in March.");
        // and the two still land as the JSON they always did, which
        // is the fact the body structs must not have changed.
        assert_eq!(
            serde_json::to_value(clearable_string("")).unwrap(),
            serde_json::json!("")
        );
        assert!(serde_json::to_value(optional_string("")).unwrap().is_null());
    }

    /// Both records edit the note in the shared editor, so the toolbar, the
    /// shortcuts and the Write/Preview/Split switcher come with it. A bare
    /// textarea would be the same syntax with none of the help, which is the
    /// state moved every other Markdown surface out of.
    #[test]
    fn both_records_edit_their_note_in_the_shared_editor() {
        let code = code_only();
        assert_eq!(
            code.matches("crate::components::MarkdownEditor {").count(),
            2,
            "one on the company form, one on the contact form"
        );
        for name in ["\"company_notes\"", "\"contact_notes\""] {
            assert!(
                code.contains(&format!(
                    "name: {name}.to_string(), label: \"Notes\".to_string(),"
                )),
                "{name} is the shared editor's field, labelled Notes"
            );
        }
        assert!(
            !code.contains("Textarea { name: \"notes\","),
            "neither note is a bare textarea"
        );
    }

    /// Both detail pages render through the shared component, which is the
    /// only path in this app from Markdown source to HTML and is already
    /// scrubbed with ammonia. Rendering here instead would mean a second
    /// sanitiser to keep in step with the first.
    #[test]
    fn both_records_render_their_note_through_the_shared_renderer() {
        let code = code_only();
        assert_eq!(
            code.matches("crate::components::Markdown { content: notes.clone() }")
                .count(),
            2,
            "one on the company detail page, one on the contact detail page"
        );
        // Hidden when there is nothing in it, so a record nobody has written
        // on does not grow a blank card.
        assert_eq!(
            code.matches("if !notes.trim().is_empty() { Card { title: \"Notes\",")
                .count(),
            2,
            "each card is gated on having something to show"
        );
    }

    /// The write path uses the clearing helper on both forms, and neither one
    /// reaches for the general optional helper for this field.
    #[test]
    fn neither_form_sends_the_note_as_a_null() {
        let code = code_only();
        assert_eq!(
            code.matches("notes: clearable_string(&notes.read()),")
                .count(),
            2,
            "the company body and the contact body"
        );
        assert!(
            !code.contains("notes: optional_string("),
            "optional_string would send null for an emptied field"
        );
    }
}

#[cfg(test)]
mod contact_notes_tests {
    use super::*;

    const SRC: &str = include_str!("contacts.rs");

    /// The shipping code with runs of whitespace collapsed, excluding this
    /// module: every assertion quotes the pattern it looks for, so a scan
    /// including its own source would match itself and pass regardless.
    fn code_only() -> String {
        let end = SRC
            .find("mod contact_notes_tests")
            .expect("this module is part of this file");
        SRC[..end].split_whitespace().collect::<Vec<_>>().join(" ")
    }

    fn note(seconds: i64, author: &str, from_contact: bool) -> ContactNote {
        ContactNote {
            id: uuid::Uuid::from_u128(seconds as u128 + 1),
            content: format!("note at {seconds}"),
            created_by_name: author.to_string(),
            created_by_contact_id: from_contact.then(|| uuid::Uuid::from_u128(99)),
            created_at: chrono::DateTime::from_timestamp(seconds, 0)
                .expect("a valid test timestamp"),
        }
    }

    /// Newest first, whatever order the pages arrived in. The feed is a
    /// conversation history, and a history that opens on the oldest line makes
    /// the reader scroll to find out what happened last.
    #[test]
    fn notes_render_newest_first() {
        let rows = vec![
            note(200, "Middle", true),
            note(100, "Oldest", true),
            note(300, "Newest", true),
        ];
        let sorted = notes_newest_first(rows);
        let names: Vec<&str> = sorted
            .iter()
            .map(|n| n.created_by_name.as_str())
            .collect::<Vec<_>>();
        assert_eq!(names, ["Newest", "Middle", "Oldest"]);
    }

    /// Each row says whether the customer or an agent wrote it, taken from the
    /// field the server sets rather than from comparing display names.
    #[test]
    fn each_note_is_labelled_customer_or_agent() {
        assert_eq!(note_origin_label(&note(1, "Dana Reed", true)), "Customer");
        assert_eq!(note_origin_label(&note(1, "Sam Agent", false)), "Agent");
    }

    /// A note whose `created_by_name` came back empty still names something, so
    /// no row renders a blank byline next to its badge.
    #[test]
    fn a_nameless_note_falls_back_to_its_origin() {
        assert_eq!(note_author_name(&note(1, "Dana Reed", true)), "Dana Reed");
        assert_eq!(note_author_name(&note(1, "  ", true)), "Customer");
        assert_eq!(note_author_name(&note(1, "", false)), "Agent");
    }

    /// The card is fed by the contact-scoped feed, through the paging helper,
    /// and it is mounted on the detail page. Without the mount the component
    /// compiles and renders nowhere.
    #[test]
    fn the_detail_page_reads_the_contact_notes_endpoint() {
        let code = code_only();
        assert!(
            code.contains("get_all_authed::<ContactNote>"),
            "the whole feed is read through the paging helper"
        );
        assert!(
            code.contains("\"/contacts/{id}/notes\""),
            "the contact-scoped notes path, not the ticket one"
        );
        assert!(
            code.contains("ContactNotesCard { notes_resource }"),
            "the card is mounted on ContactDetailPage"
        );
    }

    /// A failed read says so. `.ok()` here would render a server error as an
    /// empty history, which reads to an agent as "this contact has said
    /// nothing" - a different and unfalsifiable claim.
    #[test]
    fn a_failed_read_is_reported_and_not_flattened_into_emptiness() {
        let code = code_only();
        let start = code
            .find("get_all_authed::<ContactNote>")
            .expect("the notes read is in this file");
        let window: String = code[start..].chars().take(160).collect();
        assert!(
            !window.contains(".ok()"),
            "the notes resource keeps its Result: {window}"
        );
        assert!(
            code.contains("\"Could not load comments for this contact: {err}\""),
            "the failure renders the server's reason inline"
        );
        assert!(
            code.contains("\"This contact has not commented on any tickets yet.\""),
            "an empty feed has its own wording, distinct from the error"
        );
    }

    /// Read-only, as the endpoint is: a note belongs to a ticket, and the
    /// server offers no `POST /contacts/{id}/notes`. A composer here would be
    /// a control that cannot work.
    #[test]
    fn the_notes_card_never_writes_a_note() {
        let code = code_only();
        for helper in ["post_authed", "put_authed", "patch_authed", "delete_authed"] {
            for (idx, _) in code.match_indices(helper) {
                let window: String = code[idx..].chars().take(200).collect();
                assert!(
                    !window.contains("/notes"),
                    "{helper} must never address a notes path: {window}"
                );
            }
        }
    }
}

/// a fetch that fails says why, in the log, before the `Option` that
/// drives the empty state replaces it.
// SPEC-7.5.6: enforces no .ok()-discarded fetch Result without .inspect_err.
#[cfg(test)]
mod fetch_error_logging_tests {
    const SRC: &str = include_str!("contacts.rs");

    fn code_only() -> String {
        let end = SRC
            .find("mod fetch_error_logging_tests")
            .expect("this module is part of this file");
        SRC[..end]
            .lines()
            .map(|l| match l.find("//") {
                Some(i) => &l[..i],
                None => l,
            })
            .collect::<Vec<_>>()
            .join(" ")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// The guard, so the pattern cannot come back one resource at a time. A
    /// `.ok()` applied straight to an awaited fetch throws the server's reason
    /// away at the same statement that decides what the card renders: a 401, a
    /// 500 and a decode mismatch all arrive as the same `None` with nothing in
    /// the console to separate them.
    #[test]
    fn no_awaited_fetch_result_is_discarded_without_logging() {
        let code = code_only();
        let mut offenders = Vec::new();
        let mut cursor = 0;
        while let Some(found) = code[cursor..].find(".ok()") {
            let at = cursor + found;
            cursor = at + ".ok()".len();
            // Only an `.ok()` in the same statement as an `.await` is in
            // scope; `parse().ok()` and friends carry no server reason to
            // report, and their nearest `.await` is far away.
            let Some(awaited) = code[..at].rfind(".await") else {
                continue;
            };
            let between = &code[awaited + ".await".len()..at];
            if between.len() > 200 {
                continue;
            }
            if !between.contains("inspect_err") {
                offenders.push(format!(".await{between}.ok()"));
            }
        }
        assert!(
            offenders.is_empty(),
            "these fetches drop the error instead of logging it first: {offenders:#?}"
        );
    }
}

/// the New Contact prefill resolves its query string on the
/// desktop too, so this covers the parse against what the router hands back.
#[cfg(test)]
mod prefill_tests {
    use super::company_prefill_from;

    const COMPANY: &str = "11111111-1111-4111-8111-111111111111";

    #[test]
    fn company_prefill_comes_off_the_query_the_link_carried() {
        let p = company_prefill_from(&format!(
            "?company_id={COMPANY}&company_name=Acme%20%26%20Co"
        ));
        assert_eq!(p.id, COMPANY);
        assert_eq!(p.name, "Acme & Co");
    }

    #[test]
    fn company_prefill_is_default_without_a_usable_id() {
        assert_eq!(company_prefill_from(""), super::CompanyPrefill::default());
        assert_eq!(
            company_prefill_from("?company_id=not-a-uuid&company_name=Acme"),
            super::CompanyPrefill::default()
        );
    }
}

/// the shared-DTO contract for this page's company, contact and
/// site traffic.
///
/// `mokosh-types` derives `Deserialize` on the request DTOs and `Serialize` on
/// the response DTOs, which is the server's half of the wire and the opposite
/// of what a client needs, so neither side can cross to this one. These
/// functions are the substitute: each destructures the shared DTO exhaustively
/// and feeds the bindings into the struct this page actually sends or decodes,
/// so a field added, removed, renamed or retyped on mokosh-server fails this
/// build instead of drifting silently into a 422 in front of a user. They are
/// never called; compiling them is the whole check. Same shape as in
/// `src/pages/time.rs`.
///
/// The ticket-summary and company-industry decodes on this page are picker
/// subsets (a key and a label) and stay ungated by the audit's own rule; see
/// `docs/client-server-integration.md`.
#[cfg(test)]
mod shared_dto_tests {
    use super::*;

    #[allow(dead_code)]
    fn create_company_request_fields_are_all_considered(
        req: mokosh_types::contacts::CreateCompanyRequest,
    ) {
        let mokosh_types::contacts::CreateCompanyRequest {
            name,
            parent_company_id,
            company_type,
            status,
            industry,
            website,
            phone,
            fax,
            address,
            billing_address,
            tax_id,
            account_number,
            account_manager_id,
            sla_id,
            payment_terms,
            tax_exempt,
            custom_fields,
            tags,
            notes,
            portal_enabled,
        } = req;
        let _ = CompanyFormBody {
            name: name.clone(),
            company_type,
            status,
            industry,
            website,
            phone,
            fax,
            address: address.unwrap_or_default(),
            // sent as a string so an emptied note clears the record.
            notes: notes.unwrap_or_default(),
        };
        // The "Create this company" recovery on contact detail,
        // which has a typed name and nothing else.
        let _ = CreateCompanyFromNameBody { name };
        // Deliberately not sent by this form: the company hierarchy and
        // billing address, the tax and account identifiers, the account
        // manager, SLA and payment terms all belong to surfaces this page does
        // not own, `custom_fields` and `tags` have no editor anywhere yet, and
        // `portal_enabled` is managed per contact from the Portal Access card.
        let _ = (
            parent_company_id,
            billing_address,
            tax_id,
            account_number,
            account_manager_id,
            sla_id,
            payment_terms,
            tax_exempt,
            custom_fields,
            tags,
            portal_enabled,
        );
    }

    #[allow(dead_code)]
    fn update_company_request_fields_are_all_considered(
        req: mokosh_types::contacts::UpdateCompanyRequest,
    ) {
        let mokosh_types::contacts::UpdateCompanyRequest {
            name,
            parent_company_id,
            company_type,
            status,
            industry,
            website,
            phone,
            fax,
            address,
            billing_address,
            tax_id,
            account_number,
            default_billing_contact_id,
            default_technical_contact_id,
            account_manager_id,
            sla_id,
            default_contract_id,
            payment_terms,
            tax_exempt,
            custom_fields,
            tags,
            notes,
            portal_enabled,
            branding,
        } = req;
        // The form's PUT sends the whole record, the same bytes as its POST, so
        // the fields the update DTO wraps in `Option` are unwrapped back to the
        // create DTO's shape here.
        let _ = CompanyFormBody {
            name: name.unwrap_or_default(),
            company_type: company_type.unwrap_or_default(),
            status: status.unwrap_or_default(),
            industry,
            // `website` / `phone` / `fax` grew a second `Option`
            // layer so a PATCH can distinguish "leave alone" (`None`) from
            // "clear" (`Some(None)`) from "set" (`Some(Some(_))`). This page's
            // PUT always sends a value for all three, so both layers collapse
            // the same way `name` etc. do above.
            website: website.flatten(),
            phone: phone.flatten(),
            fax: fax.flatten(),
            address: address.unwrap_or_default(),
            notes: notes.unwrap_or_default(),
        };
        // The one-field PUTs: Archive, the billing-contact picker,
        // the tier-2 portal toggle and the branding patch.
        let _ = UpdateCompanyBody {
            status,
            default_billing_contact_id,
            portal_enabled,
            // the DTO's half is a raw merge document, so
            // the annotation below is what pins its type; the typed value this
            // page actually sends omits its `None`s to the same effect.
            branding: None,
        };
        let _branding: Option<serde_json::Value> = branding;
        // `role_ids` on the grant route. mokosh-types exports no
        // request DTO for it at the pinned server rev, so this names the shape
        // without gating it. Tracked separately.
        let _ = GrantPortalAccessBody {
            role_ids: Vec::new(),
        };
        // the resolve body. `mokosh-types` exports no DTO for it at
        // the pinned server rev either, so this names the shape the way the
        // grant body above does.
        let _ = ResolveAccessRequestBody { grant: true };
        // Deliberately not sent, for the reasons on the create request above.
        // `default_technical_contact_id` and `default_contract_id` have no
        // editor on this page either; the contract default is set from billing.
        let _ = (
            parent_company_id,
            billing_address,
            tax_id,
            account_number,
            default_technical_contact_id,
            account_manager_id,
            sla_id,
            default_contract_id,
            payment_terms,
            tax_exempt,
            custom_fields,
            tags,
        );
    }

    /// company `fax` set, clear and display, the same coverage
    /// `phone` has above. `validate_phone_field` is shared with Phone (it
    /// takes the field's label only for its error message), and
    /// `CompanyFormBody` has no `#[serde(skip_serializing_if)]` on `fax`, so a
    /// cleared field always serializes as `"fax": null`'s
    /// double-option contract, never an omitted key or an empty string.
    #[test]
    fn company_fax_sets_clears_and_serializes_like_phone() {
        assert_eq!(validate_phone_field("  ", "Fax").unwrap(), None);
        assert_eq!(
            validate_phone_field("+1 (415) 555-1234", "Fax").unwrap(),
            Some("+14155551234".to_string())
        );
        assert!(validate_phone_field("not-a-fax", "Fax").is_err());

        let cleared = CompanyFormBody {
            name: "Acme".to_string(),
            company_type: CompanyType::Client,
            status: CompanyStatus::Active,
            industry: None,
            website: None,
            phone: None,
            fax: None,
            address: Address::default(),
            notes: String::new(),
        };
        let value = serde_json::to_value(&cleared).expect("CompanyFormBody serializes");
        assert!(value["fax"].is_null());

        let set = CompanyFormBody {
            fax: Some("+14155551234".to_string()),
            ..cleared
        };
        let value = serde_json::to_value(&set).expect("CompanyFormBody serializes");
        assert_eq!(value["fax"], serde_json::json!("+14155551234"));

        // Display: `CompanyDetail` (the detail page's read site) carries
        // `fax` straight off the wire, so a value set via the API is never
        // unreadable through the SPA (the ticket's reported runtime
        // consequence).
        let detail: CompanyDetail = serde_json::from_value(serde_json::json!({
            "name": "Acme",
            "fax": "+14155551234",
        }))
        .expect("CompanyDetail decodes a fax field");
        assert_eq!(detail.fax, Some("+14155551234".to_string()));
    }

    #[allow(dead_code)]
    fn company_response_fields_this_page_reads(resp: mokosh_types::contacts::CompanyResponse) {
        let mokosh_types::contacts::CompanyResponse {
            id,
            name,
            parent_company_id,
            company_type,
            status,
            industry,
            website,
            phone,
            fax,
            address,
            account_manager_id,
            account_manager_name,
            default_billing_contact_id,
            sla_id,
            default_contract_id,
            contact_count,
            site_count,
            open_ticket_count,
            tags,
            notes,
            portal_enabled,
            portal_id,
            portal_slug,
            branding,
            created_at,
            updated_at,
        } = resp;
        let _ = RemoteCompany {
            id,
            name: name.clone(),
            // The list renders the tag, and an unknown one passes through
            // rather than failing the decode, so it is held as a `String` and
            // labelled by `humanize_company_type`.
            company_type: company_type.as_str().to_string(),
            status: status.as_str().to_string(),
            account_manager_name: account_manager_name.clone(),
            open_ticket_count,
        };
        let _ = CompanyEditPayload {
            name: name.clone(),
            company_type: company_type.as_str().to_string(),
            status: status.as_str().to_string(),
            industry: industry.clone(),
            website: website.clone(),
            phone: phone.clone(),
            fax: fax.clone(),
            address: address.clone(),
            notes: notes.clone(),
        };
        let _ = CompanyDetail {
            name,
            default_billing_contact_id,
            company_type: company_type.as_str().to_string(),
            status: status.as_str().to_string(),
            industry,
            website,
            phone,
            fax,
            address,
            account_manager_name,
            notes,
            contact_count,
            site_count,
            open_ticket_count,
            portal_enabled,
            portal_id,
            portal_slug,
            // the page's own mirror of the wire shape, held in
            // `hooks::branding` while the client still shadows these types.
            branding: crate::hooks::branding::CompanyBranding::default(),
        };
        let _branding: mokosh_types::contacts::CompanyBranding = branding;
        // The id of the company the "Create this company" recovery just made.
        let _ = CreatedCompanyRef { id };
        // Carried by the response and not rendered here: the company hierarchy,
        // the account manager's and SLA's ids (the joined name is what the page
        // shows), the default contract (a billing surface), the tag list (no
        // editor yet) and the timestamps. The portal trio and the branding
        // ARE read, on `CompanyDetail` above.
        let _ = (
            parent_company_id,
            account_manager_id,
            sla_id,
            default_contract_id,
            tags,
            created_at,
            updated_at,
        );
    }

    #[allow(dead_code)]
    fn create_contact_request_fields_are_all_considered(
        req: mokosh_types::contacts::CreateContactRequest,
    ) {
        let mokosh_types::contacts::CreateContactRequest {
            company_id,
            company_name,
            first_name,
            last_name,
            email,
            phone,
            mobile,
            fax,
            title,
            department,
            contact_type,
            preferred_contact_method,
            timezone,
            custom_fields,
            tags,
            notes,
            create_portal_access,
            phones,
            companies,
        } = req;
        let _ = ContactFormBody {
            first_name,
            last_name,
            email,
            title,
            department,
            contact_type,
            // Both lists are sent, built from the form's own rows. The
            // annotations below are what pin the DTO's element types, because
            // `ContactPhoneBody` and `ContactCompanyLinkBody` are pinned by
            // their own functions rather than through this one.
            phones: Vec::new(),
            companies: Vec::new(),
            // sent as `""` rather than null when a company is
            // linked, so it clears a name an earlier save stored.
            company_name: company_name.unwrap_or_default(),
            notes: notes.unwrap_or_default(),
            // the form's create-time portal-access checkbox. Sent
            // only when it is on, hence the `Option` where the DTO has a
            // `#[serde(default)]` `bool`.
            create_portal_access: create_portal_access.then_some(true),
        };
        let _phones: Option<Vec<mokosh_types::contacts::ContactPhoneInput>> = phones;
        let _companies: Option<Vec<mokosh_types::contacts::ContactCompanyLinkInput>> = companies;
        // Deliberately not sent by this form: `company_id` is the earlier
        // single-company mirror and `companies` above is authoritative, the
        // scalar `phone` / `mobile` / `fax` are the mirrors of `phones`, and
        // the rest has no editor on this page.
        let _ = (
            company_id,
            phone,
            mobile,
            fax,
            preferred_contact_method,
            timezone,
            custom_fields,
            tags,
        );
    }

    #[allow(dead_code)]
    fn update_contact_request_fields_are_all_considered(
        req: mokosh_types::contacts::UpdateContactRequest,
    ) {
        let mokosh_types::contacts::UpdateContactRequest {
            company_id,
            company_name,
            first_name,
            last_name,
            email,
            phone,
            mobile,
            fax,
            title,
            department,
            contact_type,
            preferred_contact_method,
            timezone,
            custom_fields,
            tags,
            notes,
            status,
            is_portal_user,
            phones,
            companies,
        } = req;
        // As with the company form, the PUT sends the whole record.
        let _ = ContactFormBody {
            first_name: first_name.unwrap_or_default(),
            last_name: last_name.unwrap_or_default(),
            email,
            title,
            department,
            contact_type: contact_type.unwrap_or_default(),
            // See the create request above for why these are annotated rather
            // than fed.
            phones: Vec::new(),
            companies: Vec::new(),
            company_name: company_name.unwrap_or_default(),
            notes: notes.unwrap_or_default(),
            // `UpdateContactRequest` declares no such field, so the PUT omits
            // it. See `ContactFormBody::create_portal_access`.
            create_portal_access: None,
        };
        let _phones: Option<Vec<mokosh_types::contacts::ContactPhoneInput>> = phones;
        let _companies: Option<Vec<mokosh_types::contacts::ContactCompanyLinkInput>> = companies;
        // The one-field PUTs: the company attach on company detail, the link
        // half of "Create this company", and the portal grant /
        // revoke. Neither field is a double `Option` on the shared DTO, and
        // neither control sends an explicit null, so absent is the only "leave
        // it alone" this page needs.
        let _ = UpdateContactBody {
            company_id,
            is_portal_user,
        };
        // Deliberately not sent, for the reasons on the create request above.
        // `status` has no control on this page: a contact is archived from
        // nowhere yet, and the list filter reads it rather than writing it.
        let _ = (
            phone,
            mobile,
            fax,
            preferred_contact_method,
            timezone,
            custom_fields,
            tags,
            status,
        );
    }

    #[allow(dead_code)]
    fn contact_phone_input_fields_are_all_considered(
        req: mokosh_types::contacts::ContactPhoneInput,
    ) {
        let mokosh_types::contacts::ContactPhoneInput {
            phone_type,
            number,
            extension,
            is_primary,
        } = req;
        let _ = ContactPhoneBody {
            phone_type,
            // The DTO's `Option` is the `validate(required)` slot that names
            // the offending entry in a 422; a row with no number is dropped
            // before it reaches the body.
            number: number.unwrap_or_default(),
            extension,
            is_primary,
        };
    }

    #[allow(dead_code)]
    fn contact_company_link_input_fields_are_all_considered(
        req: mokosh_types::contacts::ContactCompanyLinkInput,
    ) {
        let mokosh_types::contacts::ContactCompanyLinkInput {
            company_id,
            title,
            is_primary,
        } = req;
        let _ = ContactCompanyLinkBody {
            company_id,
            title,
            is_primary,
        };
    }

    #[allow(dead_code)]
    fn contact_response_fields_this_page_reads(resp: mokosh_types::contacts::ContactResponse) {
        let mokosh_types::contacts::ContactResponse {
            id,
            company_id,
            company_name,
            first_name,
            last_name,
            full_name,
            email,
            phone,
            mobile,
            title,
            department,
            contact_type,
            is_portal_user,
            preferred_contact_method,
            timezone,
            tags,
            notes,
            avatar_url,
            status,
            phones,
            companies,
            imported_from,
            created_at,
            portal_role_names,
        } = resp;
        let _ = RemoteContact {
            id,
            first_name: first_name.clone(),
            last_name: last_name.clone(),
            company_id,
            company_name: company_name.clone(),
            email: email.clone(),
            phone: phone.clone(),
            // Widened: the DTO always carries a type, and the list holds it as
            // a tag so an unknown one renders rather than failing the decode.
            contact_type: Some(contact_type.as_str().to_string()),
            // the list's Portal Access column reads the same flag
            // the detail page's card does.
            is_portal_user,
            phones: Vec::new(),
            companies: Vec::new(),
            // the list's provenance badge, decoded into
            // its own struct field for field so a server rename fails here.
            imported_from: imported_from.map(|o| {
                let mokosh_types::contacts::ContactOrigin {
                    provider,
                    account_email,
                    linked,
                    deleted_in_source,
                } = o;
                crate::pages::contact_provenance::ImportedFrom {
                    provider,
                    account_email,
                    linked,
                    deleted_in_source,
                }
            }),
            portal_role_names,
        };
        let _ = ContactEditPayload {
            first_name: first_name.clone(),
            last_name: last_name.clone(),
            email: email.clone(),
            phone: phone.clone(),
            mobile: mobile.clone(),
            title: title.clone(),
            department: department.clone(),
            contact_type: contact_type.as_str().to_string(),
            notes: notes.clone(),
            company_id,
            company_name: company_name.clone(),
            phones: Vec::new(),
            companies: Vec::new(),
        };
        let _ = ContactDetail {
            first_name,
            last_name,
            email,
            phone,
            mobile,
            title,
            department,
            contact_type: contact_type.as_str().to_string(),
            notes,
            is_portal_user,
            company_id,
            company_name,
            phones: Vec::new(),
            companies: Vec::new(),
        };
        // Carried by the response and not read here: the joined full name (the
        // page formats its own from the two halves), the preferred method,
        // time zone, tags and avatar have no surface on this page, `status` is
        // read through the list's own filter, and the timestamp is unused.
        let _ = (
            full_name,
            preferred_contact_method,
            timezone,
            tags,
            avatar_url,
            status,
            created_at,
        );
        // The two child lists above are decoded by their own structs; the
        // annotations pin the DTO's element types for the fields.
        let _phones: Vec<mokosh_types::contacts::ContactPhone> = phones;
        let _companies: Vec<mokosh_types::contacts::ContactCompanyLink> = companies;
    }

    #[allow(dead_code)]
    fn contact_phone_fields_this_page_reads(resp: mokosh_types::contacts::ContactPhone) {
        let mokosh_types::contacts::ContactPhone {
            id,
            phone_type,
            number,
            extension,
            is_primary,
            sort_order,
        } = resp;
        let _ = RemotePhone {
            phone_type: phone_type.as_str().to_string(),
            number,
            extension,
            is_primary,
        };
        // The array already arrives in `sort_order`, so the page keeps the
        // server's order rather than re-deriving it, and the row's own id is
        // never sent back: replaces the list wholesale.
        let _ = (id, sort_order);
    }

    #[allow(dead_code)]
    fn contact_company_link_fields_this_page_reads(
        resp: mokosh_types::contacts::ContactCompanyLink,
    ) {
        let mokosh_types::contacts::ContactCompanyLink {
            company_id,
            company_name,
            title,
            is_primary,
        } = resp;
        let _ = RemoteCompanyLink {
            // Widened: a link always names a company, and the form drops a row
            // whose id it cannot read rather than failing the whole decode.
            company_id: Some(company_id),
            company_name,
            title,
            is_primary,
        };
    }

    #[allow(dead_code)]
    fn create_site_request_fields_are_all_considered(
        req: mokosh_types::contacts::CreateSiteRequest,
    ) {
        let mokosh_types::contacts::CreateSiteRequest {
            company_id,
            name,
            address,
            phone,
            is_primary,
            timezone,
            notes,
            latitude,
            longitude,
        } = req;
        let _ = SiteFormBody {
            company_id,
            name,
            address: address.unwrap_or_default(),
            phone,
            is_primary,
            timezone,
        };
        // Deliberately not sent: the site modal has no note field and no map,
        // and a null latitude/longitude would clear coordinates the server may
        // have geocoded.
        let _ = (notes, latitude, longitude);
    }

    #[allow(dead_code)]
    fn update_site_request_fields_are_all_considered(
        req: mokosh_types::contacts::UpdateSiteRequest,
        company_id: uuid::Uuid,
    ) {
        let mokosh_types::contacts::UpdateSiteRequest {
            name,
            address,
            phone,
            is_primary,
            timezone,
            notes,
            latitude,
            longitude,
        } = req;
        // `UpdateSiteRequest` has no `company_id`; the modal sends one anyway
        // because the same body serves its POST, and the server ignores it on
        // the PUT. It is a parameter here rather than a binding for exactly
        // that reason, which is also why the create request above is what pins
        // its type.
        let _ = SiteFormBody {
            company_id,
            name: name.unwrap_or_default(),
            address: address.unwrap_or_default(),
            // see the `website` / `phone` comment on the company
            // form body above; this modal's PUT always sends a value too.
            phone: phone.flatten(),
            is_primary: is_primary.unwrap_or_default(),
            timezone,
        };
        let _ = (notes, latitude, longitude);
    }

    #[allow(dead_code)]
    fn site_response_fields_this_page_reads(resp: mokosh_types::contacts::SiteResponse) {
        let mokosh_types::contacts::SiteResponse {
            id,
            company_id,
            company_name,
            name,
            address,
            phone,
            is_primary,
            timezone,
            created_at,
        } = resp;
        let _ = SiteSummary {
            id,
            name,
            address,
            is_primary,
            phone,
            // Widened: the DTO always carries a zone, and a server that sends
            // none still decodes into the modal's blank field.
            timezone: Some(timezone),
        };
        // The card is already scoped to one company, and the row carries no
        // created date.
        let _ = (company_id, company_name, created_at);
    }

    #[allow(dead_code)]
    fn address_fields_are_all_considered(address: Address) {
        let Address {
            line1,
            line2,
            city,
            state,
            postal_code,
            country,
        } = address;
        // The shared `Address` is what both write paths and both read paths
        // use, so this states the six keys the form owns rather than mapping
        // them onto a copy.
        let _ = Address {
            line1,
            line2,
            city,
            state,
            postal_code,
            country,
        };
    }
}

/// the two facts the gate rests on, enforced rather than reviewed.
///
/// A source scan for the same reason the other suites on this page use one:
/// every write here runs inside a `#[cfg(feature = "app")]` block that no host
/// test can reach, so what is being pinned is the shape of the code rather than
/// a rendered result.
#[cfg(test)]
mod access_request_tests {
    use super::access_request_line;

    /// An open request is a question waiting on the MSP; a resolved one is
    /// history. A list where the two read alike is a list nobody acts on.
    #[test]
    fn an_open_request_reads_differently_from_a_resolved_one() {
        assert_eq!(
            access_request_line("invoices", "open"),
            "Asked to see invoices"
        );
        assert_eq!(
            access_request_line("invoices", "granted"),
            "Asked to see invoices - granted"
        );
        assert_eq!(
            access_request_line("tickets", "declined"),
            "Asked to see tickets - declined"
        );
    }

    /// A status this build does not know is shown as it came rather than
    /// silently read as one of the ones it does know.
    #[test]
    fn an_unknown_status_is_shown_rather_than_guessed() {
        let line = access_request_line("quotes", "escalated");
        assert!(line.contains("escalated"), "{line}");
    }
}

// SPEC-7.4.5: enforces no serde_json::json! request body literal and every
// *Body struct destructured against its DTO, over the shipping file.
#[cfg(test)]
mod shared_dto_guard_tests {
    const SRC: &str = include_str!("contacts.rs");

    /// The shipping half of this file: everything before the first test module.
    /// Excluding the tests is the point, since they legitimately build `json!`
    /// fixtures and name every body struct. Matched on the module, not on the
    /// bare attribute, which also sits on a `#[cfg(test)] const` in shipping
    /// code well above the first suite.
    fn shipping_code() -> &'static str {
        let end = SRC
            .find("#[cfg(test)]\nmod ")
            .expect("this file carries test modules");
        &SRC[..end]
    }

    /// Nothing this page sends is a hand-built JSON literal any more. A body
    /// built that way compiles clean against any DTO, which is the whole defect
    /// exists to close, so its return is a failure rather than a
    /// review note.
    #[test]
    fn no_request_body_is_a_json_literal() {
        let hits: Vec<&str> = shipping_code()
            .lines()
            .filter(|l| l.contains("serde_json::json!"))
            .collect();
        assert!(
            hits.is_empty(),
            "a request body is being built as a JSON literal again: {hits:?}"
        );
    }

    /// Every `*Body` struct this page declares is named by a destructuring
    /// function, so a new write cannot be added ungated.
    #[test]
    fn every_body_struct_is_destructured_against_its_dto() {
        let contract = {
            let start = SRC
                .find("mod shared_dto_tests {")
                .expect("the contract module is part of this file");
            &SRC[start..]
        };
        let declared: Vec<&str> = shipping_code()
            .lines()
            .filter_map(|l| l.trim().strip_prefix("struct "))
            .filter_map(|l| l.split_whitespace().next())
            .filter(|name| name.ends_with("Body"))
            .collect();
        assert!(
            declared.len() >= 8,
            "expected every request body on this page; found {declared:?}"
        );
        for name in declared {
            assert!(
                contract.contains(&format!("let _ = {name} {{")),
                "{name} is sent but no function feeds it from a shared DTO"
            );
        }
    }

    /// the company read gate binds `default_billing_contact_id` off
    /// the response rather than feeding the detail struct a literal. A
    /// placeholder here compiles clean and silently puts the Billing Contact
    /// card back to reading "not set" for every company, which is
    /// exactly the defect that survived unnoticed until the gate was written.
    ///
    /// It WAS a placeholder for one commit: `CompanyResponse` did not declare
    /// the field at the server revision this branch pinned before the server's
    /// own merge of `main` into `mokosh-contact-login`. The exhaustive
    /// destructuring in that gate is what forced it back the moment the pin
    /// moved, which is the whole reason the gate destructures rather than
    /// reading the fields it wants.
    #[test]
    fn the_company_read_gate_binds_the_billing_contact() {
        let start = SRC
            .find("fn company_response_fields_this_page_reads(")
            .expect("the company read gate is part of this file");
        let gate = &SRC[start..];
        let end = gate
            .find("\n    #[allow(dead_code)]")
            .expect("another gate follows it");
        let gate = &gate[..end];
        assert!(
            gate.contains("\n            default_billing_contact_id,\n"),
            "the company read gate no longer binds default_billing_contact_id from the response"
        );
        assert!(
            !gate.contains("default_billing_contact_id:"),
            "the company read gate is feeding default_billing_contact_id a literal again"
        );
    }
}

/// mokosh-server locks `first_name`/`last_name` on the same
/// footing as the 5 fields already marked (`email`, `phones`, `title`,
/// `department`, `company_name`), so the header needs the same `LockMarker`.
#[cfg(test)]
mod name_lock_marker_tests {
    const SRC: &str = include_str!("contacts.rs");

    #[test]
    fn the_name_lock_flag_checks_both_name_fields() {
        assert!(
            SRC.contains(r#"p.is_locked("first_name") || p.is_locked("last_name")"#),
            "name_locked no longer checks both first_name and last_name"
        );
    }

    #[test]
    fn the_header_slot_renders_a_lock_marker_beside_the_name() {
        let start = SRC
            .find("title_slot: matches!(*snap, Some(Some(_)))")
            .expect("the PageHeader title_slot is part of this file");
        let end = start
            + SRC[start..]
                .find("breadcrumbs:")
                .expect("breadcrumbs follows the slot");
        let slot = &SRC[start..end];
        assert!(
            slot.contains("LockMarker { locked: name_locked }"),
            "the header title_slot no longer renders the name's LockMarker"
        );
    }
}

#[cfg(test)]
mod portal_role_modal_tests {
    const SRC: &str = include_str!("contacts.rs");

    /// Both portal-role modals disable their primary action when the role
    /// catalog is empty: the modal body already tells the operator to
    /// create one in Settings, and keeping the button clickable surfaces
    /// a confusing "Pick at least one role" validation on a form that
    /// cannot pick anything. Encoded as a source-scan over the two
    /// `disabled:` conditions, so a future refactor cannot regress one.
    #[test]
    fn both_role_pickers_disable_submit_when_no_roles_configured() {
        let save_marker = r#"disabled: saving() || no_roles_configured,"#;
        assert!(
            SRC.contains(save_marker),
            "the \"Save\" button on the role-editor modal no longer disables \
             on an empty role catalog ({save_marker})",
        );

        let grant_marker = r#"disabled: !can_mutate || *mutating.read() || no_roles_configured,"#;
        assert!(
            SRC.contains(grant_marker),
            "the \"Send invitation\" / \"Update roles\" button on the \
             assign-portal-roles modal no longer disables on an empty role \
             catalog ({grant_marker})",
        );
    }

    /// The `no_roles_configured` flag is derived from the SAME list the
    /// empty-state copy renders from. If a future edit drifts one, the
    /// button and the body disagree about whether anything can be
    /// picked, which is exactly the shape this fix closed.
    #[test]
    fn no_roles_configured_reads_the_rendered_role_list() {
        assert!(
            SRC.contains("let no_roles_configured = all_roles.is_empty();"),
            "the role-editor derives `no_roles_configured` from a different \
             list than the one it renders",
        );
        assert!(
            SRC.contains(
                "let no_roles_configured = assign_portal_roles_no_roles_configured(&roles_snap);"
            ),
            "the assign-portal-roles modal derives `no_roles_configured` \
             from a different list than the one it renders",
        );
    }

    /// a pending roles resource (`None`) is not the same as an
    /// empty, error-free resolution. Until the fetch resolves, the modal
    /// must not claim "no roles configured".
    #[test]
    fn no_roles_configured_is_false_while_roles_resource_is_pending() {
        assert!(!super::assign_portal_roles_no_roles_configured(&None));
    }

    #[test]
    fn no_roles_configured_is_true_once_resolved_empty() {
        assert!(super::assign_portal_roles_no_roles_configured(&Some(Ok(
            Vec::new()
        ))));
    }

    #[test]
    fn no_roles_configured_is_false_on_fetch_error() {
        assert!(!super::assign_portal_roles_no_roles_configured(&Some(Err(
            "boom".to_string()
        ))));
    }
}

#[cfg(test)]
mod contact_detail_heading_order_tests {
    const SRC: &str = include_str!("contacts.rs");

    /// The loaded branch of `ContactDetailPage` renders its first `Card`
    /// (an `h3`, via `ContactTicketsCard`) right after `PageHeader`'s own
    /// `h1`. Without an `h2` between them, a screen-reader user navigating
    /// by heading level sees a skipped level, the same bug the branding
    /// pages had.
    #[test]
    fn the_loaded_branch_has_an_h2_before_its_first_card() {
        let page_start = SRC
            .find("pub fn ContactDetailPage(")
            .expect("the ContactDetailPage function");
        let page_end = SRC
            .find("fn humanize_contact_type(")
            .expect("the function right after ContactDetailPage's definitions");
        let body = &SRC[page_start..page_end];

        let h1 = body
            .find("PageHeader {")
            .expect("the page's PageHeader (h1)");
        let h2 = body[h1..]
            .find("h2 {")
            .map(|i| h1 + i)
            .expect("an h2 between PageHeader and the first Card");
        let card = body[h1..]
            .find("ContactTicketsCard {")
            .map(|i| h1 + i)
            .expect("the first Card the loaded branch renders");
        assert!(
            h1 < h2 && h2 < card,
            "expected PageHeader -> h2 -> ContactTicketsCard, got \
             PageHeader@{h1} h2@{h2} ContactTicketsCard@{card}"
        );
    }
}

/// The New Contact form checks for an existing contact of the picked
/// company before POSTing, and on a 409 reads `existing_contact_id` off the
/// error body to fetch that one contact directly, falling back to the
/// same pre-POST check only when the 409 did not carry the field.
#[cfg(test)]
mod duplicate_save_guard_tests {
    const SRC: &str = include_str!("contacts.rs");

    #[test]
    fn handle_submit_checks_for_an_existing_match_before_posting() {
        assert!(
            SRC.contains("find_existing_contact(company_id, &body).await"),
            "the Create submit path no longer checks for an existing \
             contact before POSTing",
        );
        assert!(
            SRC.contains("duplicate_match.set(Some(found));"),
            "a matched duplicate no longer surfaces the \"Use existing\" prompt",
        );
    }

    #[test]
    fn a_409_re_runs_the_duplicate_lookup() {
        let start = SRC
            .find("async fn submit_contact_mutation(")
            .expect("submit_contact_mutation is still a free fn in this file");
        let body = &SRC[start..];
        assert!(
            body.contains("err.status_code() == Some(409)"),
            "submit_contact_mutation no longer distinguishes a 409 from \
             any other failed save",
        );
    }

    /// Parity: a 409 reads `existing_contact_id` off the error
    /// body and fetches that contact directly, instead of only re-running
    /// the page-capped company lookup `find_existing_contact` uses.
    #[test]
    fn a_409_reads_existing_contact_id_off_the_error_body_before_falling_back() {
        let start = SRC
            .find("async fn submit_contact_mutation(")
            .expect("submit_contact_mutation is still a free fn in this file");
        let body = &SRC[start..];
        let id_pos = body.find("err.existing_contact_id()").expect(
            "submit_contact_mutation's 409 branch no longer reads \
                 existing_contact_id off the error body",
        );
        let fallback_pos = body
            .find("find_existing_contact(company_id, &body).await")
            .expect("the 409 branch's find_existing_contact fallback is gone");
        assert!(
            id_pos < fallback_pos,
            "existing_contact_id must be tried before the page-capped \
             find_existing_contact fallback",
        );
    }

    #[test]
    fn the_company_form_checks_for_an_existing_match_before_posting() {
        assert!(
            SRC.contains("find_existing_company(&body.name).await"),
            "the New Company form's Create submit path no longer checks \
             for an existing company before POSTing",
        );
        assert!(
            SRC.contains("\"Use existing company?\""),
            "a matched duplicate company no longer surfaces the \"Use \
             existing\" prompt",
        );
    }
}
