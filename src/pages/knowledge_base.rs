//! Knowledge base pages.
//!
//! Wired to the mokosh-server KB module:
//!   - `GET/POST  /api/v1/kb/categories`
//!   - `PUT/DELETE /api/v1/kb/categories/{id}`
//!   - `GET/POST  /api/v1/kb/articles` (filters: `category_id`, `q`,
//!     `status`, `visibility`; paginated `{ data, meta: { total } }`)
//!   - `GET/PUT/DELETE /api/v1/kb/articles/{id}`
//!   - `GET  /api/v1/kb/articles/{id}/versions`
//!   - `POST /api/v1/kb/articles/{id}/versions/{n}/restore`
//!   - `POST /api/v1/kb/articles/{id}/helpful` and `/not_helpful`
//!
//! A `client_specific` article carries a company scope (`company_ids`): the
//! article form submits it, the edit form reads it back and resolves the ids
//! to names through one batched `GET /contacts/companies` call (used to be
//! one `GET /contacts/companies/{id}` per scoped company), and the detail
//! page and list badge show what an article is scoped to.
//!
//! Structure and conventions mirror `crate::pages::contacts`: every
//! list/detail view reads `active_tenant_generation()` inside its
//! `use_resource` closure so an org switch / token swap re-fetches, the
//! string-returning `*_authed` API helpers carry the bearer token, and
//! loading / empty / error states match the contacts pages.

// SPEC-12.7.1: the endpoints this file calls are listed there
use chrono::{DateTime, Utc};
use dioxus::prelude::*;

use crate::components::{
    kb_article_status_badge, use_page_title, Badge, BadgeVariant, Button, ButtonSize,
    ButtonVariant, Card, ChevronRightIcon, CollapsibleRail, ConfirmDialog, ContextualHelpLink,
    DataTable, ErrorBanner, IconSize, LinkButton, Modal, ModalSize, PageHeader, PencilIcon,
    PlusIcon, RailSide, SearchInput, Select, SelectOption, Table, TableBody, TableCell, TableEmpty,
    TableHead, TableHeader, TableLoading, TableRow, TrashIcon,
};
use crate::modules::kb::{
    ArticleMeasuredDuration, CreateKbArticleRequest, CreateKbCategoryRequest, KbArticle,
    KbArticleFeedback, KbArticleTicket, KbArticleVersion, KbAttachmentResponse, KbCategory,
    KbTemplateVariable, RenderKbArticleRequest, RenderKbArticleResponse, TopTicketDrivingArticle,
    UpdateKbArticleRequest, UpdateKbCategoryRequest,
};
use crate::utils::url::urlencoding_minimal;
use crate::utils::{FormGuard, Paginated, Rule};
use crate::Route;

/// Rows per page for the article list (mirrors contacts `PER_PAGE`).
// SPEC-12.3.1: list page size
const PER_PAGE: usize = 25;

/// The id of the body's source field. `MarkdownEditor` renders it as the
/// `Textarea`'s `id` and derives the preview box's id from it, so
/// this is the one identity the page has to name.
const KB_SOURCE_ID: &str = "content";

/// How many recent articles the home page surfaces.
// SPEC-12.3.1, SPEC-12.1.1: recent-articles cap
const RECENT_LIMIT: usize = 5;

/// Client-side `maxlength` caps for the article form's text fields, mirroring
/// the server's KB article column limits so over-long input is blocked at the
/// field rather than failing as an opaque 422. The slug column is
/// `length(min = 1, max = 255)` (see [`slugify`]); title and summary share the
/// 255-char varchar cap; the body is a large TEXT column, capped here only to
/// stop an absurd paste. The server stays the source of truth.
// SPEC-12.3.1: the *_MAX caps below mirror server column limits
const TITLE_MAX: usize = 255;
const SLUG_MAX: usize = 255;
const SUMMARY_MAX: usize = 255;
const BODY_MAX: usize = 100_000;

/// Per-tag character cap. Tags render as inline chips and feed the tag
/// taxonomy (search/filter), so a single tag longer than this is almost
/// certainly garbage.
// SPEC-12.3.1: per-tag cap
const TAG_MAX: usize = 50;

/// Split a comma-separated tag string into clean tags: strip markup (`<`/`>`)
/// and control characters, trim, cap each tag at [`TAG_MAX`] characters, and
/// drop empties. Mirrors the issue's "tags are length-capped and stripped of
/// markup/control characters" requirement so junk like `<script>` or an
/// unbounded blob never reaches the tag taxonomy.
///
/// `is_control` is true only for `Cc`, so an invisible `Cf` character used
/// to survive and split one tag into two that render identically.
/// `clean_strict` removes those before this filter runs.
// SPEC-12.3.2: tag cleaning
fn sanitize_tags(raw: &str) -> Vec<String> {
    crate::utils::text::clean_strict(raw)
        .split(',')
        .filter_map(|t| {
            let cleaned: String = t
                .chars()
                .filter(|c| !c.is_control() && !matches!(c, '<' | '>'))
                .collect();
            let capped: String = cleaned.trim().chars().take(TAG_MAX).collect();
            let tag = capped.trim().to_string();
            if tag.is_empty() {
                None
            } else {
                Some(tag)
            }
        })
        .collect()
}

/// Derive a URL slug from a title: lowercase, non-alphanumerics collapse
/// to single hyphens, trimmed. Mirrors the obvious server expectation
/// (`slug` is required, `length(min = 1, max = 255)`). Empty input yields
/// `"article"` so we never POST an empty slug.
///
/// Strip the invisibles first. Every non-alphanumeric collapses to a hyphen
/// here, so an invisible character in the title would otherwise put a hyphen
/// in the URL with nothing on screen to account for it.
// SPEC-12.3.2: slug normalization
fn slugify(input: &str) -> String {
    let input = crate::utils::text::clean_strict(input);
    let mut out = String::with_capacity(input.len());
    let mut prev_dash = false;
    for c in input.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash {
            out.push('-');
            prev_dash = true;
        }
    }
    let trimmed = out.trim_matches('-').to_string();
    if trimmed.is_empty() {
        "article".to_string()
    } else {
        trimmed
    }
}

/// Decide the slug to apply as the title changes: follow the title
/// (via `slugify`) until the user has manually edited the slug, after
/// which leave it alone. Returns None to leave the slug untouched.
// SPEC-12.3.3: slug follows the title until touched
fn next_slug(new_title: &str, touched: bool) -> Option<String> {
    if touched {
        None
    } else {
        Some(slugify(new_title))
    }
}

/// Parse the category form's sort order into the `i32` the request declares.
///
/// Blank is `0`, which is what an untouched field has always meant here.
/// Anything else that is not an `i32` is reported on the field and logged: it
/// used to become `0` silently, so a typo reordered the category list and said
/// nothing. Same convention as `settings.rs::parse_sort_order`.
// SPEC-12.12.1: a bad sort order is reported, never defaulted
fn parse_sort_order(raw: &str) -> Result<i32, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(0);
    }
    trimmed.parse::<i32>().map_err(|e| {
        tracing::warn!("category sort order {trimmed:?} is not a 32-bit integer: {e}");
        // SPEC-12.5.12: negatives are accepted (the server stores any i32), so
        // the message names the whole range rather than implying 0 is the floor.
        "Enter a whole number between -2147483648 and 2147483647.".to_string()
    })
}

/// What the pre-save orphan check found (SPEC-12.5.11).
#[derive(Debug, PartialEq)]
enum OrphanCheck {
    /// Nothing anchored would be lost.
    Clear,
    /// The quotes of the comments this edit detaches.
    Orphans(Vec<String>),
    /// The comments could not be read, so nobody knows; carries why.
    Unavailable(String),
}

/// Decide the orphan check from the editor's comments resource. A comments
/// fetch that failed, or has not finished, is `Unavailable`: treating it as an
/// empty list skipped the warning and saved as if nothing were anchored.
fn orphan_check(
    comments: Option<&Result<Vec<crate::modules::kb::KbComment>, String>>,
    saved: &str,
    current: &str,
    people: &[crate::utils::mentions::Mention],
) -> OrphanCheck {
    match comments {
        None => OrphanCheck::Unavailable("the comments are still loading.".to_string()),
        Some(Err(why)) => OrphanCheck::Unavailable(why.clone()),
        Some(Ok(roots)) => {
            let quotes = crate::pages::kb_inline::orphaned_by_edit(saved, current, roots, people);
            if quotes.is_empty() {
                OrphanCheck::Clear
            } else {
                OrphanCheck::Orphans(quotes)
            }
        }
    }
}

/// Read back the template picks this page serialized itself.
///
/// A parse failure should be unreachable, since the string is this page's own
/// `serde_json::to_string`. It still renders with no picks rather than
/// failing the render, but it is logged, because otherwise the reader's
/// choices vanish without a trace (SPEC-12.5.10).
fn parse_template_picks(raw: &str) -> std::collections::BTreeMap<String, String> {
    serde_json::from_str(raw).unwrap_or_else(|e| {
        tracing::error!("kb template picks {raw:?} did not parse, rendering with none: {e}");
        std::collections::BTreeMap::new()
    })
}

/// Read an id this page put in a picker back out of it.
///
/// Blank means "none" (uncategorised, top level, no companies). A non-blank
/// value that is not a UUID should be unreachable: every option offered comes
/// from a server-issued id this page itself listed, so there is nothing for a
/// person to mistype. It is logged rather than left silent because if it ever
/// does happen the substitution is a real loss (an article filed nowhere, a
/// client that loses access) and the log is the only witness.
// SPEC-12.11.2, SPEC-12.12.2: blank is none; a non-UUID is logged
fn picked_uuid(raw: &str, field: &str) -> Option<uuid::Uuid> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    match trimmed.parse::<uuid::Uuid>() {
        Ok(id) => Some(id),
        Err(e) => {
            tracing::warn!("{field} {trimmed:?} came back from the picker and is not a UUID: {e}");
            None
        }
    }
}

/// Does the metadata panel have to be open?
///
/// True while the article is missing a required field, which is what an
/// untouched new article looks like. It is the ONE direction the form decides
/// for itself: an unfinished form forces the panel open, and only the author's
/// own click closes it. Deriving both directions is what collapsed the panel
/// around the focused input on the first character typed.
// SPEC-12.3.5: forces the details panel open, never closes it
fn meta_must_be_open(title: &str, slug: &str) -> bool {
    title.trim().is_empty() || slug.trim().is_empty()
}

/// Resolve the chain of categories from root down to the article's own
/// category by walking `parent_id`. Returns `[]` when the article has no
/// category or the id is dangling. Guards against cycles with a visited
/// set so a malformed parent chain cannot loop forever.
/// The crumb an article with no category shows.
const UNCATEGORISED_CRUMB: &str = "Uncategorised";

// SPEC-12.2.2: root-first chain with a cycle guard
fn resolve_category_path(category_id: Option<uuid::Uuid>, all: &[KbCategory]) -> Vec<KbCategory> {
    use std::collections::HashSet;
    let mut chain = Vec::new();
    let mut seen = HashSet::new();
    let mut current = category_id;
    while let Some(id) = current {
        if !seen.insert(id) {
            break; // cycle guard
        }
        let Some(cat) = all.iter().find(|c| c.id == id) else {
            break;
        };
        chain.push(cat.clone());
        current = cat.parent_id;
    }
    chain.reverse();
    chain
}

/// A category node in the nav tree: the category, its child categories
/// (recursively, ordered by `sort_order` then name), and the articles
/// filed directly under it (ordered by title).
#[derive(Clone, PartialEq)]
struct TreeNode {
    category: KbCategory,
    children: Vec<TreeNode>,
    articles: Vec<KbArticle>,
}

/// Build the category forest (root categories with nested children and
/// their articles). Articles with no/unknown category go in a separate
/// "uncategorized" bucket returned as the second element.
// SPEC-12.2.2, SPEC-12.10.1: ordering and the uncategorized bucket
fn build_kb_tree(
    categories: &[KbCategory],
    articles: &[KbArticle],
) -> (Vec<TreeNode>, Vec<KbArticle>) {
    fn node_for(cat: &KbCategory, cats: &[KbCategory], arts: &[KbArticle]) -> TreeNode {
        let mut children: Vec<TreeNode> = cats
            .iter()
            .filter(|c| c.parent_id == Some(cat.id))
            .map(|c| node_for(c, cats, arts))
            .collect();
        children.sort_by(|a, b| {
            a.category
                .sort_order
                .cmp(&b.category.sort_order)
                .then(a.category.name.cmp(&b.category.name))
        });
        let mut articles: Vec<KbArticle> = arts
            .iter()
            .filter(|a| a.category_id == Some(cat.id))
            .cloned()
            .collect();
        articles.sort_by(|a, b| a.title.cmp(&b.title));
        TreeNode {
            category: cat.clone(),
            children,
            articles,
        }
    }

    let known: std::collections::HashSet<_> = categories.iter().map(|c| c.id).collect();
    let mut roots: Vec<TreeNode> = categories
        .iter()
        .filter(|c| c.parent_id.is_none())
        .map(|c| node_for(c, categories, articles))
        .collect();
    roots.sort_by(|a, b| {
        a.category
            .sort_order
            .cmp(&b.category.sort_order)
            .then(a.category.name.cmp(&b.category.name))
    });
    let uncategorized: Vec<KbArticle> = articles
        .iter()
        .filter(|a| a.category_id.is_none() || a.category_id.is_some_and(|id| !known.contains(&id)))
        .cloned()
        .collect();
    (roots, uncategorized)
}

/// Drop nav-tree categories that hold no articles anywhere in
/// their subtree. Computed bottom-up, so a parent that only holds non-empty
/// descendants survives while a leaf with no articles disappears. Categories
/// stay fully visible on the KB home grid, which is where create / edit /
/// delete live, so nothing becomes unreachable.
// SPEC-12.10.1: the nav hides categories with no articles
fn prune_empty_categories(nodes: &[TreeNode]) -> Vec<TreeNode> {
    nodes
        .iter()
        .filter_map(|node| {
            let children = prune_empty_categories(&node.children);
            if node.articles.is_empty() && children.is_empty() {
                None
            } else {
                Some(TreeNode {
                    category: node.category.clone(),
                    children,
                    articles: node.articles.clone(),
                })
            }
        })
        .collect()
}

/// Title-case the server's lowercase visibility tag for display, and pick
/// a badge color. Unknown values fall through unchanged / gray.
// SPEC-12.10.6: visibility label and badge colour
fn visibility_label(raw: &str) -> (String, BadgeVariant) {
    match raw {
        "public" => ("Public".to_string(), BadgeVariant::Green),
        "internal" => ("Internal".to_string(), BadgeVariant::Blue),
        "client_specific" => ("Client-specific".to_string(), BadgeVariant::Purple),
        "" => ("Internal".to_string(), BadgeVariant::Blue),
        other => (other.to_string(), BadgeVariant::Gray),
    }
}

/// The visibility badge for an article, with the scoped-company
/// count appended for a `client_specific` one ("Client-specific (2)"), so a
/// scoped article is distinguishable from a broken one without a second fetch.
/// [`visibility_label`] stays the shared label source; only the count is added
/// here.
// SPEC-12.10.6: scoped-company count on the badge
fn client_specific_badge_label(visibility: &str, count: usize) -> String {
    let (label, _) = visibility_label(visibility);
    if visibility == "client_specific" {
        format!("{label} ({count})")
    } else {
        label
    }
}

/// The header line a company version of a generic article carries, so a
/// technician reading one knows which generic procedure it is a variant of.
/// `parent_title` is `Some(name)` once the parent fetch resolved, `None`
/// while it is still loading or when the lookup failed; the fallback label
/// states that the parent could not be loaded rather than silently dropping
/// the relationship, since a company version with no header back-reference
/// looks like an unrelated duplicate of a procedure. Pure, unit-tested.
// SPEC-12.13.7: company-version header and its fallback
fn parent_header_label(parent_title: Option<&str>) -> String {
    match parent_title.map(str::trim).filter(|s| !s.is_empty()) {
        Some(title) => format!("Company version of {title}"),
        None => "Company version (parent unavailable)".to_string(),
    }
}

/// Label on the control that opens the company picker on the
/// article form, by count. Same rule as the contact form's
/// `add_company_label`: "add" here means add another company to the scope, and
/// never create a company record.
// SPEC-12.11.8: add-control label by count
fn add_scope_company_label(selected: usize) -> &'static str {
    if selected == 0 {
        "Add a company"
    } else {
        "Add another company"
    }
}

/// Display label for one scoped company. The resolved name, or the
/// raw id when the name lookup failed, so a failed lookup is still a visible,
/// removable row instead of a blank line.
// SPEC-12.11.11, SPEC-12.13.4: the id stands in for a blank name
fn company_label(id: &str, name: &str) -> String {
    if name.trim().is_empty() {
        id.to_string()
    } else {
        name.to_string()
    }
}

/// The article form's submit guard for the company scope. The
/// server 422s a `client_specific` article with an empty `company_ids`
/// (`KbService::create_article`), so the form blocks it rather than sending a
/// request it knows will be rejected.
// SPEC-12.4.2: mirrors the server 422 for an empty scope
fn company_scope_error(visibility: &str, companies: &[(String, String)]) -> Option<&'static str> {
    if visibility == "client_specific" && companies.is_empty() {
        Some("Select at least one company for a client-specific article.")
    } else {
        None
    }
}

/// What saving under a non-client-specific visibility does to the
/// selected companies, stated in the user's own values. The server clears the
/// stored scope for any other visibility, so this note is what keeps that
/// clear from being silent. Empty when there is nothing to lose.
// SPEC-12.11.11: say what a non-client-specific save drops
fn company_scope_clear_note(visibility: &str, companies: &[(String, String)]) -> String {
    if companies.is_empty() || visibility == "client_specific" {
        return String::new();
    }
    let (label, _) = visibility_label(visibility);
    let names: Vec<String> = companies
        .iter()
        .map(|(id, name)| company_label(id, name))
        .collect();
    format!(
        "Saving as {label} removes the company scope ({}).",
        names.join(", ")
    )
}

/// One company row, the subset of the server's `CompanyResponse` the KB
/// pages read when resolving a `client_specific` article's scope.
#[derive(Clone, Debug, serde::Deserialize)]
// SPEC-12.2.1: a missing name decodes as empty
struct CompanyNameRow {
    id: uuid::Uuid,
    #[serde(default)]
    name: String,
}

/// Resolve `company_ids` to `(id, name)` pairs, in the
/// order `ids` was given, from a single `GET /contacts/companies` call - the
/// same "fetch the whole list, look up by id" pattern `ProjectsPage` and
/// `AssetsPage` already use for their company filters. The server has no
/// `id IN (...)`-shaped filter on this endpoint, so one unfiltered list call
/// is the one-request answer; it also returns archived companies (no
/// `status` filter is sent), matching what the old per-id `GET
/// /contacts/companies/{id}` resolved.
///
/// A lookup that fails (the whole list call errors, or an id is not in the
/// list) keeps the id with an empty name (logged at `warn`, and the caller
/// labels the row with the id and says the name is unavailable). Dropping the
/// id instead would silently revoke that client's access to the article on
/// the next save.
// SPEC-12.13.5: one list call; an unresolved id is kept and logged
async fn resolve_company_names(ids: &[uuid::Uuid]) -> Vec<(String, String)> {
    if ids.is_empty() {
        return Vec::new();
    }
    let companies =
        crate::hooks::fetch::api::get_all_authed::<CompanyNameRow>("/contacts/companies")
            .await
            .inspect_err(|err| tracing::warn!("company name lookup failed: {err}"))
            .unwrap_or_default();
    let by_id: std::collections::HashMap<uuid::Uuid, String> =
        companies.into_iter().map(|c| (c.id, c.name)).collect();
    ids.iter()
        .map(|id| {
            let name = by_id.get(id).cloned().unwrap_or_else(|| {
                tracing::warn!("company name lookup missing for {id}");
                String::new()
            });
            (id.to_string(), name)
        })
        .collect()
}

/// Truncate an ISO timestamp to its date portion for compact display.
/// The server returns RFC 3339 (`2026-06-05T12:34:56Z`); we show the
/// leading `YYYY-MM-DD`. Falls back to the raw string if it is shorter.
/// Takes `pref`/`tz` explicitly so a list page resolves the
/// user's timezone once per render pass instead of once per row.
fn date_only(ts: &Option<DateTime<Utc>>, pref: Option<&str>, tz: chrono_tz::Tz) -> String {
    match ts {
        Some(dt) => crate::utils::datetime::fmt_user_dt_in(*dt, pref, tz, Some("%Y-%m-%d")),
        None => "-".to_string(),
    }
}

/// A timestamp in the user's own format, "-" when absent.
pub(crate) fn when_label(ts: &Option<DateTime<Utc>>) -> String {
    match ts {
        Some(dt) => crate::utils::datetime::fmt_datetime_pref(*dt),
        None => "-".to_string(),
    }
}

/// "Created by Ada Lovelace Sep 07, 2026 10:12 · Updated by
/// Grace Hopper Sep 08, 2026 09:40". A name the server could not resolve
/// prints as "Unknown" (the server's own word), never as an id, and the
/// second half is left out when nobody has written the row since it was
/// made, so an untouched article does not claim an editor. The formatter is
/// passed in so the page uses the user's preference and a test a fixed one.
// SPEC-12.13.6: author and editor line
fn attribution_parts(
    author: Option<&str>,
    author_id: Option<uuid::Uuid>,
    created: &Option<DateTime<Utc>>,
    editor: Option<&str>,
    editor_id: Option<uuid::Uuid>,
    updated: &Option<DateTime<Utc>>,
    when: impl Fn(&Option<DateTime<Utc>>) -> String,
) -> Vec<(String, Option<String>)> {
    // A name the server did not resolve is logged via the shared
    // helper when an id is attached, so the "Unknown" substitution is
    // findable. A row with no id at all stays a plain fallback.
    let author = resolve_person_label("kb.article_author", author, author_id);
    let mut parts = vec![
        (format!("Created by {author} "), None),
        (when(created), created.map(|d| d.to_rfc3339())),
    ];
    let touched = match (created, updated) {
        (Some(c), Some(u)) => u > c,
        (None, Some(_)) => true,
        _ => false,
    };
    if touched {
        let editor = resolve_person_label("kb.article_editor", editor, editor_id);
        parts.push((format!(" · Updated by {editor} "), None));
        parts.push((when(updated), updated.map(|d| d.to_rfc3339())));
    }
    parts
}

/// KB attribution helper. Logs an unresolved reference via the
/// shared helper when the server sent an id but no (non-blank) name; a row
/// with no id at all is a legitimate absence and is not logged.
/// Parse the row index from a server-returned `FieldError::field` such
/// as `template_variables[2].name` or `template_variables.0.name`. The
/// server's exact format depends on the validator layer; both shapes
/// are accepted, and anything that does not start with
/// `template_variables` returns `None` so the message routes to the
/// shared banner instead.
/// Route a 422's field errors between the template-variable rows and the
/// template-variables banner (SPEC-12.5.3). Returns the updated row slots and
/// the messages for the banner. The server's index names a row in the
/// filtered array actually POSTed (blank rows dropped before send), so it is
/// translated through `posted_index_map` (POSTed index -> UI row index)
/// before indexing into `row_errors`, which is keyed by UI row.
/// A translated index that lands on an existing row gets that row's slot;
/// one with no corresponding UI row (map empty, or index out of its bounds)
/// goes to the banner. Any other field error, `title` or `slug` say, belongs
/// to neither: the form's top banner already shows it through
/// `ApiError::user_message`, and repeating it under Template variables put a
/// title error in the wrong section.
fn route_template_var_errors(
    fields: &[crate::utils::error::FieldError],
    mut row_errors: Vec<String>,
    row_count: usize,
    posted_index_map: &[usize],
) -> (Vec<String>, Vec<String>) {
    if row_errors.len() < row_count {
        row_errors.resize(row_count, String::new());
    }
    let mut banner: Vec<String> = Vec::new();
    for fe in fields {
        if !fe.field.starts_with("template_variables") {
            continue;
        }
        let ui_slot = parse_tplvar_index(&fe.field)
            .and_then(|posted_index| posted_index_map.get(posted_index))
            .and_then(|&ui_index| row_errors.get_mut(ui_index));
        if let Some(slot) = ui_slot {
            if slot.is_empty() {
                *slot = fe.message.clone();
            } else {
                slot.push_str("; ");
                slot.push_str(&fe.message);
            }
            continue;
        }
        banner.push(fe.message.clone());
    }
    (row_errors, banner)
}

// SPEC-12.5.3: both server field-path shapes
fn parse_tplvar_index(field: &str) -> Option<usize> {
    let rest = field.strip_prefix("template_variables")?;
    // `[N]…` -> brackets form.
    if let Some(after) = rest.strip_prefix('[') {
        let end = after.find(']')?;
        return after[..end].parse().ok();
    }
    // `.N…` -> dotted form.
    if let Some(after) = rest.strip_prefix('.') {
        let end = after.find(['.', '[']).unwrap_or(after.len());
        return after[..end].parse().ok();
    }
    None
}

// SPEC-12.13.6: Unknown plus an unresolved-reference log
fn resolve_person_label(surface: &str, name: Option<&str>, id: Option<uuid::Uuid>) -> String {
    match name.filter(|n| !n.trim().is_empty()) {
        Some(n) => n.to_string(),
        None => {
            if let Some(id) = id {
                let _ = crate::utils::unresolved(surface, "user", Some(id), "Unknown");
            }
            "Unknown".to_string()
        }
    }
}

// ============================================================================
// Home page
// ============================================================================

/// Knowledge base home page: category grid + recent articles.
#[component]
// SPEC-12.1.1: home page layout
pub fn KBHomePage() -> Element {
    use_page_title("Knowledge Base");
    // Resolve once for the whole recent-articles list, not once per row.
    let tz = crate::utils::datetime::user_timezone();
    let pref = crate::utils::datetime::user_format_pref();
    let mut search = use_signal(String::new);
    let navigator = use_navigator();

    // Shared kb-categories cache, not a per-page fetch. Restarted below on a
    // successful create/update/delete so every consumer, not just this page,
    // sees the change.
    let mut categories_resource = crate::hooks::use_kb_categories(true);

    // Category CRUD UI state. `category_form` drives the
    // create/edit modal (`None` = closed); `deleting_category` drives the
    // delete confirmation. Both restart `categories_resource` on success so
    // the grid reflects the change without a full reload.
    let mut category_form = use_signal(|| None::<CategoryEdit>);
    let mut deleting_category = use_signal(|| None::<KbCategory>);
    let mut delete_busy = use_signal(|| false);
    let mut delete_error = use_signal(String::new);

    let recent_resource = use_resource(move || async move {
        // SPEC-12.6.1: re-fetch on org switch or token swap
        let _gen = crate::hooks::fetch::active_tenant_generation();
        let token = crate::hooks::fetch::api::current_access_token()?;
        // No `sort`/`sort_dir`: the server `KbService::list_articles`
        // hardcodes its ORDER BY and silently ignores those params, so
        // sending them was a no-op.
        let path = format!("/kb/articles?page=1&per_page={RECENT_LIMIT}");
        crate::hooks::fetch::api::get_with_auth::<Paginated<KbArticle>>(&path, &token)
            .await
            // SPEC-12.14.1: error-level load failure
            .inspect_err(|e| tracing::error!("kb recent article load failed: {e}"))
            .ok()
    });

    // Top ticket-driving articles widget. Server endpoint
    // defaults to a 90-day window; we ask for the top 10 to fit the
    // landing-page card.
    let top_driving_resource = use_resource(move || async move {
        // SPEC-12.6.1: re-fetch on org switch or token swap
        let _gen = crate::hooks::fetch::active_tenant_generation();
        let token = crate::hooks::fetch::api::current_access_token()?;
        crate::hooks::fetch::api::get_with_auth::<Vec<TopTicketDrivingArticle>>(
            "/kb/top-ticket-driving-articles?limit=10",
            &token,
        )
        .await
        // Secondary widget: a failure renders its own "Could not load" line
        // in the card, never the empty-state text (SPEC-12.5.1, SPEC-12.14.1).
        .inspect_err(|e| tracing::warn!("kb top ticket-driving article load failed: {e}"))
        .ok()
    });

    let categories_snapshot = categories_resource.read_unchecked();
    let categories_loading = categories_snapshot.is_none();
    let categories: Vec<KbCategory> = categories_snapshot.clone().unwrap_or_default();

    let recent_snapshot = recent_resource.read_unchecked();
    let recent_loading = recent_snapshot.is_none();
    let recent_failed = matches!(*recent_snapshot, Some(None));
    let recent: Vec<KbArticle> = match &*recent_snapshot {
        Some(Some(resp)) => resp.data.clone(),
        _ => Vec::new(),
    };

    let top_driving_snapshot = top_driving_resource.read_unchecked();
    let top_driving_loading = top_driving_snapshot.is_none();
    let top_driving_failed = matches!(*top_driving_snapshot, Some(None));
    let top_driving: Vec<TopTicketDrivingArticle> = match &*top_driving_snapshot {
        Some(Some(rows)) => rows.clone(),
        _ => Vec::new(),
    };

    // The category grid is this landing page's PRIMARY content.
    // A failed load while the server is flagged down is an outage, not an
    // empty KB - render the honest unavailable state (which keeps the nav +
    // banner) instead of an empty category grid. A 4xx while still reachable
    // keeps the normal empty-state below. Recent articles + top-driving are
    // SECONDARY widgets that keep degrading to their own inline messages.
    // Writes are blocked while down; `can_mutate` disables the create / edit /
    // delete category controls.
    let reachable = crate::hooks::use_server_reachable();
    // SPEC-12.4.1: disabled while the server is unreachable
    let can_mutate = crate::hooks::use_can_mutate();
    // Hide KB create affordances for ReadOnly callers.
    let can_write = crate::hooks::use_auth().read().can_write();
    // SPEC-12.5.1: the home page shows the unavailable state when down
    if !reachable {
        return rsx! {
            crate::components::ContentUnavailable { title: "Knowledge Base".to_string() }
        };
    }

    // Submitting the home search jumps to the full article list, which
    // owns the live `?q=` filter against the server. The typed term is
    // forwarded via the route's `?q=` query so the list opens pre-filtered.
    // SPEC-12.1.1: forwards only the trimmed term
    let go_search = move |e: FormEvent| {
        e.prevent_default();
        let q = search.read().trim().to_string();
        navigator.push(Route::KBArticleList {
            q,
            tag: String::new(),
            category: String::new(),
        });
    };

    rsx! {
        PageHeader {
            title: "Knowledge Base",
            subtitle: "Documentation and troubleshooting guides",
            actions: rsx! {
                // Example contextual help link. Renders nothing until
                // a docs subdomain is configured (MOKOSH_DOCS_BASE_URL).
                ContextualHelpLink { article: "/knowledge-base".to_string() }
                if can_write {
                    Button {
                        variant: ButtonVariant::Secondary,
                        // Block category creation while the server is down.
                        disabled: !can_mutate,
                        title: (!can_mutate).then(|| "Can't create a category while the server is unreachable".to_string()),
                        onclick: move |_| category_form.set(Some(CategoryEdit::New)),
                        PlusIcon { size: IconSize::Small, class: "mr-2".to_string() }
                        "New Category"
                    }
                    LinkButton {
                        to: Route::KBArticleNew { parent_article_id: String::new(), visibility: String::new() },
                            variant: ButtonVariant::Primary,
                            PlusIcon { size: IconSize::Small, class: "mr-2".to_string() }
                            "New Article"
                        }
                }
            },
        }

        // Search: a submit jumps to the full article list (which owns
        // the live `?q=` filter against the server).
        Card { class: "mb-6",
            form {
                onsubmit: go_search,
                SearchInput {
                    value: search.read().clone(),
                    placeholder: "Search articles…",
                    oninput: move |e: FormEvent| search.set(e.value()),
                }
            }
        }

        // Browse by company: jump directly to a company's KB from here. The
        // picker uses the same CompanyPicker control the article form and
        // the contact form do; picking one navigates to `/kb/companies/:id`.
        // No inline company creation here: an operator browsing documentation
        // is not where a CRM company record should be born.
        BrowseByCompanyCard {}

        // Categories
        if categories_loading {
            div { class: "grid grid-cols-1 md:grid-cols-2 lg:grid-cols-3 gap-6 mb-8",
                for _ in 0..3 {
                    Card {
                        div { class: "h-16 bg-surface-2 rounded animate-pulse" }
                    }
                }
            }
        } else if categories.is_empty() {
            Card { class: "mb-8",
                div { class: "py-8 text-center text-sm text-muted",
                    "No categories yet."
                }
            }
        } else {
            div { class: "grid grid-cols-1 md:grid-cols-2 lg:grid-cols-3 gap-6 mb-8",
                for category in categories.iter().cloned() {
                    CategoryCard {
                        key: "{category.id}",
                        category: category.clone(),
                        can_mutate,
                        on_edit: move |c: KbCategory| category_form.set(Some(CategoryEdit::Existing(c))),
                        on_delete: move |c: KbCategory| {
                            delete_error.set(String::new());
                            deleting_category.set(Some(c));
                        },
                    }
                }
            }
        }

        // Top ticket-driving articles widget. Reads tickets joined to
        // kb_articles on `source_kb_article_id` (stamped on ticket create
        // server-side), grouped + ordered by count over the trailing 90
        // days. `mb-6` gaps it from Recent Articles below, like the search
        // Card above.
        Card { title: "Top ticket-driving articles", class: "mb-6",
            if top_driving_failed {
                div { class: "py-6 text-center text-sm text-red-600 dark:text-red-400",
                    "Could not load ticket-driving articles."
                }
            } else if top_driving_loading {
                div { class: "space-y-2",
                    for _ in 0..3 {
                        div { class: "h-8 bg-surface-2 rounded animate-pulse" }
                    }
                }
            } else if top_driving.is_empty() {
                div { class: "py-6 text-center text-sm text-muted",
                    "No ticket-driving articles yet. Use 'Open ticket about this article' on a KB page to start tracking."
                }
            } else {
                ul { class: "divide-y divide-line",
                    for row in top_driving.iter().cloned() {
                        li { class: "py-2 flex items-center justify-between gap-3",
                            Link {
                                to: Route::KBArticleDetail { id: row.id.to_string() },
                                class: "text-accent hover:underline truncate",
                                "{row.title}"
                            }
                            Badge { variant: BadgeVariant::Gray, "{row.ticket_count}" }
                        }
                    }
                }
            }
        }

        // Recent articles
        Card { title: "Recent Articles",
            if recent_failed {
                div { class: "py-8 text-center text-sm text-red-600 dark:text-red-400",
                    "Could not load recent articles."
                }
            } else if recent_loading {
                div { class: "space-y-4",
                    for _ in 0..3 {
                        div { class: "h-10 bg-surface-2 rounded animate-pulse" }
                    }
                }
            } else if recent.is_empty() {
                div { class: "py-8 text-center text-sm text-muted",
                    "No articles yet. Click New Article to create one."
                }
            } else {
                div { class: "space-y-4",
                    for article in recent.iter().cloned() {
                        ArticleItem {
                            key: "{article.id}",
                            id: article.id.to_string(),
                            title: article.title,
                            updated: date_only(&article.updated_at, pref.as_deref(), tz),
                            updated_iso: article.updated_at.map(|d| d.to_rfc3339()).unwrap_or_default(),
                        }
                    }
                }
            }
        }

        // Create / edit category modal.
        if let Some(edit) = category_form() {
            CategoryFormModal {
                edit,
                categories: categories.clone(),
                on_close: move |_| category_form.set(None),
                on_saved: move |_| {
                    category_form.set(None);
                    categories_resource.restart();
                },
            }
        }

        // Delete category confirmation.
        ConfirmDialog {
            open: deleting_category.read().is_some(),
            title: "Delete category".to_string(),
            message: {
                let name = deleting_category
                    .read()
                    .as_ref()
                    .map(|c| c.name.clone())
                    .unwrap_or_default();
                // SPEC-12.9.1: articles in a deleted category become uncategorized
                let mut msg = format!(
                    "Delete the \"{name}\" category? Articles filed under it are not deleted; \
                     they become uncategorized."
                );
                if !delete_error.read().is_empty() {
                    msg.push_str(&format!("\n\n{}", delete_error.read()));
                }
                msg
            },
            confirm_text: "Delete".to_string(),
            destructive: true,
            loading: *delete_busy.read(),
            oncancel: move |_| {
                deleting_category.set(None);
                delete_error.set(String::new());
            },
            onconfirm: move |_| {
                // SPEC-12.12.3: category delete request
                let Some(target) = deleting_category.read().clone() else {
                    return;
                };
                // SPEC-12.6.3: ignore a second concurrent delete
                if *delete_busy.read() {
                    return;
                }
                delete_busy.set(true);
                delete_error.set(String::new());
                spawn(async move {
                    #[cfg(feature = "app")]
                    {
                        let path = format!("/kb/categories/{}", target.id);
                        match crate::hooks::fetch::api::delete_authed(&path).await {
                            Ok(()) => {
                                deleting_category.set(None);
                                categories_resource.restart();
                            }
                            Err(err) => {
                                delete_error.set(format!("Could not delete category: {err}"));
                            }
                        }
                    }
                    #[cfg(not(feature = "app"))]
                    let _ = &target;
                    delete_busy.set(false);
                });
            },
        }
    }
}

/// Whether the category modal is creating a new category or editing an
/// existing one.
#[derive(Clone, PartialEq)]
enum CategoryEdit {
    New,
    Existing(KbCategory),
}

#[derive(Props, Clone, PartialEq)]
struct CategoryCardProps {
    category: KbCategory,
    /// False while the server is unreachable, so the edit / delete
    /// affordances (which open mutating flows) disable.
    can_mutate: bool,
    on_edit: EventHandler<KbCategory>,
    on_delete: EventHandler<KbCategory>,
}

#[component]
// SPEC-12.10.2: card body navigates; icon buttons do not
fn CategoryCard(props: CategoryCardProps) -> Element {
    let navigator = use_navigator();
    let category_id = props.category.id.to_string();
    let title = props.category.name.clone();
    let description = props.category.description.clone().unwrap_or_default();
    let edit_target = props.category.clone();
    let delete_target = props.category.clone();
    let can_mutate = props.can_mutate;
    // Hide edit/delete category affordances for ReadOnly callers.
    let can_write = crate::hooks::use_auth().read().can_write();
    // Clicking the card body lands on the article list pre-filtered to this
    // category: the id rides the route's `?category=` query so the list
    // pre-selects the dropdown and fetches `GET /kb/articles?category_id=...`.
    // The edit/delete buttons sit in the top-right corner and
    // stop propagation so they never trigger that navigation.
    rsx! {
        Card { class: "relative hover:shadow-lg transition-shadow",
            if can_write {
                div {
                    class: "absolute top-2 right-2 flex gap-1",
                    onclick: move |e| e.stop_propagation(),
                    button {
                        r#type: "button",
                        class: "p-1 rounded text-subtle hover:text-accent hover:bg-surface-2",
                        title: "Edit category",
                        "aria-label": "Edit category",
                        // Block edit while the server is unreachable.
                        disabled: !can_mutate,
                        onclick: move |_| props.on_edit.call(edit_target.clone()),
                        PencilIcon { size: IconSize::Small }
                    }
                    button {
                        r#type: "button",
                        class: "p-1 rounded text-subtle hover:text-red-600 dark:hover:text-red-400 hover:bg-surface-2",
                        title: "Delete category",
                        "aria-label": "Delete category",
                        // Block delete while the server is unreachable.
                        disabled: !can_mutate,
                        onclick: move |_| props.on_delete.call(delete_target.clone()),
                        TrashIcon { size: IconSize::Small }
                    }
                }
            }
            button {
                r#type: "button",
                class: "block w-full text-left cursor-pointer pr-12",
                onclick: move |_| {
                    navigator.push(Route::KBArticleList {
                        q: String::new(),
                        tag: String::new(),
                        category: category_id.clone(),
                    });
                },
                div { class: "flex items-start",
                    div { class: "flex-shrink-0 w-10 h-10 bg-accent-100 dark:bg-accent-900 rounded-lg flex items-center justify-center",
                        crate::components::BookIcon { class: "h-5 w-5 text-accent".to_string() }
                    }
                    div { class: "ml-4",
                        h3 { class: "text-lg font-medium text-content",
                            "{title}"
                        }
                        if !description.is_empty() {
                            p { class: "text-sm text-muted mt-1",
                                "{description}"
                            }
                        }
                    }
                }
            }
        }
    }
}

#[derive(Props, Clone, PartialEq)]
struct ArticleItemProps {
    id: String,
    title: String,
    updated: String,
    /// ISO-8601 form of `updated`, for the wrapping `time` element (N5).
    updated_iso: String,
}

#[component]
fn ArticleItem(props: ArticleItemProps) -> Element {
    rsx! {
        Link {
            to: Route::KBArticleDetail { id: props.id.clone() },
            class: "block p-4 -mx-4 hover:bg-surface-2 rounded-lg transition-colors",
            div { class: "flex items-center justify-between",
                div {
                    h4 { class: "font-medium text-content", "{props.title}" }
                }
                time { class: "text-sm text-subtle", datetime: "{props.updated_iso}", "{props.updated}" }
            }
        }
    }
}

// ============================================================================
// Article list page
// ============================================================================

/// Article list page: search box + category filter, server-paginated.
///
/// `initial_q` seeds the search box from the `?q=` route query so the KB
/// home search carries the typed term through to this list. `initial_tag`
/// seeds the tag filter from the `?tag=` route query so clicking a tag chip
/// (on a row or the detail view) lands on the list filtered to that tag.
/// `initial_category` seeds the category dropdown from the `?category=` route
/// query so clicking a category card (or breadcrumb) lands on the list
/// pre-filtered to that category.
#[component]
// SPEC-12.1.2: only tag and category re-sync from props
pub fn KBArticleListPage(
    #[props(default)] initial_q: String,
    #[props(default)] initial_tag: String,
    #[props(default)] initial_category: String,
) -> Element {
    use_page_title("Articles");
    // Resolve once for the whole row list, not once per row.
    let tz = crate::utils::datetime::user_timezone();
    let pref = crate::utils::datetime::user_format_pref();
    let mut search = use_signal(|| initial_q.clone());
    let mut category_filter = use_signal(|| initial_category.clone());
    let mut tag_filter = use_signal(|| initial_tag.clone());
    let mut page = use_signal(|| 1usize);
    let navigator = use_navigator();

    // Keep the tag filter in sync with the `?tag=` route query: navigating
    // from one tag chip to another re-renders this component with a new
    // `initial_tag` prop without remounting, so seeding the signal once is
    // not enough. `use_reactive` re-runs the effect whenever the prop
    // changes; `peek` reads the signal without subscribing the effect to it.
    // SPEC-12.1.2: re-apply the tag prop and reset to page 1
    use_effect(use_reactive!(|initial_tag| {
        if *tag_filter.peek() != initial_tag {
            tag_filter.set(initial_tag.clone());
            page.set(1);
        }
    }));

    // Keep the category filter in sync with the `?category=` route query for
    // the same reason: navigating from one category card to another re-renders
    // this component with a new `initial_category` prop without remounting.
    // SPEC-12.1.2: re-apply the category prop and reset to page 1
    use_effect(use_reactive!(|initial_category| {
        if *category_filter.peek() != initial_category {
            category_filter.set(initial_category.clone());
            page.set(1);
        }
    }));

    // Rail collapse state, persisted under the same key as the detail view.
    // SPEC-12.3.6: rail flag is persisted
    let left_collapsed = use_signal(|| crate::utils::prefs::get_bool("kb_left_rail", false));
    let open_overlay = use_signal(|| None::<crate::components::RailSide>);
    use_effect(move || crate::utils::prefs::set_bool("kb_left_rail", left_collapsed()));

    // Category options for the filter dropdown and the tree rail.
    // Shared kb-categories cache, not a per-page fetch.
    let categories_resource = crate::hooks::use_kb_categories(true);
    let categories: Vec<KbCategory> = categories_resource
        .read_unchecked()
        .clone()
        .unwrap_or_default();
    let mut category_options = vec![SelectOption::new("", "All Categories")];
    for c in categories.iter() {
        category_options.push(SelectOption::new(c.id.to_string(), c.name.clone()));
    }

    // Article list feeding the tree rail (broader fetch than the paginated table).
    let tree_articles_resource = use_resource(move || async move {
        // SPEC-12.6.1: re-fetch on org switch or token swap
        let _gen = crate::hooks::fetch::active_tenant_generation();
        let token = crate::hooks::fetch::api::current_access_token()?;
        crate::hooks::fetch::api::get_all_with_auth::<KbArticle>("/kb/articles", &token)
            .await
            .inspect_err(|e| tracing::error!("kb list tree article load failed: {e}"))
            .ok()
    });
    let tree_failed = matches!(*tree_articles_resource.read_unchecked(), Some(None));
    let tree_articles: Vec<KbArticle> = match &*tree_articles_resource.read_unchecked() {
        Some(Some(rows)) => rows.clone(),
        _ => Vec::new(),
    };

    // Read every reactive input (search, category, tag, page) INSIDE the
    // resource closure so a change to any of them re-runs the fetch. Dioxus
    // `use_resource` only subscribes to signals read within the closure;
    // values captured by value never subscribe (mirrors the contacts list,
    // contacts list). When a tag filter is active the server cannot narrow
    // on tags, so we read every page and filter client-side below.
    // Debounce the search dependency so a burst of keystrokes
    // fires one refetch per pause in typing rather than one per keystroke.
    // This is also the tag view's fetch (the `tag_filter` branch below), so
    // debouncing here covers both the KB tag view's `get_all_with_auth` pull
    // of the whole corpus and the plain article search.
    // SPEC-12.3.4: search debounce
    let search_debounced = crate::hooks::use_debounced_signal(search, 300);
    let articles_resource = use_resource(move || {
        let q = search_debounced.read().trim().to_string();
        let category_id = category_filter.read().clone();
        let tag = tag_filter.read().trim().to_string();
        let current_page = (*page.read()).max(1);
        async move {
            // SPEC-12.6.1: re-fetch on org switch or token swap
            let _gen = crate::hooks::fetch::active_tenant_generation();
            // Subscribe to reachability so the article list (this page's
            // primary resource) auto-refetches on reconnect.
            let _reachable = crate::hooks::use_server_reachable();
            let token = crate::hooks::fetch::api::current_access_token()?;
            let mut filters = String::new();
            if !q.is_empty() {
                filters.push_str(&format!("&q={}", urlencoding_minimal(&q)));
            }
            if !category_id.is_empty() {
                filters.push_str(&format!(
                    "&category_id={}",
                    urlencoding_minimal(&category_id)
                ));
            }
            // SPEC-12.1.3: tag view reads every page, otherwise one server page
            if tag.is_empty() {
                let path = format!("/kb/articles?page={current_page}&per_page={PER_PAGE}{filters}");
                crate::hooks::fetch::api::get_with_auth::<Paginated<KbArticle>>(&path, &token)
                    .await
                    .inspect_err(|e| tracing::error!("kb article list load failed: {e}"))
                    .ok()
                    .map(|resp| (resp.data, resp.meta.total))
            } else {
                // The server cannot narrow on tags, so the tag view
                // reads the WHOLE list and filters below. The old broad
                // `per_page=200` was clamped to 100 by the server, which
                // dropped matching articles from the view with nothing to show
                // for it.
                let path = match filters.strip_prefix('&') {
                    Some(rest) => format!("/kb/articles?{rest}"),
                    None => "/kb/articles".to_string(),
                };
                crate::hooks::fetch::api::get_all_with_auth::<KbArticle>(&path, &token)
                    .await
                    .inspect_err(|e| tracing::error!("kb tag view article load failed: {e}"))
                    .ok()
                    .map(|rows| {
                        let total = rows.len() as u64;
                        (rows, total)
                    })
            }
        }
    });

    let search_text = search.read().trim().to_string();
    let category_text = category_filter.read().clone();
    let tag_text = tag_filter.read().trim().to_string();
    let tag_active = !tag_text.is_empty();
    let req_page = (*page.read()).max(1);

    let resource_snapshot = articles_resource.read_unchecked();
    let is_loading = resource_snapshot.is_none();
    let fetch_failed = matches!(*resource_snapshot, Some(None));

    // A failed load while the server is flagged down is an outage,
    // not an empty list - render the honest unavailable state (which keeps the
    // nav + banner) instead of an empty articles table. A 4xx while still
    // reachable keeps the inline "Could not load articles" banner + empty-state
    // below. (This page has no write controls of its own; New Article is a
    // navigation link.) Kept as a use_resource handle rather than
    // use_remote_resource so the reachable-failure banner is preserved.
    let reachable = crate::hooks::use_server_reachable();
    // Hide New Article affordance for ReadOnly callers.
    let can_write = crate::hooks::use_auth().read().can_write();
    // SPEC-12.5.1: unavailable state only for a failed fetch while down
    if fetch_failed && !reachable {
        return rsx! {
            crate::components::ContentUnavailable { title: "Articles".to_string() }
        };
    }
    let (fetched_rows, fetched_total): (Vec<KbArticle>, u64) = match &*resource_snapshot {
        Some(Some((rows, total))) => (rows.clone(), *total),
        _ => (Vec::new(), 0),
    };

    // With a tag filter active the fetch covers every page, so filter by tag
    // and paginate client-side here.
    // SPEC-12.1.3: client-side tag filter and paging
    let (page_rows, total, current_page): (Vec<KbArticle>, u64, usize) = if tag_active {
        let matching: Vec<KbArticle> = fetched_rows
            .into_iter()
            .filter(|a| a.tags.iter().any(|t| t.eq_ignore_ascii_case(&tag_text)))
            .collect();
        let matched = matching.len();
        let page_count = matched.div_ceil(PER_PAGE).max(1);
        let clamped = req_page.min(page_count);
        let start = (clamped - 1) * PER_PAGE;
        let rows: Vec<KbArticle> = matching.into_iter().skip(start).take(PER_PAGE).collect();
        (rows, matched as u64, clamped)
    } else {
        (fetched_rows, fetched_total, req_page)
    };
    let has_filters = !search_text.is_empty() || !category_text.is_empty() || tag_active;

    // Heading reflects the active category filter: show the category name when
    // one is selected, otherwise the generic "All Articles".
    // SPEC-12.10.3: heading follows the selected category
    let heading = if category_text.is_empty() {
        "All Articles".to_string()
    } else {
        categories
            .iter()
            .find(|c| c.id.to_string() == category_text)
            .map(|c| c.name.clone())
            .unwrap_or_else(|| "All Articles".to_string())
    };

    rsx! {
        PageHeader {
            title: "{heading}",
            actions: rsx! {
                if can_write {
                    LinkButton {
                        to: Route::KBArticleNew { parent_article_id: String::new(), visibility: String::new() },
                            variant: ButtonVariant::Primary,
                            PlusIcon { size: IconSize::Small, class: "mr-2".to_string() }
                            "New Article"
                        }
                }
            },
        }

        div { class: "flex gap-6 items-start",
            CollapsibleRail { side: RailSide::Left, collapsed: left_collapsed, open_overlay,
                KbTreeNav {
                    categories: categories.clone(),
                    articles: tree_articles.clone(),
                    current_id: String::new(),
                    load_failed: tree_failed,
                }
            }
            div { class: "flex-1 min-w-0",
                // Filters
                Card { class: "mb-6",
                    div { class: "flex flex-col sm:flex-row gap-4",
                        div { class: "flex-1",
                            SearchInput {
                                value: search.read().clone(),
                                placeholder: "Search articles…",
                                oninput: move |e: FormEvent| {
                                    search.set(e.value());
                                    page.set(1);
                                },
                            }
                        }
                        Select {
                            name: "category",
                            options: category_options,
                            value: category_filter.read().clone(),
                            onchange: move |e: FormEvent| {
                                let value = e.value();
                                category_filter.set(value.clone());
                                page.set(1);
                                // SPEC-12.10.3: category change resets the page, pushes the route
                                // Reflect the chosen category in the URL so the filtered
                                // view is shareable and survives the back button. Clearing
                                // to "All Categories" pushes an empty `?category=`.
                                navigator.push(Route::KBArticleList {
                                    q: search.read().trim().to_string(),
                                    tag: tag_filter.read().trim().to_string(),
                                    category: value,
                                });
                            },
                        }
                    }
                }

                if tag_active {
                    // SPEC-12.10.4: active tag filter row
                    div { class: "mb-4 flex items-center flex-wrap gap-2 text-sm",
                        span { class: "text-muted", "Filtered by tag:" }
                        Badge { variant: BadgeVariant::Blue, "#{tag_text}" }
                        Link {
                            to: Route::KBArticleList { q: search_text.clone(), tag: String::new(), category: category_text.clone() },
                            class: "text-accent hover:opacity-90",
                            "Clear filter"
                        }
                    }
                }

                // SPEC-12.1.3: failed fetch banner
                if fetch_failed {
                    ErrorBanner { class: "mb-3",
                        "Could not load articles. Refresh the page to retry."
                    }
                }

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
                                TableHeader { "Title" }
                                TableHeader { "Status" }
                                TableHeader { "Visibility" }
                                TableHeader { "Updated" }
                            }
                        }
                        if is_loading {
                            TableLoading { columns: 4, rows: 5 }
                        } else if page_rows.is_empty() {
                            // SPEC-12.10.4: filtered-to-nothing versus empty list
                            if has_filters {
                                // Filtered to nothing: no CTA (creating won't help);
                                // guide the user back to the filters.
                                TableEmpty {
                                    columns: 4,
                                    title: "No articles match your filters".to_string(),
                                    description: "Try clearing or adjusting the filters above.".to_string(),
                                }
                            } else {
                                TableEmpty {
                                    columns: 4,
                                    title: "No articles yet".to_string(),
                                    description: "Write your first knowledge base article.".to_string(),
                                    actions: rsx! {
                                        if can_write {
                                            LinkButton {
                                                to: Route::KBArticleNew { parent_article_id: String::new(), visibility: String::new() },
                                                    variant: ButtonVariant::Primary,
                                                    PlusIcon { size: IconSize::Small, class: "mr-2".to_string() }
                                                    "New Article"
                                                }
                                        }
                                    },
                                }
                            }
                        } else {
                            TableBody {
                                for article in page_rows.iter().cloned() {
                                    ArticleRow {
                                        key: "{article.id}",
                                        id: article.id.to_string(),
                                        title: article.title,
                                        status: article.status,
                                        visibility: article.visibility,
                                        company_count: article.company_ids.len(),
                                        updated: date_only(&article.updated_at, pref.as_deref(), tz),
                                        updated_iso: article.updated_at.map(|d| d.to_rfc3339()).unwrap_or_default(),
                                        tags: article.tags,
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

/// "Browse by company" entry point on `KBHomePage`. One `CompanyPicker`
/// control, no inline creation (the KB home is not where a CRM company
/// record should be born); selecting a company navigates to that company's
/// KB view.
#[component]
// SPEC-12.10.5: picker without inline company creation
fn BrowseByCompanyCard() -> Element {
    let navigator = use_navigator();
    rsx! {
        Card { class: "mb-6",
            div { class: "space-y-2",
                p { class: "text-sm font-medium text-content", "Browse by company" }
                p { class: "text-xs text-muted",
                    "Pick a client to open the articles scoped to that company."
                }
                crate::components::CompanyPicker {
                    value: String::new(),
                    selected_id: None,
                    label: String::new(),
                    required: false,
                    allow_inline_create: false,
                    error: String::new(),
                    onselect: move |(id, _name): (String, String)| {
                        navigator.push(Route::KBCompany { id });
                    },
                    onclear: move |_| {},
                }
            }
        }
    }
}

/// Per-company KB view: every article scoped to one company. Reached from
/// the Knowledge Base card on `CompanyDetailPage` and from the "Browse by
/// company" picker on `KBHomePage`.
///
/// Two reads: the article list filtered server-side via the `?company_id=`
/// filter the server exposes, and the company's name for the header. A failed
/// name lookup renders an inline error banner naming the shortfall; the
/// article list still renders.
#[component]
// SPEC-12.1.4: per-company article list
pub fn KBCompanyPage(id: String) -> Element {
    use_page_title("Company Knowledge Base");
    let tz = crate::utils::datetime::user_timezone();
    let pref = crate::utils::datetime::user_format_pref();
    let mut page = use_signal(|| 1usize);

    // The company's name, read once per id, for the page header. An ad-hoc
    // one-field struct keeps this independent of `contacts::CompanyEditPayload`
    // (which is private to its module).
    #[derive(Clone, Debug, serde::Deserialize)]
    struct CompanyNameOnly {
        #[serde(default)]
        name: String,
    }
    let id_for_name = id.clone();
    let name_resource = use_resource(use_reactive!(|id_for_name| async move {
        // SPEC-12.6.1: re-fetch on org switch or token swap
        let _gen = crate::hooks::fetch::active_tenant_generation();
        let _reachable = crate::hooks::use_server_reachable();
        crate::hooks::fetch::api::get_authed::<CompanyNameOnly>(&format!(
            "/contacts/companies/{id_for_name}"
        ))
        .await
        .inspect_err(|e| {
            tracing::warn!("per-company KB page: company name load failed for {id_for_name}: {e}")
        })
        .ok()
    }));

    let id_for_articles = id.clone();
    let articles_resource = use_resource(use_reactive!(|id_for_articles, page| async move {
        // SPEC-12.6.1: re-fetch on org switch or token swap
        let _gen = crate::hooks::fetch::active_tenant_generation();
        let _reachable = crate::hooks::use_server_reachable();
        let token = crate::hooks::fetch::api::current_access_token()?;
        let current_page = (*page.read()).max(1);
        let path = format!(
            "/kb/articles?company_id={id_for_articles}&page={current_page}&per_page={PER_PAGE}"
        );
        crate::hooks::fetch::api::get_with_auth::<Paginated<KbArticle>>(&path, &token)
            .await
            .inspect_err(|e| {
                tracing::error!(
                    "per-company KB page: article load failed for {id_for_articles}: {e}"
                )
            })
            .ok()
            .map(|resp| (resp.data, resp.meta.total))
    }));

    let reachable = crate::hooks::use_server_reachable();
    let articles_snap = articles_resource.read_unchecked();
    let is_loading = articles_snap.is_none();
    let fetch_failed = matches!(*articles_snap, Some(None));
    // SPEC-12.5.1: unavailable state only for a failed fetch while down
    if fetch_failed && !reachable {
        return rsx! {
            crate::components::ContentUnavailable { title: "Company Knowledge Base".to_string() }
        };
    }
    let (rows, total): (Vec<KbArticle>, u64) = match &*articles_snap {
        Some(Some((rs, total))) => (rs.clone(), *total),
        _ => (Vec::new(), 0),
    };

    let name_snap = name_resource.read_unchecked();
    // SPEC-12.1.4, SPEC-12.10.5: a failed or blank name is reported
    let (header_title, name_error) = match &*name_snap {
        Some(Some(c)) if !c.name.trim().is_empty() => (c.name.clone(), None::<&'static str>),
        Some(Some(_)) => ("Company".to_string(), Some("The company has no name set.")),
        Some(None) => (
            "Company".to_string(),
            Some("Could not load the company name."),
        ),
        None => ("Company".to_string(), None),
    };

    let current_page = (*page.read()).max(1);

    rsx! {
        PageHeader {
            title: header_title,
            subtitle: "Articles scoped to this company".to_string(),
            breadcrumbs: rsx! {
                crate::components::Breadcrumbs {
                    items: vec![
                        crate::components::BreadcrumbItem {
                            label: "Knowledge Base".to_string(),
                            route: Some(Route::KBHome {}),
                        },
                        crate::components::BreadcrumbItem {
                            label: "Companies".to_string(),
                            route: None,
                        },
                    ],
                }
            },
        }

        if let Some(msg) = name_error {
            ErrorBanner { class: "mb-3", "{msg}" }
        }

        // SPEC-12.10.5: failed article fetch banner
        if fetch_failed {
            ErrorBanner { class: "mb-3",
                "Could not load articles. Refresh the page to retry."
            }
        }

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
                        TableHeader { "Title" }
                        TableHeader { "Status" }
                        TableHeader { "Visibility" }
                        TableHeader { "Updated" }
                    }
                }
                if is_loading {
                    TableLoading { columns: 4, rows: 5 }
                // SPEC-12.10.5: empty company list
                } else if rows.is_empty() {
                    TableEmpty {
                        columns: 4,
                        title: "No articles scoped to this company yet".to_string(),
                        description: "Create a client-specific article scoped to this company to see it here.".to_string(),
                    }
                } else {
                    TableBody {
                        for article in rows.iter().cloned() {
                            ArticleRow {
                                key: "{article.id}",
                                id: article.id.to_string(),
                                title: article.title,
                                status: article.status,
                                visibility: article.visibility,
                                company_count: article.company_ids.len(),
                                updated: date_only(&article.updated_at, pref.as_deref(), tz),
                                updated_iso: article.updated_at.map(|d| d.to_rfc3339()).unwrap_or_default(),
                                tags: article.tags,
                            }
                        }
                    }
                }
            }
        }
    }
}

#[derive(Props, Clone, PartialEq)]
struct ArticleRowProps {
    id: String,
    title: String,
    status: String,
    visibility: String,
    /// How many companies a `client_specific` article is scoped to.
    #[props(default)]
    company_count: usize,
    updated: String,
    /// ISO-8601 form of `updated`, for the wrapping `time` element (N5).
    updated_iso: String,
    #[props(default)]
    tags: Vec<String>,
}

#[component]
fn ArticleRow(props: ArticleRowProps) -> Element {
    let navigator = use_navigator();
    let id = props.id.clone();
    let (_, vis_variant) = visibility_label(&props.visibility);
    let vis_label = client_specific_badge_label(&props.visibility, props.company_count);
    let raw_status = if props.status.is_empty() {
        "draft"
    } else {
        &props.status
    };
    let (status_var, status_label) = kb_article_status_badge(raw_status);
    rsx! {
        TableRow {
            clickable: true,
            onclick: move |_| { navigator.push(Route::KBArticleDetail { id: id.clone() }); },
            TableCell {
                Link {
                    to: Route::KBArticleDetail { id: props.id.clone() },
                    class: "font-medium text-accent hover:opacity-90",
                    "{props.title}"
                }
                if !props.tags.is_empty() {
                    TagChips { tags: props.tags.clone(), class: "mt-1".to_string() }
                }
            }
            TableCell { Badge { variant: status_var, "{status_label}" } }
            TableCell { Badge { variant: vis_variant, "{vis_label}" } }
            TableCell { class: "text-muted",
                time { datetime: "{props.updated_iso}", "{props.updated}" }
            }
        }
    }
}

/// Clickable tag chips. Each chip links to the article list filtered to that
/// tag (`?tag=`), so tags are visible and clickable wherever an article is
/// shown (rows and the detail view). The container stops click propagation so
/// a chip click inside a clickable table row filters by the tag rather than
/// opening the row's article.
#[component]
fn TagChips(tags: Vec<String>, #[props(default)] class: String) -> Element {
    rsx! {
        div {
            class: "flex flex-wrap gap-1.5 {class}",
            onclick: move |e| e.stop_propagation(),
            for tag in tags.iter().cloned() {
                Link {
                    key: "{tag}",
                    to: Route::KBArticleList { q: String::new(), tag: tag.clone(), category: String::new() },
                    class: "inline-flex items-center rounded-full bg-accent-50 dark:bg-accent-900/40 px-2 py-0.5 text-xs font-medium text-accent-700 dark:text-accent-300 hover:bg-accent-100 dark:hover:bg-accent-900/70",
                    "#{tag}"
                }
            }
        }
    }
}

// ============================================================================
// Article detail page
// ============================================================================

#[derive(Props, Clone, PartialEq)]
pub struct KBArticleDetailPageProps {
    pub id: String,
}

#[component]
// SPEC-12.1.5: detail page
pub fn KBArticleDetailPage(props: KBArticleDetailPageProps) -> Element {
    let id_for_article = props.id.clone();
    let id_for_versions = props.id.clone();

    // Bind the route's `id` param into each fetch with `use_reactive!` so an
    // in-app article-to-article navigation (same component, new `id` prop)
    // restarts the resource. A plain captured `String` is not reactive, so
    // without this the detail pane keeps showing the previous article even
    // though the URL changed.
    // SPEC-12.6.1: the route id is bound reactively
    let mut article_resource = use_resource(use_reactive!(|id_for_article| async move {
        // SPEC-12.6.1: re-fetch on org switch or token swap
        let _gen = crate::hooks::fetch::active_tenant_generation();
        // Subscribe to reachability so the article (this detail page's
        // primary resource) auto-refetches on reconnect.
        let _reachable = crate::hooks::use_server_reachable();
        crate::hooks::fetch::api::get_authed::<KbArticle>(&format!("/kb/articles/{id_for_article}"))
            .await
            // SPEC-12.14.1: error-level load failure
            .inspect_err(|e| tracing::error!("kb article load failed for {id_for_article}: {e}"))
            .ok()
    }));

    // SPEC-12.6.1: the route id is bound reactively
    let mut versions_resource = use_resource(use_reactive!(|id_for_versions| async move {
        // SPEC-12.6.1: re-fetch on org switch or token swap
        let _gen = crate::hooks::fetch::active_tenant_generation();
        // Every version, not the first page of them; a history
        // that stops at an arbitrary row reads as the whole history.
        crate::hooks::fetch::api::get_all_authed::<KbArticleVersion>(&format!(
            "/kb/articles/{id_for_versions}/versions"
        ))
        .await
        .inspect_err(|e| {
            tracing::error!("kb version history load failed for {id_for_versions}: {e}")
        })
        .ok()
    }));

    // A contact session reads the same page; the names in the header and
    // the version history are staff surfaces.
    // SPEC-12.4.3: contact sessions get no staff surfaces
    let is_contact = crate::hooks::capabilities::use_is_contact_session();

    // The comments, read once here and shared by the stream at the foot and
    // the inline marks in the body. Not fetched on a contact session: the
    // route refuses a contact bearer.
    let id_for_comments = props.id.clone();
    // SPEC-12.6.1: the route id is bound reactively
    let mut comments_resource =
        use_resource(use_reactive!(|id_for_comments, is_contact| async move {
            // SPEC-12.6.1: re-fetch on org switch or token swap
            let _gen = crate::hooks::fetch::active_tenant_generation();
            if is_contact {
                return None;
            }
            crate::hooks::fetch::api::get_authed::<Vec<crate::modules::kb::KbComment>>(&format!(
                "/kb/articles/{id_for_comments}/comments"
            ))
            .await
            .inspect_err(|e| tracing::error!("kb comments load failed for {id_for_comments}: {e}"))
            .ok()
        }));
    // What the inline layer found on this render, read by the stream
    // (an orphan is labelled there), and the thread the reader asked to
    // jump to from a mark.
    let inline_orphans = use_signal(Vec::<uuid::Uuid>::new);
    let focus_thread = use_signal(|| None::<uuid::Uuid>);

    // Category list for the breadcrumb path and the left tree rail.
    // Shared kb-categories cache, not a per-page fetch.
    let categories_resource = crate::hooks::use_kb_categories(true);

    // Article list feeding the left tree rail.
    let tree_articles_resource = use_resource(move || async move {
        // SPEC-12.6.1: re-fetch on org switch or token swap
        let _gen = crate::hooks::fetch::active_tenant_generation();
        let token = crate::hooks::fetch::api::current_access_token()?;
        crate::hooks::fetch::api::get_all_with_auth::<KbArticle>("/kb/articles", &token)
            .await
            .inspect_err(|e| tracing::error!("kb detail tree article load failed: {e}"))
            .ok()
    });

    let categories: Vec<KbCategory> = categories_resource
        .read_unchecked()
        .clone()
        .unwrap_or_default();
    let tree_failed = matches!(*tree_articles_resource.read_unchecked(), Some(None));
    let tree_articles: Vec<KbArticle> = match &*tree_articles_resource.read_unchecked() {
        Some(Some(rows)) => rows.clone(),
        _ => Vec::new(),
    };

    // The company versions of a generic article, resolved from the loaded
    // article's `parent_article_id`. For a generic article (`parent_article_id
    // = None`), ask for its children; for a company version, fetch the parent
    // title the header back-reference needs. Both come from the already-loaded
    // list in `tree_articles_resource` so there is no new request per article
    // detail view, and both tolerate the tree still loading by rendering the
    // card's loading / parent-unavailable fallback until the list resolves.
    let article_snap_for_relations: Option<KbArticle> = match &*article_resource.read_unchecked() {
        Some(Some(a)) => Some(a.clone()),
        _ => None,
    };
    let (parent_title, children): (Option<String>, Vec<KbArticle>) =
        match article_snap_for_relations.as_ref() {
            Some(current) => {
                let parent_title = current
                    .parent_article_id
                    .and_then(|pid| tree_articles.iter().find(|a| a.id == pid))
                    .map(|a| a.title.clone());
                let children: Vec<KbArticle> = if current.parent_article_id.is_none() {
                    tree_articles
                        .iter()
                        .filter(|a| a.parent_article_id == Some(current.id))
                        .cloned()
                        .collect()
                } else {
                    Vec::new()
                };
                (parent_title, children)
            }
            None => (None, Vec::new()),
        };

    // SPEC-12.13.2: article delete flow
    // Delete-article state. `confirming_delete` drives the
    // ConfirmDialog; `delete_busy` mirrors the in-flight DELETE so the
    // dialog locks until the request returns. On success we navigate
    // back to the KB landing page (the article id is about to 404).
    let mut confirming_delete = use_signal(|| false);
    let mut delete_busy = use_signal(|| false);
    let mut delete_error = use_signal(String::new);
    let nav_after_delete = use_navigator();

    // Reading-view UI state, persisted per user via the prefs store.
    // SPEC-12.3.6: rail flag is persisted
    let left_collapsed = use_signal(|| crate::utils::prefs::get_bool("kb_left_rail", false));
    let right_collapsed = use_signal(|| crate::utils::prefs::get_bool("kb_right_rail", false));
    // Set on /settings/appearance, read here. The toggle that
    // used to sit in the Actions card between Delete and Open ticket is
    // gone; a display preference is not an action on the article.
    // SPEC-12.3.6: density is read from the appearance preference
    let comfortable = use_signal(|| crate::utils::prefs::get_bool("kb_density", true));
    let open_overlay = use_signal(|| None::<crate::components::RailSide>);
    use_effect(move || crate::utils::prefs::set_bool("kb_left_rail", left_collapsed()));
    use_effect(move || crate::utils::prefs::set_bool("kb_right_rail", right_collapsed()));

    // Voting only means something once a second person can read the
    // article, so gate it on the tenant user count. One lookup per article
    // view, secondary to the article fetch: a failure leaves `total` unknown
    // and simply hides the rating UI rather than rendering a broken control.
    let user_count = use_resource(move || async move {
        // SPEC-12.6.1: re-fetch on org switch or token swap
        let _gen = crate::hooks::fetch::active_tenant_generation();
        let token = crate::hooks::fetch::api::current_access_token()?;
        crate::hooks::fetch::api::get_with_auth::<Paginated<serde_json::Value>>(
            "/auth/users?page=1&per_page=1",
            &token,
        )
        .await
        // Best-effort: an unknown count hides the rating UI, which is also
        // what a single-user tenant does.
        // SPEC-12.14.1: warn-level load failure
        .inspect_err(|e| tracing::warn!("kb user count load failed, hiding the rating: {e}"))
        .ok()
        .map(|resp| resp.meta.total)
    });
    // SPEC-12.13.11: rating needs at least two users
    let show_rating = matches!(&*user_count.read_unchecked(), Some(Some(total)) if *total >= 2);

    // Shared rating counts + my_vote: declared unconditionally (rules-of-hooks),
    // seeded from the article payload first, then refined by GET /vote which
    // also returns the caller's current vote.
    let mut rating = use_signal(|| (0i32, 0i32));
    let mut my_vote = use_signal(|| None::<String>);
    use_effect(move || {
        if let Some(Some(a)) = &*article_resource.read_unchecked() {
            rating.set((a.helpful_count, a.not_helpful_count));
        }
    });

    // The article's company scope, resolved to names. The ids
    // arrive with the article, so an effect copies them into a signal the
    // lookup resource keys on (the same shape the rating effect above uses).
    // A failed name lookup keeps the id as the chip label rather than
    // dropping the company from the list.
    let mut scope_ids = use_signal(Vec::<uuid::Uuid>::new);
    // Cache the server-sent company_names so we only fall
    // back to `resolve_company_names` when the server did not populate
    // them (older server, or an id with no matching company row). Same
    // shape as `(id_string, name_string)` the resolver returns.
    let mut scope_sent_names = use_signal(Vec::<String>::new);
    use_effect(move || {
        if let Some(Some(a)) = &*article_resource.read_unchecked() {
            scope_ids.set(a.company_ids.clone());
            scope_sent_names.set(a.company_names.clone());
        }
    });
    // SPEC-12.13.4: server names first, else resolve by list
    let scoped_companies_resource = use_resource(move || {
        let ids = scope_ids();
        let sent = scope_sent_names();
        async move {
            let _gen = crate::hooks::fetch::active_tenant_generation();
            if !ids.is_empty() && sent.len() == ids.len() {
                ids.iter()
                    .zip(sent.iter())
                    .map(|(id, name)| (id.to_string(), name.clone()))
                    .collect()
            } else {
                resolve_company_names(&ids).await
            }
        }
    });
    let scoped_companies: Vec<(String, String)> = match &*scoped_companies_resource.read_unchecked()
    {
        Some(rows) => rows.clone(),
        None => Vec::new(),
    };

    // Templated article: the reader picks values the server substitutes
    // into `{{var}}` placeholders. Seeds from the article's declared
    // `template_variables` (empty for a non-templated article), and the
    // right-rail panel below mounts only when there is at least one
    // variable. The debounced watcher coalesces a burst of keystrokes
    // into one render call, cancelling any still in flight.
    let mut tpl_picks = use_signal(std::collections::BTreeMap::<String, String>::new);
    let mut tpl_rendered = use_signal(|| None::<String>);
    let mut tpl_error = use_signal(String::new);
    let mut tpl_busy = use_signal(|| false);
    let mut tpl_variables = use_signal(Vec::<KbTemplateVariable>::new);
    use_effect(move || {
        if let Some(Some(a)) = &*article_resource.read_unchecked() {
            tpl_variables.set(a.template_variables.clone());
            tpl_picks.set(crate::components::seed_values(&a.template_variables));
            // The raw content is the starting render; a successful
            // POST /render replaces it below.
            tpl_rendered.set(None);
            tpl_error.set(String::new());
        }
    });
    // The signal the render effect watches: changes when a pick lands,
    // debounced so a stream of keystrokes fans out to one call.
    let picks_source = use_signal(String::new);
    let mut picks_source_setter = picks_source;
    use_effect(move || {
        // Reading `tpl_picks` subscribes this effect; the serialized
        // form becomes the debounce key the resource below reacts to.
        let picks = tpl_picks.read().clone();
        let serialized = serde_json::to_string(&picks).unwrap_or_default();
        picks_source_setter.set(serialized);
    });
    // SPEC-12.3.4: picker debounce
    let picks_debounced = crate::hooks::use_debounced_signal(picks_source, 300);
    let id_for_render = props.id.clone();
    let nav_for_render = use_navigator();
    // SPEC-12.13.3: render on each debounced pick change
    use_resource(use_reactive!(|id_for_render, picks_debounced| async move {
        #[cfg(feature = "app")]
        {
            // SPEC-12.6.2: no render request without declared variables
            let declared = tpl_variables.read().clone();
            if declared.is_empty() {
                return;
            }
            let picks = parse_template_picks(&picks_debounced.read());
            let body = RenderKbArticleRequest {
                values: crate::components::render_values(&declared, &picks),
            };
            tpl_busy.set(true);
            let path = format!("/kb/articles/{id_for_render}/render");
            match crate::hooks::fetch::api::post_authed_typed::<RenderKbArticleResponse, _>(
                &path, &body,
            )
            .await
            {
                Ok(resp) => {
                    tpl_error.set(String::new());
                    tpl_rendered.set(Some(resp.content));
                }
                Err(crate::hooks::fetch::api::ApiError::Status { code: 404, .. }) => {
                    // SPEC-12.13.3: 404 means deleted
                    // The article was deleted while this reader held it
                    // open; the detail page is about to 404 on its own
                    // resource too. Say so and leave.
                    crate::hooks::toast::push_toast(
                        crate::components::AlertType::Warning,
                        "This article was deleted.",
                    );
                    nav_for_render.push(Route::KBHome {});
                }
                Err(err) => {
                    tpl_error.set(err.user_message());
                }
            }
            tpl_busy.set(false);
        }
        #[cfg(not(feature = "app"))]
        let _ = (&id_for_render, &picks_debounced);
    }));

    // SPEC-12.13.11: counts and my_vote come from the vote route
    // Seed my_vote (and refine counts) from GET /kb/articles/{id}/vote once
    // the article id is available. Declared unconditionally for rules-of-hooks.
    let id_for_vote = props.id.clone();
    use_resource(use_reactive!(|id_for_vote| async move {
        let _gen = crate::hooks::fetch::active_tenant_generation();
        #[cfg(feature = "app")]
        {
            let path = format!("/kb/articles/{id_for_vote}/vote");
            match crate::hooks::fetch::api::get_authed::<KbArticleFeedback>(&path).await {
                Ok(fb) => {
                    rating.set((fb.helpful_count, fb.not_helpful_count));
                    my_vote.set(fb.my_vote);
                }
                // SPEC-12.5.9: the counts from the article payload stay, and
                // the reader's own vote is unknown; say so in the log.
                Err(e) => tracing::warn!("kb vote seed failed for {id_for_vote}: {e}"),
            }
        }
        #[cfg(not(feature = "app"))]
        let _ = &id_for_vote;
    }));

    let article_snapshot = article_resource.read_unchecked();
    let header_title = match &*article_snapshot {
        Some(Some(a)) => a.title.clone(),
        _ => "Article".to_string(),
    };
    use_page_title(header_title.clone());

    // The fetched article is this detail page's PRIMARY resource.
    // A failed load while the server is flagged down is an outage, not a
    // missing article - render the honest unavailable state (which keeps the
    // nav + banner). A 4xx/404 while still reachable keeps the "Could not load
    // article" arm below. Categories + tree rail + versions are SECONDARY and
    // degrade to their own inline messages. Writes are blocked while down;
    // each control reads `can_mutate` itself (ArticleActions, RatingBar,
    // VersionHistoryCard) to disable delete / rating / restore.
    let reachable = crate::hooks::use_server_reachable();
    // A task-list toggle in the body PUTs the whole article, so the
    // body needs the same reachability gate the other controls read.
    // SPEC-12.4.1: disabled while the server is unreachable
    let can_mutate = crate::hooks::use_can_mutate();
    let article_fetch_failed = matches!(*article_snapshot, Some(None));
    // SPEC-12.5.1: unavailable state only for a failed fetch while down
    if article_fetch_failed && !reachable {
        return rsx! {
            crate::components::ContentUnavailable { title: header_title.clone() }
        };
    }

    let title_for_dialog = match &*article_snapshot {
        Some(Some(a)) => a.title.clone(),
        _ => String::new(),
    };
    let id_for_delete = props.id.clone();

    rsx! {
        // Confirm-before-delete dialog for the article.
        // Rendered at the page-body root so it overlays every
        // match arm of the article snapshot.
        crate::components::ConfirmDialog {
            open: confirming_delete(),
            title: "Delete article".to_string(),
            message: {
                // SPEC-12.9.1, SPEC-12.13.2: article delete is permanent
                let mut msg = if title_for_dialog.is_empty() {
                    "Delete this article? This cannot be undone.".to_string()
                } else {
                    format!("Delete \"{title_for_dialog}\"? This cannot be undone.")
                };
                if !delete_error.read().is_empty() {
                    msg.push_str(&format!("\n\n{}", delete_error.read()));
                }
                msg
            },
            confirm_text: "Delete".to_string(),
            cancel_text: "Cancel".to_string(),
            destructive: true,
            loading: delete_busy(),
            oncancel: move |_| {
                if !delete_busy() {
                    confirming_delete.set(false);
                    delete_error.set(String::new());
                }
            },
            onconfirm: move |_| {
                // SPEC-12.6.3: ignore a second concurrent delete
                if delete_busy() { return; }
                delete_busy.set(true);
                delete_error.set(String::new());
                let id = id_for_delete.clone();
                spawn(async move {
                    #[cfg(feature = "app")]
                    {
                        let path = format!("/kb/articles/{id}");
                        match crate::hooks::fetch::api::delete_authed(&path).await {
                            Ok(()) => {
                                crate::hooks::toast::push_toast(
                                    crate::components::AlertType::Success,
                                    "Article deleted.",
                                );
                                confirming_delete.set(false);
                                nav_after_delete.push(Route::KBHome {});
                            }
                            Err(err) => {
                                delete_error.set(format!("Could not delete article: {err}"));
                            }
                        }
                    }
                    #[cfg(not(feature = "app"))]
                    let _ = &id;
                    delete_busy.set(false);
                });
            },
        }
        match &*article_snapshot {
            None => rsx! {
                crate::components::DetailSkeleton {}
            },
            Some(None) => rsx! {
                Card {
                    div { class: "py-8 text-center",
                        ErrorBanner { class: "mb-3", "Could not load article." }
                        Link {
                            to: Route::KBHome {},
                            class: "text-sm text-accent hover:opacity-90",
                            "Back to knowledge base"
                        }
                    }
                }
            },
            Some(Some(article)) => {
                let (vis_label, vis_variant) = visibility_label(&article.visibility);
                let status_raw = if article.status.is_empty() {
                    "draft"
                } else {
                    &article.status
                };
                let (status_variant, status_label) = kb_article_status_badge(status_raw);
                // Who and when, by name. Staff only: the contact
                // projection carries no names, and a customer reading a
                // published article does not need the editor's.
                // SPEC-12.13.6: contacts see no names
                let attribution = if is_contact {
                    let updated_iso = article.updated_at.map(|d| d.to_rfc3339()).unwrap_or_default();
                    rsx! {
                        "Updated "
                        time { datetime: "{updated_iso}", "{when_label(&article.updated_at)}" }
                    }
                } else {
                    let parts = attribution_parts(
                        article.author_name.as_deref(),
                        article.author_id,
                        &article.created_at,
                        article.updated_by_name.as_deref(),
                        article.updated_by_id,
                        &article.updated_at,
                        when_label,
                    );
                    rsx! {
                        for (text , iso) in parts {
                            if let Some(iso) = iso {
                                time { datetime: "{iso}", "{text}" }
                            } else {
                                "{text}"
                            }
                        }
                    }
                };
                // Rendered content: the server's `/render` reply when the
                // reader has picked values, otherwise the raw body (which
                // the server treats as `{{var}}` placeholders left intact
                // for a non-templated article).
                let content = tpl_rendered
                    .read()
                    .clone()
                    .unwrap_or_else(|| article.content.clone());
                let path = resolve_category_path(article.category_id, &categories);
                // Density drives BOTH the line spacing (leading-*) and the
                // gap between paragraphs ([&_p]:my-*): comfortable reads
                // airy, compact reads dense. The arbitrary `[&_p]:` variant
                // overrides the prose plugin's default paragraph margins.
                let prose_density = if comfortable() {
                    "prose-base leading-relaxed [&_p]:my-5"
                } else {
                    "prose-sm leading-snug [&_p]:my-2"
                };
                rsx! {
                    div { class: "flex gap-6 items-start",
                        CollapsibleRail { side: RailSide::Left, collapsed: left_collapsed, open_overlay,
                            KbTreeNav {
                                categories: categories.clone(),
                                articles: tree_articles.clone(),
                                current_id: props.id.clone(),
                                load_failed: tree_failed,
                            }
                        }
                        div { class: "flex-1 min-w-0",
                            div { class: "flex items-center justify-between gap-2",
                                KbBreadcrumb { path: path.clone(), title: article.title.clone() }
                                // The actions themselves live in the
                                // right rail; this overflow copy keeps them
                                // reachable when that rail is gone (read mode,
                                // or below the `sm` breakpoint).
                                div { class: "flex items-center gap-1",
                                    ArticleActionsMenu {
                                        article_id: props.id.clone(),
                                        article_title: article.title.clone(),
                                        confirming_delete,
                                        delete_error,
                                        delete_busy,
                                        right_collapsed,
                                    }
                                    ReadModeButton { left_collapsed, right_collapsed }
                                }
                            }
                            // SPEC-12.13.1: Knowledge Base trail above the title
                            // This page draws its own title rather than using
                            // `PageHeader`, so it never got the trail either.
                            // Above the title, where a breadcrumb belongs, and
                            // pointing at the Knowledge Base list with no filters.
                            crate::components::Breadcrumbs {
                                items: vec![
                                    crate::components::BreadcrumbItem {
                                        label: "Knowledge Base".to_string(),
                                        route: Some(Route::KBArticleList {
                                            q: String::new(),
                                            tag: String::new(),
                                            category: String::new(),
                                        }),
                                    },
                                    crate::components::BreadcrumbItem {
                                        label: article.title.clone(),
                                        route: None,
                                    },
                                ],
                            }
                            // The way back up from a company version to its
                            // generic parent. Rendered above the title so a
                            // reader lands on this article and immediately
                            // sees it is a variant of a more general one; a
                            // failed lookup names the fallback rather than
                            // hiding the relationship.
                            // SPEC-12.13.7: link back to the generic parent
                            if let Some(parent_id) = article.parent_article_id {
                                p { class: "mt-2 text-sm text-muted",
                                    if parent_title.is_some() {
                                        Link {
                                            to: Route::KBArticleDetail { id: parent_id.to_string() },
                                            class: "text-accent hover:underline",
                                            {parent_header_label(parent_title.as_deref())}
                                        }
                                    } else {
                                        {parent_header_label(parent_title.as_deref())}
                                    }
                                }
                            }
                            div { class: "mt-2 flex items-center justify-between gap-3 flex-wrap",
                                h1 { class: "text-2xl sm:text-3xl font-bold text-content truncate", "{article.title}" }
                                div { class: "flex items-center gap-2 flex-wrap",
                                    Badge { variant: status_variant, "{status_label}" }
                                    Badge { variant: vis_variant, "{vis_label}" }
                                    // SPEC-12.13.4: scoped-company badges
                                    // Who a client-specific article is for. An
                                    // empty scope is only reachable for legacy
                                    // data from before the scope field was
                                    // required and makes the article invisible
                                    // to every portal user, so it is called out
                                    // instead of left as a gap.
                                    if article.visibility == "client_specific" {
                                        if article.company_ids.is_empty() {
                                            Badge { variant: BadgeVariant::Red, "No companies scoped" }
                                        } else {
                                            for (company_id , company_name) in scoped_companies.iter().cloned() {
                                                Link {
                                                    key: "{company_id}",
                                                    to: Route::CompanyDetail { id: company_id.clone() },
                                                    class: "inline-flex items-center rounded-full bg-surface-2 px-2 py-0.5 text-xs font-medium text-accent hover:opacity-90",
                                                    {company_label(&company_id, &company_name)}
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                            p { class: "mt-1 text-xs text-subtle", {attribution} }
                            if !article.tags.is_empty() {
                                TagChips { tags: article.tags.clone(), class: "mt-3".to_string() }
                            }
                            // Through `components::Markdown`, not
                            // `render_markdown` + `dangerous_inner_html`. The
                            // shared component carries interactive task-list
                            // checkboxes (data-ti indices plus one delegated
                            // click listener) and tickets and projects use it;
                            // the KB, which is where the long checklists
                            // actually live, used to call `render_markdown`
                            // directly and so rendered them permanently
                            // disabled.
                            {
                                let src = content.clone();
                                let aid = props.id.clone();
                                rsx! {
                                    // The root the heading watcher and the
                                    // table of contents share. Its id has an
                                    // upper-case letter, which no heading slug
                                    // can produce, so it never collides with one.
                                    // A relative frame with a gutter on the left
                                    // for the inline comment markers; the body
                                    // keeps its own id so the text the resolver
                                    // reads holds nothing but the article.
                                    div { class: "relative mt-4 pl-8",
                                    div { id: KB_ARTICLE_BODY_ID,
                                            crate::components::Markdown {
                                                class: "{prose_density}",
                                                content: content.clone(),
                                                // A toggle PUTs the whole body, so drop
                                                // interactivity while the server is
                                                // unreachable rather than letting the
                                                // write fail silently (matches
                                                // the ticket page's rule).
                                                interactive: can_mutate,
                                                // SPEC-12.13.12: task toggle writes the whole body
                                                on_toggle: move |i: usize| {
                                                    let mut ar = article_resource;
                                                    let Some(next) = crate::utils::markdown::toggle_task(&src, i) else {
                                                        // SPEC-12.5.2: the box has already flipped
                                                        // in the DOM; say nothing was saved and
                                                        // re-fetch to put it back.
                                                        tracing::warn!("kb task toggle {i} not found in article {aid}");
                                                        crate::hooks::toast::push_toast(
                                                            crate::components::AlertType::Error,
                                                            "Could not apply that change: the checklist has changed. Try again.".to_string(),
                                                        );
                                                        ar.restart();
                                                        return;
                                                    };
                                                    let aid = aid.clone();
                                                    spawn(async move {
                                                        #[cfg(feature = "app")]
                                                        {
                                                            let body = serde_json::json!({ "content": next });
                                                            let path = format!("/kb/articles/{aid}");
                                                            match crate::hooks::fetch::api::put_authed_typed::<
                                                                serde_json::Value,
                                                                _,
                                                            >(&path, &body)
                                                                .await
                                                            {
                                                                Ok(_) => ar.restart(),
                                                                Err(e) => {
                                                                    // SPEC-12.5.2: say it failed, then restore the box
                                                                    // The box has already flipped in the
                                                                    // DOM, so a silent failure leaves the
                                                                    // reader believing it saved. Say so,
                                                                    // then re-fetch to put it back.
                                                                    crate::hooks::toast::push_toast(
                                                                        crate::components::AlertType::Error,
                                                                        format!(
                                                                            "Could not save that change: {}",
                                                                            e.user_message()
                                                                        ),
                                                                    );
                                                                    ar.restart();
                                                                }
                                                            }
                                                        }
                                                        #[cfg(not(feature = "app"))]
                                                        let _ = (&aid, &mut ar);
                                                    });
                                                },
                                            }
                                        }
                                        if !is_contact {
                                            crate::pages::kb_inline::InlineComments {
                                                article_id: props.id.clone(),
                                                content: content.clone(),
                                                comments_resource,
                                                orphans: inline_orphans,
                                                focus_thread,
                                                on_changed: move |_| comments_resource.restart(),
                                            }
                                        }
                                    }
                                }
                            }
                            // The reader forms the opinion at the end
                            // of the article, so the vote asks for it there.
                            // Absent entirely on a single-user tenant, where a
                            // helpful score is just self-voting.
                            if show_rating {
                                div { class: "mt-8 pt-4 border-t border-line flex items-center gap-4 flex-wrap",
                                    p { class: "text-sm font-medium text-content", "Was this helpful?" }
                                    RatingBar {
                                        article_id: props.id.clone(),
                                        counts: rating,
                                        my_vote,
                                    }
                                }
                            }
                            // The discussion and the history as one stream at
                            // the foot of the article. Staff only: there is no
                            // customer-visible comment, and the routes refuse
                            // a contact bearer.
                            if !is_contact {
                                crate::pages::kb_activity::ArticleActivity {
                                    article: article.clone(),
                                    versions_resource,
                                    comments_resource,
                                    orphans: inline_orphans,
                                    focus_thread,
                                }
                            }
                        }
                        CollapsibleRail { side: RailSide::Right, collapsed: right_collapsed, open_overlay,
                            // Templated article picker: lets the reader
                            // fill the article's declared variables and
                            // asks the server for a fresh rendering on
                            // every change. Omitted entirely for an
                            // article that declares none, so a plain KB
                            // page is unchanged.
                            if !article.template_variables.is_empty() {
                                Card { title: "Fill in",
                                    crate::components::TemplateVariablesPanel {
                                        variables: article.template_variables.clone(),
                                        picks: tpl_picks,
                                        error: tpl_error.read().clone(),
                                        busy: tpl_busy(),
                                    }
                                }
                            }
                            // One column of actions that act on this
                            // article, above the read-only cards below.
                            Card { title: "Actions",
                                ArticleActions {
                                    article_id: props.id.clone(),
                                    article_title: article.title.clone(),
                                    confirming_delete,
                                    delete_error,
                                    delete_busy,
                                }
                            }
                            // What the tracked time says this
                            // procedure actually takes. Sits above the version
                            // history because it is the number the person
                            // about to do the work came here for.
                            MeasuredDurationCard { article_id: props.id.clone() }
                            // SPEC-12.4.3: staff only; the route refuses a contact bearer
                            // Which tickets lean on this article.
                            // Staff only: the route refuses a contact bearer.
                            if !is_contact {
                                LinkedTicketsCard { article_id: props.id.clone() }
                            }
                            // On a generic article, the per-company versions
                            // that hang off it, with a "Create a company
                            // version" affordance that opens the new-article
                            // form with parent + visibility pre-filled. The
                            // card renders its own empty state so the author
                            // can create the first one without first guessing
                            // that company versions exist. Hidden on a company
                            // version itself: the server one-level invariant
                            // means a child cannot have children.
                            // SPEC-12.13.7: only a generic article lists company versions
                            if !is_contact && article.parent_article_id.is_none() {
                                CompanyVersionsCard {
                                    parent_id: article.id,
                                    versions: children.clone(),
                                }
                            }
                            // The article's own headings, following
                            // the reader; above the history because it is about
                            // the text being read, not about its past.
                            ArticleToc { content: article.content.clone() }
                            // The history names staff; a contact
                            // session has no read on it (the route refuses a
                            // contact bearer) so it is not rendered there.
                            if !is_contact {
                                VersionHistoryCard {
                                    article: article.clone(),
                                    versions_resource,
                                    // SPEC-12.6.2: restart both resources after a restore
                                    on_restored: move |_| {
                                        article_resource.restart();
                                        versions_resource.restart();
                                    },
                                }
                            }
                        }
                    }
                }
            },
        }
    }
}

/// The measured duration for the request types this article
/// documents.
///
/// Reads `GET /kb/articles/{id}/measured-duration`, which aggregates the time
/// tracked against tickets that came from a client request form. Ad-hoc
/// tickets in the same category are excluded server-side, so this is a
/// measurement of the REQUEST TYPE rather than of the category.
///
/// The server defaults to a trailing 90 day window (an estimate needs a
/// sample, unlike the calendar-month accounting `/reports/request-types`
/// does), and always states the period it covered, which is rendered here so
/// the number is never ambiguous.
#[component]
// SPEC-12.5.4: failed is not the same as no data
fn MeasuredDurationCard(article_id: String) -> Element {
    let measured = use_resource(move || {
        let id = article_id.clone();
        async move {
            // SPEC-12.6.1: re-fetch on org switch or token swap
            let _gen = crate::hooks::fetch::active_tenant_generation();
            let _token = crate::hooks::fetch::api::current_access_token()?;
            crate::hooks::fetch::api::get_authed_typed::<ArticleMeasuredDuration>(&format!(
                "/kb/articles/{id}/measured-duration"
            ))
            .await
            // Best-effort: the card is omitted, the same as an article nobody
            // has timed yet.
            // SPEC-12.14.1: warn-level load failure
            .inspect_err(|e| tracing::warn!("kb measured duration load failed for {id}: {e}"))
            .ok()
        }
    });

    let snap = measured.read_unchecked();

    rsx! {
        Card { title: "Measured duration",
            match &*snap {
                None => rsx! {
                    p { class: "text-sm text-muted", "Loading…" }
                },
                // A failed fetch is not "no data": saying "no time measured
                // yet" when the request simply failed would be a confident
                // claim about something we did not manage to look at.
                Some(None) => rsx! {
                    p { class: "text-sm text-muted", "Could not load the measured duration." }
                },
                Some(Some(m)) => {
                    match m.average_minutes {
                        None => rsx! {
                            p { class: "text-sm text-content", "No time measured yet." }
                            p { class: "mt-1 text-xs text-subtle",
                                "Once requests using this procedure have time tracked against them, the typical duration appears here."
                            }
                        },
                        Some(avg) => {
                            // SPEC-12.13.13: populated duration display
                            let sample = m.ticket_count.unwrap_or(0);
                            let total = m.total_minutes.unwrap_or(0);
                            let avg_label = crate::utils::duration::fmt_duration(avg.round() as i64);
                            let total_label = crate::utils::duration::fmt_duration(total);
                            let noun = if sample == 1 { "request" } else { "requests" };
                            rsx! {
                                p { class: "text-2xl font-semibold text-content", "{avg_label}" }
                                p { class: "text-xs text-subtle", "typical, per request" }
                                p { class: "mt-3 text-sm text-muted",
                                    "{total_label} across {sample} {noun}"
                                }
                                p { class: "mt-1 text-xs text-subtle",
                                    "Measured {m.from} to {m.to}"
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

/// The id on the wrapper around the rendered article body, the
/// root the heading watcher observes inside. Upper-case on purpose: a
/// heading slug is lower-case, so no heading can carry this id.
pub(crate) const KB_ARTICLE_BODY_ID: &str = "kbArticleBody";

/// The table of contents, from the article's own headings,
/// nested by level, the current section marked, click to jump.
///
/// The list is a function of the Markdown (`utils::markdown::headings`,
/// the same pass the renderer assigns ids from), so it agrees with the
/// ids in the document by construction and survives any edit that leaves
/// a heading alone. The current section comes from
/// `platform::dom::watch_active_heading`, re-installed whenever the body
/// re-renders. The mark is a left border AND a weight change, and the link
/// carries `aria-current`, so it is not colour alone. A jump is an instant
/// `scrollIntoView`, which is what `prefers-reduced-motion` asks for and
/// costs nothing to honour. Nothing renders for an article with no
/// headings: an empty "On this page" would say the article has no shape.
#[component]
// SPEC-12.1.9: nothing without headings; click is intercepted
fn ArticleToc(content: String) -> Element {
    let headings = crate::utils::markdown::headings(&content);
    let mut active = use_signal(|| None::<String>);
    #[cfg(feature = "app")]
    {
        let on_active = EventHandler::new(move |id: String| active.set(Some(id)));
        let body = content.clone();
        use_effect(use_reactive!(|body| {
            // The body is the dependency: a different body means different
            // headings in the document, so the observer is rebuilt.
            let _ = body.len();
            crate::platform::dom::watch_active_heading(KB_ARTICLE_BODY_ID, on_active);
        }));
    }
    if headings.is_empty() {
        return rsx! {};
    }
    let min_level = headings.iter().map(|h| h.level).min().unwrap_or(1);
    rsx! {
        div { class: "rounded border border-line",
            p { class: "px-3 py-2 text-xs font-semibold uppercase tracking-wide text-muted border-b border-line",
                "On this page"
            }
            nav { "aria-label": "Table of contents", class: "py-1",
                ul { class: "text-xs",
                    for h in headings.iter() {
                        {
                            let id = crate::utils::markdown::heading_dom_id(&h.slug);
                            let is_active = active.read().as_deref() == Some(id.as_str());
                            let indent = toc_indent_rem(h.level, min_level);
                            let cls = if is_active {
                                "border-l-2 border-accent font-medium text-content"
                            } else {
                                "border-l-2 border-transparent text-muted hover:text-content"
                            };
                            let jump_to = id.clone();
                            let text = h.text.clone();
                            rsx! {
                                li { key: "{id}",
                                    a {
                                        href: "#{id}",
                                        class: "block py-1 pr-3 {cls}",
                                        style: "padding-left: {indent}rem",
                                        "aria-current": if is_active { "true" } else { "false" },
                                        onclick: move |e: MouseEvent| {
                                            // SPEC-12.4.4: keep the jump out of the router
                                            // The router must not see a hash
                                            // navigation; the jump is ours.
                                            e.prevent_default();
                                            crate::platform::dom::scroll_into_view(&jump_to, true);
                                            active.set(Some(jump_to.clone()));
                                        },
                                        "{text}"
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

/// How far a heading is indented for its level, in rem, with
/// the shallowest level in the article flush against the card's padding
/// so an article that starts at `##` does not open with a gap.
// SPEC-12.13.14: indent by heading depth
fn toc_indent_rem(level: u8, min_level: u8) -> f32 {
    0.75 + 0.75 * f32::from(level.saturating_sub(min_level))
}

/// What a linked ticket's relation to the article means.
// SPEC-12.13.8: relation wording
fn relation_label(relation: &str) -> &str {
    match relation {
        "source" => "Opened from this article",
        "procedure" => "Works this procedure",
        other => other,
    }
}

/// The tickets that reference this article, open
/// first as the server lists them. A closed ticket keeps its link and its
/// text, de-emphasised and with the key struck through; the panel is
/// about whether the article is load-bearing, and a closed ticket is
/// still evidence that it was.
#[component]
// SPEC-12.13.8: states and closed-ticket styling
fn LinkedTicketsCard(article_id: String) -> Element {
    let tickets = use_resource(use_reactive!(|article_id| async move {
        // SPEC-12.6.1: re-fetch on org switch or token swap
        let _gen = crate::hooks::fetch::active_tenant_generation();
        crate::hooks::fetch::api::get_all_authed::<KbArticleTicket>(&format!(
            "/kb/articles/{article_id}/tickets"
        ))
        .await
        .inspect_err(|e| tracing::error!("kb linked tickets load failed for {article_id}: {e}"))
        .ok()
    }));
    let snap = tickets.read_unchecked();
    rsx! {
        Card { title: "Linked tickets",
            match &*snap {
                None => rsx! {
                    p { class: "text-xs text-subtle", "Loading…" }
                },
                Some(None) => rsx! {
                    ErrorBanner { "Could not load linked tickets." }
                },
                Some(Some(rows)) if rows.is_empty() => rsx! {
                    p { class: "text-xs text-subtle", "No ticket references this article yet." }
                },
                Some(Some(rows)) => rsx! {
                    ul { class: "divide-y divide-line -my-2",
                        for t in rows.iter() {
                            {
                                let key = t.id.to_string();
                                let closed = t.status_is_closed;
                                let key_class = if closed {
                                    "font-medium text-muted line-through hover:text-content"
                                } else {
                                    "font-medium text-accent hover:opacity-90"
                                };
                                let title_class = if closed { "text-subtle truncate" } else { "text-content truncate" };
                                let relation = relation_label(&t.relation).to_string();
                                let variant = crate::components::ticket_status_badge(&t.status);
                                rsx! {
                                    li { key: "{key}", class: "py-2 text-xs",
                                        div { class: "flex items-center justify-between gap-2",
                                            Link {
                                                to: Route::TicketDetail { id: t.id.to_string() },
                                                class: "{key_class}",
                                                "{t.ticket_number}"
                                            }
                                            Badge { variant, "{t.status}" }
                                        }
                                        p { class: "mt-0.5 {title_class}", "{t.title}" }
                                        p { class: "text-subtle", "{relation}" }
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

/// Right-rail card listing the per-company versions of a generic article.
///
/// Each row names the companies the child is scoped to (reusing
/// `KbArticle::company_names` from the server) and links to the variant's
/// detail. An article with no children renders an explicit empty state plus
/// the "Create a company version" action, so the affordance to make the
/// first one is discoverable from the generic article itself rather than
/// hiding behind a non-existent list.
///
/// Child rows come from the shared `tree_articles_resource` on the detail
/// page, so this card itself issues no network request.
#[component]
// SPEC-12.13.7: children list and create link
fn CompanyVersionsCard(parent_id: uuid::Uuid, versions: Vec<KbArticle>) -> Element {
    let can_write = crate::hooks::use_auth().read().can_write();
    rsx! {
        Card { title: "Company versions",
            if versions.is_empty() {
                p { class: "text-xs text-subtle",
                    "No company versions yet."
                }
            } else {
                ul { class: "divide-y divide-line -my-2",
                    for child in versions.iter() {
                        {
                            let key = child.id.to_string();
                            let href = child.id.to_string();
                            let scope_label = if child.company_names.is_empty() {
                                if child.company_ids.is_empty() {
                                    "No companies scoped".to_string()
                                } else {
                                    format!("{} scoped company ids", child.company_ids.len())
                                }
                            } else {
                                child.company_names.join(", ")
                            };
                            rsx! {
                                li { key: "{key}", class: "py-2 text-xs",
                                    Link {
                                        to: Route::KBArticleDetail { id: href },
                                        class: "font-medium text-accent hover:opacity-90",
                                        "{child.title}"
                                    }
                                    p { class: "mt-0.5 text-subtle", "{scope_label}" }
                                }
                            }
                        }
                    }
                }
            }
            if can_write {
                div { class: "mt-3",
                    Link {
                        to: Route::KBArticleNew {
                            parent_article_id: parent_id.to_string(),
                            visibility: "client_specific".to_string(),
                        },
                        class: "text-xs text-accent hover:underline",
                        "Create a company version"
                    }
                }
            }
        }
    }
}

/// What a version row leads with.
// SPEC-12.13.9: version row wording
pub(crate) fn change_kind_label(kind: &str, restored_from: Option<i32>) -> String {
    match (kind, restored_from) {
        ("create", _) => "Created".to_string(),
        ("restore", Some(n)) => format!("Restored from v{n}"),
        ("restore", None) => "Restored".to_string(),
        _ => "Edited".to_string(),
    }
}

/// A name the server sent, "Unknown" when it sent none. The server already
/// prints "Unknown" for a user row that is gone; this covers a build of the
/// server from before it sent names at all.
///
/// When the server dropped a name, log the substitution through the shared
/// helper so the "Unknown" fallback is findable. Called with
/// `surface` naming the KB subsite; the version-history row does not carry
/// an id, so dedup keys on `(surface, None)` for the page load.
pub(crate) fn person_label(name: Option<&str>) -> String {
    person_label_logged(name, "kb.person")
}

// SPEC-12.13.9: Unknown plus an unresolved-reference log
pub(crate) fn person_label_logged(name: Option<&str>, surface: &str) -> String {
    match name.map(str::trim).filter(|n| !n.is_empty()) {
        Some(n) => n.to_string(),
        None => {
            let _ = crate::utils::unresolved(surface, "user", None, "Unknown");
            "Unknown".to_string()
        }
    }
}

/// The body of one version against another, line by line, the
/// rewritten lines refined to their words. Folds long unchanged stretches
/// to three lines of context so a one-line edit in a long article does not
/// print the article. Removed and added lines carry a `-` / `+` gutter as
/// well as a tint, so colour is not the only signal.
#[component]
pub(crate) fn LineDiffView(old: String, new: String) -> Element {
    use crate::utils::line_diff::{diff_lines, fold, LineKind, Row};
    use crate::utils::word_diff::Piece;
    let diff = diff_lines(&old, &new);
    let rows = fold(&diff, 3);
    rsx! {
        div { class: "rounded border border-line overflow-hidden",
            p { class: "px-3 py-1.5 text-xs text-muted border-b border-line bg-surface-2",
                "+{diff.added} / -{diff.removed} lines"
            }
            if diff.is_empty() {
                p { class: "px-3 py-2 text-xs text-subtle", "No differences in the body." }
            } else {
                div { class: "max-h-[60vh] overflow-auto font-mono text-xs leading-5",
                    for (idx , row) in rows.iter().enumerate() {
                        match row {
                            Row::Folded(n) => rsx! {
                                div { key: "{idx}", class: "px-3 py-1 text-subtle italic bg-surface-2",
                                    "… {n} unchanged lines"
                                }
                            },
                            Row::Line(line) => {
                                let (marker, cls) = match line.kind {
                                    LineKind::Same => (" ", "text-content"),
                                    LineKind::Removed => ("-", "bg-red-100 text-red-900 dark:bg-red-900/40 dark:text-red-200"),
                                    LineKind::Added => ("+", "bg-green-100 text-green-900 dark:bg-green-900/40 dark:text-green-200"),
                                };
                                rsx! {
                                    div { key: "{idx}", class: "flex whitespace-pre-wrap break-words {cls}",
                                        span { class: "w-5 shrink-0 select-none text-center", "{marker}" }
                                        span { class: "flex-1 min-w-0 pr-3",
                                            if let Some(pieces) = &line.pieces {
                                                for piece in pieces.iter() {
                                                    match piece {
                                                        Piece::Removed(t) => rsx! {
                                                            span { class: "line-through bg-red-200 dark:bg-red-800/60 rounded-sm", "{t}" }
                                                        },
                                                        Piece::Added(t) => rsx! {
                                                            span { class: "bg-green-200 dark:bg-green-800/60 rounded-sm", "{t}" }
                                                        },
                                                        Piece::Same(t) => rsx! {
                                                            span { "{t}" }
                                                        },
                                                    }
                                                }
                                            } else {
                                                "{line.text}"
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

/// The article's version history.
///
/// Each row says who wrote the version, when, what kind of change it was,
/// why (the change note) and how many lines it added and removed against
/// the version before it. The row for the live article is marked and has
/// no actions; every other row can be compared with the live article, and
/// restored only after a dialog has shown exactly what the restore will
/// change (the live body against that version, the same diff the compare
/// shows the other way round) and taken an optional note. Restore stays a
/// new version, never a truncation, which the server guarantees. A failed
/// restore is reported inside the dialog (per the project-wide rule) instead of
/// being swallowed as it was before this.
#[component]
// SPEC-12.1.10: version list, compare and restore
fn VersionHistoryCard(
    article: KbArticle,
    versions_resource: Resource<Option<Vec<KbArticleVersion>>>,
    on_restored: EventHandler<()>,
) -> Element {
    let snap = versions_resource.read_unchecked();
    let mut comparing = use_signal(|| None::<i32>);
    let mut restore_target = use_signal(|| None::<i32>);
    let mut restore_note = use_signal(String::new);
    let mut restore_busy = use_signal(|| false);
    let mut restore_error = use_signal(String::new);
    // Block version restore while the server is unreachable.
    // SPEC-12.4.1: disabled while the server is unreachable
    let can_mutate = crate::hooks::use_can_mutate();
    // Hide Restore for ReadOnly callers; Compare stays as a read.
    let can_write = crate::hooks::use_auth().read().can_write();

    let current_version = article.current_version;
    let live_title = article.title.clone();
    let live_content = article.content.clone();
    let article_id = article.id.to_string();
    let versions: Vec<KbArticleVersion> = match &*snap {
        Some(Some(v)) => v.clone(),
        _ => Vec::new(),
    };
    let find = |n: i32| versions.iter().find(|v| v.version_number == n).cloned();

    rsx! {
        div { class: "rounded border border-line",
            p { class: "px-3 py-2 text-xs font-semibold uppercase tracking-wide text-muted border-b border-line",
                "Versions"
            }
            match &*snap {
                None => rsx! {
                    p { class: "px-3 py-3 text-xs text-subtle", "Loading…" }
                },
                Some(None) => rsx! {
                    ErrorBanner { "Could not load version history." }
                },
                Some(Some(page)) if page.is_empty() => rsx! {
                    p { class: "px-3 py-3 text-xs text-subtle", "No prior versions." }
                },
                Some(Some(page)) => {
                    // Ordered version_number DESC, so the row after this one
                    // is the version before it.
                    let rows = page.clone();
                    rsx! {
                        ul { class: "divide-y divide-line",
                            for (idx , version) in rows.iter().enumerate() {
                                {
                                    let key = version.id.to_string();
                                    let n = version.version_number;
                                    let is_current = n == current_version;
                                    let previous = rows.get(idx + 1);
                                    let delta = previous.map(|p| {
                                        let d = crate::utils::line_diff::diff_lines(&p.content, &version.content);
                                        (d.added, d.removed)
                                    });
                                    let title_changed = previous.is_some_and(|p| p.title != version.title);
                                    // SPEC-12.13.9: version row content
                                    let kind = change_kind_label(&version.change_kind, version.restored_from_version);
                                    let who = person_label_logged(
                                        version.edited_by_name.as_deref(),
                                        "kb.version_editor",
                                    );
                                    let when = when_label(&version.created_at);
                                    let when_iso = version.created_at.map(|d| d.to_rfc3339()).unwrap_or_default();
                                    let note = version
                                        .change_note
                                        .as_deref()
                                        .map(str::trim)
                                        .filter(|s| !s.is_empty())
                                        .map(str::to_string);
                                    let title = version.title.clone();
                                    rsx! {
                                        li { key: "{key}", class: "px-3 py-2 text-xs",
                                            div { class: "flex items-center justify-between gap-2",
                                                div { class: "flex items-center gap-2",
                                                    span { class: "font-medium text-content", "v{n}" }
                                                    if is_current {
                                                        Badge { variant: BadgeVariant::Gray, "Current" }
                                                    }
                                                }
                                                if !is_current {
                                                    div { class: "flex items-center gap-1",
                                                        Button {
                                                            variant: ButtonVariant::Link,
                                                            size: ButtonSize::Small,
                                                            onclick: move |_| comparing.set(Some(n)),
                                                            "Compare"
                                                        }
                                                        if can_write {
                                                            Button {
                                                                variant: ButtonVariant::Link,
                                                                size: ButtonSize::Small,
                                                                // Block restore while the server is unreachable.
                                                                disabled: !can_mutate,
                                                                title: (!can_mutate).then(|| "Can't restore while the server is unreachable".to_string()),
                                                                onclick: move |_| {
                                                                    restore_note.set(String::new());
                                                                    restore_error.set(String::new());
                                                                    restore_target.set(Some(n));
                                                                },
                                                                "Restore"
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                            p { class: "mt-0.5 text-content", "{kind} by {who}" }
                                            p { class: "text-subtle",
                                                time { datetime: "{when_iso}", "{when}" }
                                            }
                                            if let Some((added, removed)) = delta {
                                                p { class: "text-subtle", "+{added} / -{removed} lines" }
                                            }
                                            if title_changed {
                                                p { class: "text-subtle truncate", "Title: {title}" }
                                            }
                                            if let Some(note) = note {
                                                p { class: "mt-0.5 italic text-muted", "\u{201c}{note}\u{201d}" }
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

        // SPEC-12.13.10: compare modal
        // A version against the live article.
        if let Some(n) = comparing() {
            if let Some(version) = find(n) {
                Modal {
                    open: true,
                    title: format!("v{n} compared with the current article"),
                    size: ModalSize::XLarge,
                    onclose: move |_| comparing.set(None),
                    div { class: "space-y-3",
                        if version.title != live_title {
                            p { class: "text-sm",
                                span { class: "text-muted", "Title: " }
                                // Trailing space on the visible old value, so
                                // assistive tech reads the two titles with a gap.
                                span { class: "line-through text-subtle", "{version.title} " }
                                span { aria_hidden: "true", "\u{2192} " }
                                span { "{live_title}" }
                            }
                        }
                        p { class: "text-xs text-muted", "Lines removed are in v{n} only; lines added are in the current article only." }
                        LineDiffView { old: version.content.clone(), new: live_content.clone() }
                    }
                }
            }
        }

        // SPEC-12.13.10: restore dialog with diff and optional note
        // What the restore will change, before it changes it.
        if let Some(n) = restore_target() {
            if let Some(version) = find(n) {
                {
                    // SPEC-12.9.2: a restore records a new version
                    let next = current_version + 1;
                    let id = article_id.clone();
                    let target_content = version.content.clone();
                    rsx! {
                        ConfirmDialog {
                            open: true,
                            title: format!("Restore v{n}?"),
                            message: format!("The article goes back to what version {n} says. That is recorded as v{next}; nothing is deleted."),
                            confirm_text: "Restore",
                            loading: restore_busy(),
                            error: restore_error(),
                            body: rsx! {
                                div { class: "space-y-3",
                                    if version.title != live_title {
                                        p { class: "text-sm",
                                            span { class: "text-muted", "Title: " }
                                            span { class: "line-through text-subtle", "{live_title} " }
                                            span { aria_hidden: "true", "\u{2192} " }
                                            span { "{version.title}" }
                                        }
                                    }
                                    LineDiffView { old: live_content.clone(), new: target_content.clone() }
                                    crate::components::Input {
                                        name: "change_note",
                                        label: "Why? (optional)",
                                        placeholder: "e.g. the later edit dropped the warning",
                                        maxlength: 500i64,
                                        value: restore_note(),
                                        oninput: move |e: FormEvent| restore_note.set(e.value()),
                                    }
                                }
                            },
                            onconfirm: move |_| {
                                // SPEC-12.6.3: ignore a second concurrent restore
                                if restore_busy() {
                                    return;
                                }
                                restore_busy.set(true);
                                restore_error.set(String::new());
                                let id = id.clone();
                                let note = restore_note.read().trim().to_string();
                                spawn(async move {
                                    #[cfg(feature = "app")]
                                    {
                                        let path = format!("/kb/articles/{id}/versions/{n}/restore");
                                        let body = crate::modules::kb::RestoreKbArticleVersionRequest {
                                            change_note: (!note.is_empty()).then_some(note),
                                        };
                                        match crate::hooks::fetch::api::post_authed_typed::<KbArticleVersion, _>(&path, &body).await {
                                            Ok(_) => {
                                                restore_target.set(None);
                                                on_restored.call(());
                                            }
                                            Err(err) => {
                                                tracing::error!("kb version restore failed for {id} v{n}: {err}");
                                                restore_error.set(format!("Could not restore: {}", err.user_message()));
                                            }
                                        }
                                    }
                                    #[cfg(not(feature = "app"))]
                                    {
                                        let _ = (&id, &note);
                                    }
                                    restore_busy.set(false);
                                });
                            },
                            oncancel: move |_| restore_target.set(None),
                        }
                    }
                }
            }
        }
    }
}

// ============================================================================
// New / edit article pages
// ============================================================================

/// Editable form values shared by the new and edit flows.
#[derive(Clone, Debug, Default, PartialEq)]
struct ArticleFormValues {
    title: String,
    slug: String,
    summary: String,
    category_id: String,
    visibility: String,
    status: String,
    content: String,
    tags: String,
    /// The company scope for a `client_specific` article, as
    /// `(id, name)` pairs in selection order. A pair with an empty name is an
    /// id whose lookup failed; the id is kept so saving cannot drop it.
    companies: Vec<(String, String)>,
    /// The parent article this one is a company-specific version of, or empty
    /// for a top-level article. On a Create flow, pre-filled from the query
    /// string the "Create a company version" link appends; the form submits
    /// it on save and otherwise does not expose it as an editable field
    /// (promoting a child to a top-level article is a human move handled
    /// server-side).
    parent_article_id: String,
    /// Declared template variables, round-tripped on edit so the admin
    /// sees the stored set and can add / change / delete rows.
    template_variables: Vec<KbTemplateVariable>,
}

#[derive(Clone, Debug, PartialEq)]
enum ArticleFormMode {
    Create,
    Edit { id: String },
}

/// New article page.
///
/// Query params let a caller (today only the "Create a company version"
/// affordance on a generic article's detail page) prefill the parent article
/// and the visibility; both are optional strings and empty means "no
/// prefill". A pre-filled visibility stays editable in the form, so an
/// author can override.
#[component]
// SPEC-12.1.6: create mode with query prefills
pub fn KBArticleNewPage(parent_article_id: String, visibility: String) -> Element {
    use_page_title("New Article");
    // ReadOnly cannot create; the form is only useful to mutating callers.
    if !crate::hooks::use_auth().read().can_write() {
        return rsx! {
            PageHeader { title: "New Article" }
            Card {
                p { class: "text-sm text-muted",
                    "You don't have permission to create articles."
                }
            }
        };
    }
    // SPEC-12.1.6: blank visibility seeds internal
    let seeded_visibility = if visibility.trim().is_empty() {
        "internal".to_string()
    } else {
        visibility
    };
    // N/A for a ContentUnavailable swap - this page fetches no
    // primary resource of its own (it is a static wrapper around the create
    // form). ArticleForm owns the only mutation (Publish) and disables it via
    // `can_mutate`; its category dropdown is a secondary lookup that degrades
    // to "Uncategorized".
    rsx! {
        PageHeader { title: "New Article", subtitle: "Create a new knowledge base article" }
        ArticleForm {
            initial: ArticleFormValues {
                visibility: seeded_visibility,
                status: "draft".to_string(),
                parent_article_id,
                ..Default::default()
            },
            mode: ArticleFormMode::Create,
        }
    }
}

/// Edit article page.
#[derive(Props, Clone, PartialEq)]
pub struct KBArticleEditPageProps {
    pub id: String,
}

#[component]
// SPEC-12.1.6: edit mode
pub fn KBArticleEditPage(props: KBArticleEditPageProps) -> Element {
    use_page_title("Edit Article");
    // ReadOnly cannot edit; the form is only useful to mutating callers.
    let can_write = crate::hooks::use_auth().read().can_write();
    let id_for_resource = props.id.clone();
    let id_for_form = props.id.clone();
    let article_resource = use_resource(move || {
        let id = id_for_resource.clone();
        async move {
            // SPEC-12.6.1: re-fetch on org switch or token swap
            let _gen = crate::hooks::fetch::active_tenant_generation();
            // Subscribe to reachability so the article (this edit page's
            // primary resource) auto-refetches on reconnect.
            let _reachable = crate::hooks::use_server_reachable();
            match crate::hooks::fetch::api::get_authed::<KbArticle>(&format!("/kb/articles/{id}"))
                .await
            {
                // Resolve the company scope in the same pass, so
                // the form mounts with its company rows already seeded (its
                // signals seed once, from `initial`).
                Ok(article) => {
                    // SPEC-12.1.6: scope names resolved in the same pass
                    let companies = resolve_company_names(&article.company_ids).await;
                    Some((article, companies))
                }
                Err(err) => {
                    // SPEC-12.14.1: warn-level load failure
                    tracing::warn!("edit article load failed for {id}: {err}");
                    None
                }
            }
        }
    });
    let snap = article_resource.read_unchecked();

    // The fetched article is this edit page's PRIMARY resource. A
    // failed load while the server is flagged down is an outage, not a missing
    // article - render the honest unavailable state. A 4xx/404 while still
    // reachable keeps the "Could not load article" arm below. The category
    // dropdown inside ArticleForm is a SECONDARY lookup that degrades to
    // "Uncategorized"; ArticleForm disables its own submit via `can_mutate`.
    let reachable = crate::hooks::use_server_reachable();
    let edit_fetch_failed = matches!(*snap, Some(None));
    // SPEC-12.5.1: unavailable state only for a failed fetch while down
    if edit_fetch_failed && !reachable {
        return rsx! {
            crate::components::ContentUnavailable { title: "Edit Article".to_string() }
        };
    }
    // ReadOnly cannot edit; the form is only useful to mutating callers.
    // Gate rendered after all hooks to keep hook order stable.
    if !can_write {
        return rsx! {
            PageHeader { title: "Edit Article" }
            Card {
                p { class: "text-sm text-muted",
                    "You don't have permission to edit articles."
                }
            }
        };
    }

    // The trail this screen never had.
    let record_label = match &*snap {
        // The resource yields `(article, tag pairs)`, so the title is `.0`.
        Some(Some((article, _))) if !article.title.trim().is_empty() => article.title.clone(),
        _ => "Article".to_string(),
    };
    let crumbs = vec![
        crate::components::BreadcrumbItem {
            label: "Knowledge Base".to_string(),
            route: Some(Route::KBArticleList {
                q: String::new(),
                tag: String::new(),
                category: String::new(),
            }),
        },
        crate::components::BreadcrumbItem {
            label: record_label,
            route: Some(Route::KBArticleDetail {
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
            title: "Edit Article",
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
                        ErrorBanner { class: "mb-3", "Could not load article." }
                        Link {
                            to: Route::KBHome {},
                            class: "text-sm text-accent hover:opacity-90",
                            "Back to knowledge base"
                        }
                    }
                }
            },
            Some(Some((article, companies))) => {
                // SPEC-12.11.10: prefill from the loaded article
                let initial = ArticleFormValues {
                    title: article.title.clone(),
                    slug: article.slug.clone(),
                    summary: article.summary.clone().unwrap_or_default(),
                    category_id: article.category_id.map(|c| c.to_string()).unwrap_or_default(),
                    visibility: if article.visibility.is_empty() {
                        "internal".to_string()
                    } else {
                        article.visibility.clone()
                    },
                    status: if article.status.is_empty() {
                        "draft".to_string()
                    } else {
                        article.status.clone()
                    },
                    content: article.content.clone(),
                    tags: article.tags.join(", "),
                    companies: companies.clone(),
                    // The edit form does not expose the parent as an
                    // editable field; empty here maps to `None` on the
                    // update request, which leaves the stored value alone.
                    parent_article_id: String::new(),
                    template_variables: article.template_variables.clone(),
                };
                let id = id_for_form.clone();
                rsx! {
                    ArticleForm {
                        initial,
                        mode: ArticleFormMode::Edit { id },
                    }
                }
            },
        }
    }
}

#[derive(Props, Clone, PartialEq)]
struct ArticleFormProps {
    initial: ArticleFormValues,
    mode: ArticleFormMode,
}

#[component]
fn ArticleForm(props: ArticleFormProps) -> Element {
    let initial = props.initial.clone();
    let mode = props.mode.clone();

    let mut title = use_signal(|| initial.title.clone());
    let mut slug = use_signal(|| initial.slug.clone());
    let mut summary = use_signal(|| initial.summary.clone());
    let mut category_id = use_signal(|| initial.category_id.clone());
    let mut visibility = use_signal(|| {
        if initial.visibility.is_empty() {
            "internal".to_string()
        } else {
            initial.visibility.clone()
        }
    });
    let mut status = use_signal(|| {
        if initial.status.is_empty() {
            "draft".to_string()
        } else {
            initial.status.clone()
        }
    });
    let mut content = use_signal(|| initial.content.clone());
    let mut tags = use_signal(|| initial.tags.clone());
    // Why this edit was made, for the version it creates. Not part
    // of `initial` and not part of `dirty`: a note with nothing else changed
    // saves nothing, because the server stores it only on a new version.
    let mut change_note = use_signal(String::new);
    let mut is_submitting = use_signal(|| false);
    let mut error = use_signal(String::new);
    // Per-field inline error slots, fed by the FormGuard on submit.
    let mut title_error = use_signal(String::new);
    let mut content_error = use_signal(String::new);
    // The company scope of a `client_specific` article. `companies` is the
    // selection (kept across a visibility change, so switching back restores
    // it), `adding_company` opens the picker, `company_add_note` carries
    // the "already selected" reply, and `company_error` is the picker's
    // inline slot.
    let mut companies = use_signal(|| initial.companies.clone());
    let mut adding_company = use_signal(|| false);
    let mut company_add_note = use_signal(String::new);
    let mut company_error = use_signal(String::new);
    // Template variables, as rows the admin can add / edit / delete.
    // `allowed_values` is held as a comma-separated string on the row so
    // the chip-list input matches how tags are already entered on this
    // form; it is split on save. `*_errors` is a parallel vec of
    // per-row server messages (422 field errors land here), reset on
    // the next submit so a corrected row no longer carries its old
    // complaint. The empty default on create flows means the editor
    // starts with no rows and the author presses "Add variable" to
    // declare the first one.
    let mut template_vars = use_signal(|| initial.template_variables.clone());
    let mut template_var_allowed_raw: Signal<Vec<String>> = use_signal(|| {
        initial
            .template_variables
            .iter()
            .map(|v| v.allowed_values.join(", "))
            .collect()
    });
    let mut template_var_errors: Signal<Vec<String>> =
        use_signal(|| vec![String::new(); initial.template_variables.len()]);
    let mut template_vars_banner = use_signal(String::new);
    // The parent article the new article is a company-specific version of,
    // seeded from the "Create a company version" affordance's query string.
    // The form itself does not expose it as an editable field: changing the
    // parent of an existing article is a human move. On an Edit flow this
    // stays empty, which maps to `parent_article_id: None` on the update
    // request, which leaves the stored value unchanged.
    let parent_article_id_seed = use_signal(|| initial.parent_article_id.clone());

    // Category dropdown options, fetched live.
    // Shared kb-categories cache, not a per-page fetch.
    let categories_resource = crate::hooks::use_kb_categories(true);
    let categories: Vec<KbCategory> = categories_resource
        .read_unchecked()
        .clone()
        .unwrap_or_default();
    let mut category_options = vec![SelectOption::new("", "Uncategorized")];
    for c in categories.iter() {
        category_options.push(SelectOption::new(c.id.to_string(), c.name.clone()));
    }

    let visibility_options = vec![
        SelectOption::new("internal", "Internal"),
        SelectOption::new("public", "Public"),
        SelectOption::new("client_specific", "Client-specific"),
    ];
    let status_options = vec![
        SelectOption::new("draft", "Draft"),
        SelectOption::new("published", "Published"),
        SelectOption::new("archived", "Archived"),
    ];

    // The article's id, which is NOT the same thing as the form's
    // mode. An image upload needs an id (`POST /kb/articles/{id}/attachments`,
    // and `article_id` is NOT NULL), and a new article has none until it is
    // saved, so the first upload on a new article creates it as a draft and
    // records the id here. From that moment the form is editing a real row
    // while still saying Create in its mode, so everything that decides
    // between POST and DELETE reads THIS rather than the mode.
    let mut article_id = use_signal(|| match &props.mode {
        ArticleFormMode::Edit { id } => Some(id.clone()),
        ArticleFormMode::Create => None,
    });
    // Whether that row exists only because an upload needed somewhere to put a
    // file. If the author then discards, the row is litter and gets deleted;
    // an article they opened for editing obviously does not.
    let mut auto_created = use_signal(|| false);

    // The inline comments on the article being edited, so the
    // preview can show their highlights and the save can say which of them
    // the edit orphans. None on a create: there is nothing anchored yet.
    let edit_id_for_comments = match &props.mode {
        ArticleFormMode::Edit { id } => Some(id.clone()),
        ArticleFormMode::Create => None,
    };
    // `Ok(vec![])` on a create (nothing is anchored yet), `Err` when the fetch
    // failed, so the save can tell "no comments" from "could not check".
    let inline_comments = use_resource(use_reactive!(|edit_id_for_comments| async move {
        // SPEC-12.6.1: re-fetch on org switch or token swap
        let _gen = crate::hooks::fetch::active_tenant_generation();
        let Some(id) = edit_id_for_comments else {
            return Ok(Vec::new());
        };
        crate::hooks::fetch::api::get_authed_typed::<Vec<crate::modules::kb::KbComment>>(&format!(
            "/kb/articles/{id}/comments"
        ))
        .await
        .inspect_err(|e| tracing::warn!("kb comments for the editor failed for {id}: {e}"))
        .map_err(|e| e.user_message())
    }));
    // The quotes the pending save would orphan; non-empty opens the dialog.
    let mut orphan_warning = use_signal(Vec::<String>::new);
    // Why the orphan check could not run; non-empty opens its own dialog.
    let mut orphan_check_error = use_signal(String::new);
    let saved_content = initial.content.clone();

    // SPEC-12.11.6: preview highlights, edit only
    // The preview shows the inline highlights. The editor owns
    // the preview pane and re-renders it on every keystroke, which drops the
    // marks, so a loop re-places them: when the body or an anchor changed,
    // or when the pane is showing with no marks on it (the author switched
    // to Preview), never more often than every 700ms. The loop dies with the
    // form. Nothing is placed for a create, which has no anchors.
    #[cfg(feature = "app")]
    if edit_id_for_comments.is_some() {
        use_effect(move || {
            spawn(async move {
                let preview = crate::components::markdown_editor_preview_id(KB_SOURCE_ID);
                let mut last: Option<u64> = None;
                loop {
                    crate::platform::timer::sleep_ms(700).await;
                    let roots: Vec<crate::modules::kb::KbComment> = inline_comments
                        .read_unchecked()
                        .clone()
                        .and_then(Result::ok)
                        .unwrap_or_default();
                    if !roots.iter().any(|c| c.anchor.is_some() && !c.deleted) {
                        continue;
                    }
                    let body = content.read().clone();
                    let key = {
                        use std::hash::{Hash, Hasher};
                        let mut h = std::collections::hash_map::DefaultHasher::new();
                        body.hash(&mut h);
                        roots.len().hash(&mut h);
                        h.finish()
                    };
                    let present = crate::platform::anchor_dom::mark_positions(&preview).await;
                    if last == Some(key) && !present.is_empty() {
                        continue;
                    }
                    let Some(text) = crate::platform::anchor_dom::text_of(&preview).await else {
                        continue;
                    };
                    crate::platform::anchor_dom::clear_highlights(&preview);
                    let (specs, _) = crate::pages::kb_inline::place(&text, &roots);
                    crate::platform::anchor_dom::apply_highlights(&preview, &specs);
                    last = Some(key);
                }
            });
        });
    }
    // Surfaced under the body field. Uploads are not silent: a failure has to
    // say so, because the author is watching for an image to appear.
    let mut upload_error = use_signal(String::new);
    let mut uploading = use_signal(|| false);

    // Whether the metadata block is expanded.
    //
    // This is a REAL state, seeded once from the article the form
    // opened with, not a value derived per render from whether the form is
    // finished. It used to be `incomplete || meta_open()`, and the Title field
    // auto-fills the Slug, so the first character typed into a new article made
    // Title AND Slug non-empty in one event, flipped the panel to `hidden`, and
    // took the focused input with it. One keystroke, because the slug is
    // derived rather than typed.
    //
    // A new article starts open (there is nothing yet to summarise); an
    // existing one starts collapsed.
    let mut meta_open = use_signal(|| meta_must_be_open(&initial.title, &initial.slug));
    // An unfinished form OPENS the panel and never closes it.
    // Closing is the button's job alone: anything else can close the panel
    // around the field the author is typing in, which is the bug above.
    // Opening is safe because it never moves focus.
    use_effect(move || {
        if meta_must_be_open(&title.read(), &slug.read()) {
            meta_open.set(true);
        }
    });
    // Who can be mentioned, through the shared hook so the editor, the
    // renderer and the ticket description all read one list from one
    // endpoint. An empty list disables the autocomplete entirely, which is
    // the right degrade because a handle typed by hand still resolves at
    // render time.
    let mention_people = crate::hooks::use_mention_directory(true);

    // Cancel with unsaved work asks first.
    let mut confirming_cancel = use_signal(|| false);

    // Is anything unsaved? Compares every field to what the form
    // opened with, the same shape the company form uses, with the two
    // blank-reads-as-default cases (visibility, status) handled so opening a
    // fresh form and leaving is not "unsaved changes".
    let initial_for_dirty = initial.clone();
    // SPEC-12.11.4: dirty state
    let dirty = use_memo(move || {
        if is_submitting() {
            return false;
        }
        let default_visibility =
            initial_for_dirty.visibility.is_empty() && *visibility.read() == "internal";
        let default_status = initial_for_dirty.status.is_empty() && *status.read() == "draft";
        *title.read() != initial_for_dirty.title
            || *slug.read() != initial_for_dirty.slug
            || *summary.read() != initial_for_dirty.summary
            || *category_id.read() != initial_for_dirty.category_id
            || (*visibility.read() != initial_for_dirty.visibility && !default_visibility)
            || (*status.read() != initial_for_dirty.status && !default_status)
            || *content.read() != initial_for_dirty.content
            || *tags.read() != initial_for_dirty.tags
            || *companies.read() != initial_for_dirty.companies
            || *template_vars.read() != initial_for_dirty.template_variables
    });
    // The browser-level half: a tab close or reload still prompts. It does NOT
    // cover Cancel, because `beforeunload` never fires on an in-app route
    // change, which is why Cancel gets its own dialog below.
    // SPEC-12.11.4: browser-level unsaved guard
    crate::hooks::use_unsaved_guard(dirty.into());

    let navigator = use_navigator();
    let is_edit = matches!(mode, ArticleFormMode::Edit { .. });
    // In edit mode the slug is already published, so start it touched so
    // typing a new title never clobbers an existing URL slug.
    let mut slug_touched = use_signal(|| is_edit);
    let submit_label = if is_edit { "Save Changes" } else { "Publish" };
    // Cancel returns to what the user was editing. Not browser
    // history: a deep link or a reload leaves no meaningful previous entry.
    let cancel_route = match &mode {
        ArticleFormMode::Edit { id } => Route::KBArticleDetail { id: id.clone() },
        ArticleFormMode::Create => Route::KBHome {},
    };
    // Block create / update while the server is unreachable.
    // SPEC-12.4.1: disabled while the server is unreachable
    let can_mutate = crate::hooks::use_can_mutate();

    // Take a file from the author's machine and put it in the body.
    //
    // The awkward part is not the upload, it is that the upload route is
    // `POST /kb/articles/{id}/attachments` and a new article has no id. So the
    // first upload on a new article CREATES it, as a draft, and the form
    // carries on editing that row. Two consequences worth stating because
    // neither is invisible to the author: their work is saved from that moment,
    // and if they then discard, the row has to be cleaned up (see the Cancel
    // handler below).
    //
    // The alternative was holding bytes in memory and uploading on save, which
    // means the preview shows a `blob:` URL that dies on reload and markdown
    // that has to be rewritten underneath the author. This way the URL in the
    // body is the real, permanent one from the moment it is inserted.
    // SPEC-12.11.3: image upload, creating a draft when needed
    let mut upload_image = move |(file_name, mime, bytes): (String, String, Vec<u8>)| {
        upload_error.set(String::new());
        // Checked here as a courtesy so the author is not told after sending
        // five megabytes. The server re-checks and is the authority.
        if let Err(msg) = crate::utils::image_upload::check(&mime, bytes.len()) {
            upload_error.set(msg);
            return;
        }
        if *uploading.read() {
            return;
        }
        uploading.set(true);
        #[cfg(feature = "app")]
        spawn(async move {
            let existing = article_id.read().clone();
            let id = match existing {
                Some(id) => Some(id),
                None => {
                    let title_val = title.read().trim().to_string();
                    let slug_val = slug.read().trim().to_string();
                    // The metadata block stays open until both are filled
                    // are filled, so an author who has reached the body has
                    // normally filled them. Saying which one is missing beats
                    // a 422 from a request they did not know was being made.
                    if title_val.is_empty() || slug_val.is_empty() {
                        upload_error.set(
                            "Give the article a title and a slug first: an uploaded image is \
                             stored against the article, so there has to be one."
                                .to_string(),
                        );
                        uploading.set(false);
                        return;
                    }
                    let body = CreateKbArticleRequest {
                        title: title_val,
                        slug: slug_val,
                        content: content.read().clone(),
                        summary: {
                            let v = summary.read().trim().to_string();
                            (!v.is_empty()).then_some(v)
                        },
                        category_id: picked_uuid(&category_id.read(), "article category"),
                        visibility: visibility.read().clone(),
                        // Never published behind the author's back. They have
                        // not pressed anything that means "publish" yet.
                        status: "draft".to_string(),
                        tags: sanitize_tags(&tags.read()),
                        company_ids: {
                            let ids: Vec<uuid::Uuid> = companies
                                .read()
                                .iter()
                                .filter_map(|(id, _)| picked_uuid(id, "scoped company"))
                                .collect();
                            (!ids.is_empty()).then_some(ids)
                        },
                        parent_article_id: picked_uuid(
                            &parent_article_id_seed.read(),
                            "parent article",
                        ),
                        // The upload-triggered draft carries no declared
                        // variables; the save path below sends the real
                        // set once the author presses Publish.
                        template_variables: None,
                    };
                    match crate::hooks::fetch::api::post_authed::<KbArticle, _>(
                        "/kb/articles",
                        &body,
                    )
                    .await
                    {
                        Ok(a) => {
                            let id = a.id.to_string();
                            article_id.set(Some(id.clone()));
                            auto_created.set(true);
                            Some(id)
                        }
                        Err(e) => {
                            upload_error.set(format!(
                                "Could not start the article to attach the image to: {e}"
                            ));
                            None
                        }
                    }
                }
            };
            let Some(id) = id else {
                uploading.set(false);
                return;
            };
            let path = format!("/kb/articles/{id}/attachments");
            match crate::hooks::fetch::api::post_file_authed::<KbAttachmentResponse>(
                &path, &file_name, &mime, &bytes,
            )
            .await
            {
                Ok(att) => {
                    let alt = crate::utils::image_upload::alt_from_file_name(&file_name);
                    let body_now = content.read().clone();
                    // The same path the toolbar's URL field takes, so an
                    // uploaded image and a linked one land identically and the
                    // caret ends up in the same place.
                    crate::components::run_action(
                        "content",
                        &body_now,
                        &crate::utils::md_edit::Action::Image {
                            alt,
                            url: att.url.clone(),
                        },
                        &EventHandler::new(move |next: String| {
                            content_error.set(String::new());
                            content.set(next);
                        }),
                    );
                }
                Err(e) => {
                    upload_error.set(format!("Could not upload that image: {}", e.user_message()));
                }
            }
            uploading.set(false);
        });
        #[cfg(not(feature = "app"))]
        {
            let _ = (file_name, mime, bytes);
            uploading.set(false);
        }
    };

    // Paste a screenshot straight into the body.
    //
    // Installed from an effect because the textarea has to exist first, and
    // through an `EventHandler` because the listener behind this runs with no
    // dioxus scope on the stack (a bare closure there killed the page).
    // Installing is idempotent, so a re-render cannot stack up listeners and
    // upload the same paste twice.
    use_effect(move || {
        crate::platform::clipboard::on_paste_image(
            "content",
            EventHandler::new(move |f: (String, String, Vec<u8>)| {
                let mut upload = upload_image;
                upload(f);
            }),
        );
    });

    // `ack` is true when the author has read the orphan warning
    // and chosen to save anyway; the first call from the form passes false.
    let handle_submit = use_callback(move |ack: bool| {
        error.set(String::new());

        // SPEC-12.5.3: one pass over title, body and scope
        // Validate both required fields through the shared FormGuard so
        // a missing Title no longer masks a missing Body; each surfaces in its own
        // inline slot and the first invalid field is focused.
        let mut guard = FormGuard::new();
        let title_val = title.read().trim().to_string();
        title_error.set(guard.field("title", &title_val, "Title", &[Rule::Required]));
        let content_val = content.read().to_string();
        content_error.set(guard.field("content", content_val.trim(), "Body", &[Rule::Required]));

        // The company scope. A `client_specific` article with no company is
        // a guaranteed server 422, so it is blocked here with the message on
        // the picker; evaluated alongside the fields above so one failure
        // never masks another.
        let visibility_val = visibility.read().clone();
        match company_scope_error(&visibility_val, &companies.read()) {
            Some(message) => {
                company_error.set(message.to_string());
                // Open the picker so the message has its slot to render in.
                adding_company.set(true);
                guard.note_invalid(Some("company_search"));
            }
            None => company_error.set(String::new()),
        }

        // The ids are server-issued UUIDs (picked, or read back from the
        // article), so a value that will not parse means the round-trip is
        // corrupt. Block rather than send the set without it: a dropped id
        // silently revokes that client's access to the article.
        let mut company_ids: Vec<uuid::Uuid> = Vec::new();
        // SPEC-12.4.2: block rather than drop an unparsable scoped id
        let mut unparsable: Vec<String> = Vec::new();
        for (id, _) in companies.read().iter() {
            match id.parse::<uuid::Uuid>() {
                Ok(parsed) => company_ids.push(parsed),
                Err(err) => {
                    tracing::warn!("scoped company id `{id}` is not a UUID: {err}");
                    unparsable.push(id.clone());
                }
            }
        }
        if !unparsable.is_empty() {
            error.set(format!(
                "Could not save article: {} of the selected companies could not be identified. Remove and re-add them, then save again.",
                unparsable.len()
            ));
            guard.note_invalid(Some("company_search"));
        }

        if guard.blocked() {
            return;
        }

        // SPEC-12.11.5: first submit stops on an orphaning edit
        // Say what this save will orphan before it does. Not a
        // block: orphaning is allowed, the point is that it is visible.
        if !ack {
            match orphan_check(
                inline_comments.read_unchecked().as_ref(),
                &saved_content,
                &content_val,
                // The directory the article renders mentions with.
                &crate::hooks::mention_people(&mention_people),
            ) {
                OrphanCheck::Clear => {}
                OrphanCheck::Orphans(quotes) => {
                    orphan_warning.set(quotes);
                    return;
                }
                OrphanCheck::Unavailable(why) => {
                    orphan_check_error.set(why);
                    return;
                }
            }
        }

        is_submitting.set(true);

        // SPEC-12.11.1: submit payload shaping
        // Slug: normalize through `slugify` so the stored value is always
        // URL-safe (lowercase, hyphen-separated, no spaces/`<>`/punctuation),
        // whether it was author-supplied or derived from the title when blank.
        // `slugify` is idempotent on an already-valid slug.
        let slug_raw = slug.read().trim().to_string();
        let slug_source = if slug_raw.is_empty() {
            &title_val
        } else {
            &slug_raw
        };
        let slug_val = slugify(slug_source);
        let summary_val = summary.read().trim().to_string();
        let summary_opt = if summary_val.is_empty() {
            None
        } else {
            Some(summary_val)
        };
        let category_opt = picked_uuid(&category_id.read(), "article category");
        let status_val = status.read().clone();
        let tags_vec: Vec<String> = sanitize_tags(&tags.read());
        // The server ignores and clears the scope for any other
        // visibility, so `None` is the honest payload there.
        let company_ids_opt = if visibility_val == "client_specific" {
            Some(company_ids)
        } else {
            None
        };
        let change_note_val = change_note.read().trim().to_string();
        let change_note_opt = (!change_note_val.is_empty()).then_some(change_note_val);

        // SPEC-12.11.7: row cleaning on submit
        // Template variables: zip the row vector with the allowed_values
        // raw strings, split commas into chips (trimmed, empties
        // dropped), drop entirely-empty rows (no name AND no label AND
        // no values AND no default). Validation is server-side, so this
        // only shapes the request body.
        let tplvar_rows = template_vars.read().clone();
        let tplvar_allowed = template_var_allowed_raw.read().clone();
        // Carry each surviving entry's original UI row index alongside it,
        // so a 422 naming a POSTed index can be translated back to the UI
        // row that produced it after blank rows are dropped.
        let (tplvar_posted_index_map, template_vars_body): (Vec<usize>, Vec<KbTemplateVariable>) =
            tplvar_rows
                .iter()
                .enumerate()
                .map(|(index, row)| {
                    let allowed: Vec<String> = tplvar_allowed
                        .get(index)
                        .map(|raw| {
                            raw.split(',')
                                .map(str::trim)
                                .filter(|s| !s.is_empty())
                                .map(str::to_string)
                                .collect()
                        })
                        .unwrap_or_default();
                    let var = KbTemplateVariable {
                        name: row.name.trim().to_string(),
                        label: row.label.trim().to_string(),
                        allowed_values: allowed,
                        default: row
                            .default
                            .as_ref()
                            .map(|d| d.trim().to_string())
                            .filter(|d| !d.is_empty()),
                    };
                    (index, var)
                })
                .filter(|(_, v)| {
                    !(v.name.is_empty()
                        && v.label.is_empty()
                        && v.allowed_values.is_empty()
                        && v.default.is_none())
                })
                .unzip();
        // Clear the per-row slots so a corrected row no longer carries
        // its old 422 message; a fresh set lands below on a new failure.
        let row_count = tplvar_rows.len();
        template_var_errors.set(vec![String::new(); row_count]);
        template_vars_banner.set(String::new());

        spawn(async move {
            #[cfg(feature = "app")]
            {
                // SPEC-12.11.2: update when an id exists, create otherwise
                // Keyed on `article_id()`, not on the mode. A new
                // article whose first image upload created it already has a row,
                // and POSTing again would leave a second, image-less copy behind.
                let existing = article_id.read().clone();
                let template_vars_payload = Some(template_vars_body.clone());
                let result = match existing {
                    Some(id) => {
                        let body = UpdateKbArticleRequest {
                            title: Some(title_val.clone()),
                            slug: Some(slug_val.clone()),
                            content: Some(content_val.clone()),
                            summary: summary_opt.clone(),
                            category_id: category_opt,
                            visibility: Some(visibility_val.clone()),
                            status: Some(status_val.clone()),
                            tags: Some(tags_vec.clone()),
                            company_ids: company_ids_opt.clone(),
                            // The edit form does not expose the parent as an
                            // editable field; `None` leaves the stored value
                            // alone on the server side.
                            parent_article_id: None,
                            change_note: change_note_opt.clone(),
                            template_variables: template_vars_payload.clone(),
                        };
                        let path = format!("/kb/articles/{id}");
                        crate::hooks::fetch::api::put_authed_typed::<KbArticle, _>(&path, &body)
                            .await
                            .map(|_| id.clone())
                    }
                    None => {
                        let body = CreateKbArticleRequest {
                            title: title_val.clone(),
                            slug: slug_val.clone(),
                            content: content_val.clone(),
                            summary: summary_opt.clone(),
                            category_id: category_opt,
                            visibility: visibility_val.clone(),
                            status: status_val.clone(),
                            tags: tags_vec.clone(),
                            company_ids: company_ids_opt.clone(),
                            parent_article_id: picked_uuid(
                                &parent_article_id_seed.read(),
                                "parent article",
                            ),
                            template_variables: template_vars_payload.clone(),
                        };
                        crate::hooks::fetch::api::post_authed_typed::<KbArticle, _>(
                            "/kb/articles",
                            &body,
                        )
                        .await
                        .map(|a| a.id.to_string())
                    }
                };
                match result {
                    Ok(id) => {
                        navigator.push(Route::KBArticleDetail { id });
                    }
                    Err(err) => {
                        // Surface server field errors next to the
                        // offending row when the 422 names a
                        // `template_variables[N]` field; other
                        // `template_variables` errors go to that
                        // section's banner, everything else to the top
                        // banner only.
                        if let crate::hooks::fetch::api::ApiError::Status {
                            code: 422,
                            ref fields,
                            ..
                        } = err
                        {
                            // SPEC-12.5.3: route 422 field errors to rows and banner
                            let (row_errors, banner) = route_template_var_errors(
                                fields,
                                template_var_errors.read().clone(),
                                row_count,
                                &tplvar_posted_index_map,
                            );
                            template_var_errors.set(row_errors);
                            if !banner.is_empty() {
                                template_vars_banner.set(banner.join("; "));
                            }
                        }
                        error.set(format!("Could not save article: {}", err.user_message()));
                    }
                }
            }
            is_submitting.set(false);
        });
    });

    // Company-scope view state. The selection survives a visibility
    // change (so switching back inside one edit restores it); the block itself
    // only renders for `client_specific`, and the note below the Visibility
    // select states what saving under another visibility drops.
    let company_rows: Vec<(String, String)> = companies.read().clone();
    let visibility_now = visibility.read().clone();
    let show_company_block = visibility_now == "client_specific";
    // SPEC-12.11.11: note what saving drops
    let scope_clear_note = company_scope_clear_note(&visibility_now, &company_rows);
    let unresolved_names = company_rows
        .iter()
        .filter(|(_, name)| name.trim().is_empty())
        .count();
    // A name lookup that failed is reported, not hidden. The ids stay in the
    // list and still save, so the scope cannot silently shrink because a name
    // was missing.
    // SPEC-12.11.11: report names that did not resolve
    let unresolved_note = if unresolved_names == 0 {
        String::new()
    } else {
        let noun = if unresolved_names == 1 {
            "company name"
        } else {
            "company names"
        };
        format!("Could not load {unresolved_names} {noun} for this article's scope. Those companies are listed by id below and stay scoped when you save.")
    };
    let picker_open = *adding_company.read();

    rsx! {
        Card {
            form {
                class: "space-y-6",
                onsubmit: move |e: FormEvent| {
                    e.prevent_default();
                    handle_submit.call(false);
                },

                if !error.read().is_empty() {
                    ErrorBanner { "{error.read()}" }
                }

                // The failed name lookups, at form level.
                if !unresolved_note.is_empty() {
                    ErrorBanner { "{unresolved_note}" }
                }

                // The eight metadata controls collapse to a summary
                // row once the required ones are filled, so the body gets the
                // screen instead of starting below the fold. Always expanded
                // while Title or Slug is still empty, because collapsing a form
                // the author has not finished hides the work they still owe.
                //
                // Not sticky across articles: the state is per-mount, so opening
                // a different article starts from the same place rather than
                // from whatever the last one was left in.
                {
                    let title_v = title.read().clone();
                    let slug_v = slug.read().clone();
                    // Still gates the Hide button: an unfinished form is not
                    // collapsible by hand. It no longer decides `open`, which
                    // is what the panel-open fix was.
                    let incomplete = meta_must_be_open(&title_v, &slug_v);
                    let open = meta_open();
                    // Named apart from the form's own `summary` field, which
                    // is one of the controls being collapsed.
                    let meta_summary = {
                        let cat = category_options
                            .iter()
                            .find(|o| o.value == *category_id.read())
                            .map(|o| o.label.clone())
                            .unwrap_or_else(|| "Uncategorized".to_string());
                        let (vis, _) = visibility_label(&visibility.read());
                        let (_, st) = kb_article_status_badge(&status.read());
                        format!("{vis} · {st} · {cat}")
                    };
                    rsx! {
                        div { class: "rounded border border-line",
                            div { class: "flex items-center justify-between gap-3 px-3 py-2",
                                div { class: "min-w-0",
                                    p { class: "truncate text-sm font-medium text-content",
                                        if title_v.trim().is_empty() { "Untitled article" } else { "{title_v}" }
                                    }
                                    if !open {
                                        p { class: "truncate text-xs text-muted", "{meta_summary}" }
                                    }
                                }
                                if !incomplete {
                                    button {
                                        r#type: "button",
                                        class: "shrink-0 rounded px-2 py-1 text-xs font-medium text-accent hover:bg-surface-2 focus:outline-none focus:ring-2 focus:ring-accent",
                                        // The control is a disclosure, so its
                                        // state is exposed rather than implied
                                        // by the caret's direction alone.
                                        aria_expanded: if open { "true" } else { "false" },
                                        aria_controls: "kb-article-meta",
                                        onclick: move |e: MouseEvent| {
                                            e.prevent_default();
                                            meta_open.toggle();
                                        },
                                        if open { "Hide details" } else { "Edit details" }
                                    }
                                }
                            }
                            div {
                                id: "kb-article-meta",
                                class: if open { "space-y-4 border-t border-line p-3" } else { "hidden" },
                    crate::components::Input {
                        name: "title",
                        label: "Title",
                        placeholder: "How to …",
                        required: true,
                        maxlength: TITLE_MAX as i64,
                        rules: vec![Rule::Required],
                        error: title_error.read().clone(),
                        value: title.read().clone(),
                        oninput: move |e: FormEvent| {
                            title_error.set(String::new());
                            title.set(e.value());
                            if let Some(s) = next_slug(&e.value(), slug_touched()) {
                                slug.set(s);
                            }
                        },
                    }

                    crate::components::Input {
                        name: "slug",
                        label: "Slug",
                        placeholder: "Leave blank to derive from the title",
                        help: "URL-safe identifier; normalized to lowercase hyphenated form on save, and auto-generated from the title when blank.",
                        maxlength: SLUG_MAX as i64,
                        value: slug.read().clone(),
                        oninput: move |e: FormEvent| {
                            slug_touched.set(true);
                            slug.set(e.value());
                        },
                    }

                    crate::components::Input {
                        name: "summary",
                        label: "Summary",
                        placeholder: "Short one-line description (optional)",
                        maxlength: SUMMARY_MAX as i64,
                        value: summary.read().clone(),
                        oninput: move |e: FormEvent| summary.set(e.value()),
                    }

                    div { class: "grid grid-cols-1 gap-6 sm:grid-cols-3",
                        Select {
                            name: "category",
                            label: "Category",
                            options: category_options,
                            value: category_id.read().clone(),
                            onchange: move |e: FormEvent| category_id.set(e.value()),
                        }
                        div { class: "space-y-1",
                            Select {
                                name: "visibility",
                                label: "Visibility",
                                options: visibility_options,
                                value: visibility.read().clone(),
                                onchange: move |e: FormEvent| {
                                    company_error.set(String::new());
                                    visibility.set(e.value());
                                },
                            }
                            // The server clears the stored scope under
                            // any other visibility. Say so, in the author's own
                            // values, instead of letting the save do it silently.
                            if !scope_clear_note.is_empty() {
                                p { class: "text-xs text-muted", role: "status", "{scope_clear_note}" }
                            }
                        }
                        Select {
                            name: "status",
                            label: "Status",
                            options: status_options,
                            value: status.read().clone(),
                            onchange: move |e: FormEvent| status.set(e.value()),
                        }
                    }

                    // The company scope. Only a `client_specific`
                    // article has one, and the server requires it to be non-empty.
                    // SPEC-12.11.8: scope block only for client-specific
                    if show_company_block {
                        fieldset { class: "space-y-2",
                            legend { class: "block text-sm font-medium text-content", "Companies" }
                            p { class: "text-xs text-muted",
                                "Only these companies see this article in the client portal."
                            }
                            for (index , (company_id , company_name)) in company_rows.iter().cloned().enumerate() {
                                div {
                                    key: "{company_id}",
                                    class: "flex items-center justify-between gap-3 rounded-md border border-line p-3",
                                    div { class: "min-w-0",
                                        p { class: "text-sm font-medium text-content truncate",
                                            {company_label(&company_id, &company_name)}
                                        }
                                        if company_name.trim().is_empty() {
                                            p { class: "text-xs text-muted",
                                                "Name unavailable. This company stays scoped to the article."
                                            }
                                        }
                                    }
                                    crate::components::IconButton {
                                        label: "Remove company".to_string(),
                                        class: "p-1 text-subtle hover:text-red-600 dark:hover:text-red-400".to_string(),
                                        onclick: move |_| {
                                            companies.write().remove(index);
                                            company_add_note.set(String::new());
                                        },
                                        TrashIcon { size: IconSize::Small }
                                    }
                                }
                            }
                            if picker_open {
                                crate::components::CompanyPicker {
                                    value: String::new(),
                                    selected_id: None,
                                    label: String::new(),
                                    required: false,
                                    // Scoping an article is not the place to create a
                                    // CRM company record; the contact and project
                                    // forms remain the paths that do.
                                    allow_inline_create: false,
                                    // The submit guard's message lands
                                    // here, beside the control that fixes it.
                                    error: company_error.read().clone(),
                                    onselect: move |(id, name): (String, String)| {
                                        // SPEC-12.11.8: refuse a duplicate company
                                        if companies.read().iter().any(|(existing, _)| existing == &id) {
                                            company_add_note
                                                .set(format!("{name} is already scoped to this article."));
                                            return;
                                        }
                                        companies.write().push((id, name));
                                        company_error.set(String::new());
                                        company_add_note.set(String::new());
                                        adding_company.set(false);
                                    },
                                    onclear: move |_| { company_add_note.set(String::new()); },
                                }
                            }
                            if !company_add_note.read().is_empty() {
                                p { class: "text-xs text-muted", role: "status", "{company_add_note}" }
                            }
                            div { class: "flex flex-wrap items-center gap-3",
                                if picker_open {
                                    button {
                                        r#type: "button",
                                        class: "inline-flex items-center text-xs text-accent hover:opacity-90",
                                        onclick: move |_| {
                                            company_add_note.set(String::new());
                                            adding_company.set(false);
                                        },
                                        "Don't add a company"
                                    }
                                } else {
                                    Button {
                                        variant: ButtonVariant::Secondary,
                                        size: ButtonSize::Small,
                                        onclick: move |_| {
                                            company_add_note.set(String::new());
                                            adding_company.set(true);
                                        },
                                        PlusIcon { size: IconSize::Small, class: "mr-2".to_string() }
                                        {add_scope_company_label(company_rows.len())}
                                    }
                                }
                            }
                            // The picker owns the inline message while it is open;
                            // with it closed the guard's message would have nowhere
                            // to render, so the block carries it here.
                            if !picker_open && !company_error.read().is_empty() {
                                p { class: "text-xs text-red-600 dark:text-red-400", role: "alert",
                                    "{company_error}"
                                }
                            }
                        }
                    }

                    crate::components::Input {
                        name: "tags",
                        label: "Tags",
                        placeholder: "Comma-separated, e.g. vpn, network",
                        value: tags.read().clone(),
                        oninput: move |e: FormEvent| tags.set(e.value()),
                    }

                    // Template variables: one row per declared variable,
                    // with name / label / allowed values (comma-separated
                    // chip list) / default.
                    // Validation is server-side (unknown name, dup,
                    // `default` not in `allowed_values`); the per-row
                    // slot below surfaces the matching 422 message.
                    fieldset { class: "space-y-2",
                        legend { class: "block text-sm font-medium text-content",
                            "Template variables"
                        }
                        p { class: "text-xs text-muted",
                            "Declare {{var}} placeholders a reader fills in before the article is rendered."
                        }
                        if !template_vars_banner.read().is_empty() {
                            p { class: "text-xs text-red-600 dark:text-red-400", role: "alert",
                                "{template_vars_banner}"
                            }
                        }
                        for (index , row) in template_vars.read().clone().iter().cloned().enumerate() {
                            {
                                let allowed_raw = template_var_allowed_raw
                                    .read()
                                    .get(index)
                                    .cloned()
                                    .unwrap_or_default();
                                let row_error = template_var_errors
                                    .read()
                                    .get(index)
                                    .cloned()
                                    .unwrap_or_default();
                                rsx! {
                                    div {
                                        key: "tplvar-{index}",
                                        class: "rounded-md border border-line p-3 space-y-2",
                                        div { class: "flex items-start justify-between gap-3",
                                            p { class: "text-xs text-subtle",
                                                "Variable {index + 1}"
                                            }
                                            crate::components::IconButton {
                                                label: "Remove variable".to_string(),
                                                class: "p-1 text-subtle hover:text-red-600 dark:hover:text-red-400".to_string(),
                                                onclick: move |_| {
                                                    template_vars.write().remove(index);
                                                    template_var_allowed_raw.write().remove(index);
                                                    template_var_errors.write().remove(index);
                                                },
                                                TrashIcon { size: IconSize::Small }
                                            }
                                        }
                                        div { class: "grid grid-cols-1 gap-3 sm:grid-cols-2",
                                            crate::components::Input {
                                                name: format!("tplvar-name-{index}"),
                                                label: "Name".to_string(),
                                                placeholder: "environment".to_string(),
                                                value: row.name.clone(),
                                                oninput: move |e: FormEvent| {
                                                    if let Some(v) = template_vars.write().get_mut(index) {
                                                        v.name = e.value();
                                                    }
                                                },
                                            }
                                            crate::components::Input {
                                                name: format!("tplvar-label-{index}"),
                                                label: "Label".to_string(),
                                                placeholder: "Environment".to_string(),
                                                value: row.label.clone(),
                                                oninput: move |e: FormEvent| {
                                                    if let Some(v) = template_vars.write().get_mut(index) {
                                                        v.label = e.value();
                                                    }
                                                },
                                            }
                                        }
                                        div { class: "grid grid-cols-1 gap-3 sm:grid-cols-2",
                                            crate::components::Input {
                                                name: format!("tplvar-allowed-{index}"),
                                                label: "Allowed values".to_string(),
                                                placeholder: "Comma-separated, blank for free text".to_string(),
                                                help: "A list makes this a dropdown; blank renders as a free-text input.".to_string(),
                                                value: allowed_raw.clone(),
                                                oninput: move |e: FormEvent| {
                                                    if let Some(slot) = template_var_allowed_raw.write().get_mut(index) {
                                                        *slot = e.value();
                                                    }
                                                },
                                            }
                                            crate::components::Input {
                                                name: format!("tplvar-default-{index}"),
                                                label: "Default".to_string(),
                                                placeholder: "Optional".to_string(),
                                                value: row.default.clone().unwrap_or_default(),
                                                oninput: move |e: FormEvent| {
                                                    if let Some(v) = template_vars.write().get_mut(index) {
                                                        let next = e.value();
                                                        v.default = if next.is_empty() { None } else { Some(next) };
                                                    }
                                                },
                                            }
                                        }
                                        if !row_error.is_empty() {
                                            p { class: "text-xs text-red-600 dark:text-red-400", role: "alert",
                                                "{row_error}"
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        div {
                            Button {
                                variant: ButtonVariant::Secondary,
                                size: ButtonSize::Small,
                                onclick: move |_| {
                                    // SPEC-12.11.7: add an empty row
                                    template_vars.write().push(KbTemplateVariable::default());
                                    template_var_allowed_raw.write().push(String::new());
                                    template_var_errors.write().push(String::new());
                                    template_vars_banner.set(String::new());
                                },
                                PlusIcon { size: IconSize::Small, class: "mr-2".to_string() }
                                "Add variable"
                            }
                        }
                    }
                            }
                        }
                    }
                }

                // Both panes stay mounted and the panel carries a floor
                // height. Two separate bugs shared one cause: the page jumped
                // because swapping the panes changed the document's height and
                // the browser clamped `scrollTop`, and unmounting the textarea
                // threw away the caret and its scroll offset.
                //
                // All of that, the Write/Preview/Split switcher and the scroll
                // link now live in `MarkdownEditor`, so the ticket description
                // and the note editors get the same control instead of a copy
                // each. What stays here is what belongs to an article: how
                // tall this screen's editor is, where an uploaded file goes,
                // and the counts underneath.
                crate::components::MarkdownEditor {
                    name: KB_SOURCE_ID.to_string(),
                    label: "Body (Markdown)".to_string(),
                    placeholder: "## Overview\n\nWrite the article in Markdown…".to_string(),
                    views: true,
                    view_pref_key: "kb_view_mode".to_string(),
                    // The panel takes its height from the window instead of
                    // from 18 rows of text. On a tall screen the old fixed
                    // field left most of the page empty while the author read
                    // a long article through a small window.
                    //
                    // An earlier 22rem subtrahend was the chrome above AND
                    // below the panel with nothing scrolled away, page header
                    // and expanded details card included, and it cost the
                    // editor 96px on a 726px window - roughly a fifth of the
                    // writing area, to hold space for two things the author
                    // has already scrolled past by the time they are writing.
                    //
                    // The subtrahend is now what has to stay on screen BESIDE
                    // the panel and cannot scroll away from it, because it is
                    // inside the same card: the card's own padding, the label
                    // and the switcher above (~5.25rem), the word count, the
                    // Save row and the card's bottom padding below (~6.25rem),
                    // and the page's own `py-6` (3rem). The page header and the
                    // details block are deliberately not counted - scrolling
                    // them off is what the collapsible summary row is
                    // for. The floor keeps it honest on a short window.
                    panel_class: "h-[calc(100vh-16rem)] min-h-[26rem]".to_string(),
                    // The floor, for the case where the panel is at its `min-h`.
                    // `field_class` is what makes it grow past this on a taller
                    // window, so the two are a floor and a stretch rather than
                    // two competing heights.
                    rows: 18,
                    field_class: "flex-1 min-h-0".to_string(),
                    required: true,
                    disabled: !can_mutate,
                    maxlength: BODY_MAX as i64,
                    rules: vec![Rule::Required],
                    error: content_error.read().clone(),
                    value: content.read().clone(),
                    people: crate::hooks::mention_people(&mention_people),
                    // The KB editor is the one surface with somewhere to put
                    // a file.
                    on_file: EventHandler::new(move |f: (String, String, Vec<u8>)| upload_image(f)),
                    oninput: move |next: String| {
                        content_error.set(String::new());
                        content.set(next);
                    },
                }
                // What the author is up against. The body has a server-side
                // cap, so the character count is the one that can actually
                // block a save.
                // An upload is the one action here that takes long
                // enough to doubt and can fail on the server after passing every
                // check this client can make. Both states are said out loud,
                // under the field the image is going into.
                if uploading() {
                    p { class: "mt-1 text-xs text-muted", role: "status", "Uploading the image…" }
                }
                if !upload_error().is_empty() {
                    p {
                        class: "mt-1 text-sm leading-5 text-red-600 dark:text-red-400",
                        role: "alert",
                        "{upload_error}"
                    }
                }
                {
                    let body = content.read();
                    let words = body.split_whitespace().count();
                    let chars = body.chars().count();
                    rsx! {
                        p { class: "mt-1 text-xs text-subtle", role: "status",
                            "{words} words · {chars} of {BODY_MAX} characters"
                        }
                    }
                }

                // Cancel used to be a plain `Link`, so a click
                // discarded a half-written article with no confirmation and no
                // way back. `use_unsaved_guard` above does not cover it:
                // `beforeunload` never fires on an in-app route change.
                //
                // Only when there is something to lose. Cancelling an untouched
                // form still leaves immediately, because a confirmation there
                // is a dialog whose answer is always the same.
                crate::components::ConfirmDialog {
                    open: confirming_cancel(),
                    title: "Discard your changes?".to_string(),
                    // An upload on a new article creates the article,
                    // so from that point discarding deletes something rather
                    // than merely abandoning it. Saying "unsaved" there would be
                    // false, and the author would have no way to know a row and
                    // its images were about to go.
                    message: if auto_created() {
                        "This article was started when you added an image, and discarding \
                         deletes it along with anything uploaded to it. This cannot be undone."
                            .to_string()
                    } else {
                        "This article has unsaved changes. Discarding them cannot be undone."
                            .to_string()
                    },
                    confirm_text: "Discard changes".to_string(),
                    cancel_text: "Keep editing".to_string(),
                    destructive: true,
                    onconfirm: {
                        let to = cancel_route.clone();
                        move |_| {
                            confirming_cancel.set(false);
                            // SPEC-12.5.5, SPEC-12.9.3: delete the auto-created draft; a failure warns
                            // Clean up the row the upload created.
                            // Its attachments go with it (ON DELETE CASCADE).
                            //
                            // It does NOT hold up leaving: the author asked to
                            // discard, and trapping them on the form because a
                            // cleanup DELETE failed would be worse than a stray
                            // draft. But it is not silent either, which is the
                            // project-wide rule and it applies here as much as
                            // anywhere: a failure leaves an article in the KB
                            // that the author never meant to create, so they
                            // are told it is there and what it is called.
                            #[cfg(feature = "app")]
                            if auto_created() {
                                if let Some(id) = article_id.read().clone() {
                                    let name = title.read().trim().to_string();
                                    spawn(async move {
                                        let path = format!("/kb/articles/{id}");
                                        match crate::hooks::fetch::api::delete_authed(&path).await {
                                            Ok(()) => {}
                                            Err(err) => {
                                                let named = if name.is_empty() {
                                                    "the draft article".to_string()
                                                } else {
                                                    format!("\"{name}\"")
                                                };
                                                crate::hooks::push_toast(
                                                    crate::components::AlertType::Warning,
                                                    format!(
                                                        "Your changes were discarded, but {named} \
                                                         could not be removed and is still in the \
                                                         knowledge base as a draft: {err}"
                                                    ),
                                                );
                                            }
                                        }
                                    });
                                }
                            }
                            navigator.push(to.clone());
                        }
                    },
                    oncancel: move |_| confirming_cancel.set(false),
                }

                // SPEC-12.11.5: orphan dialog
                // What this save orphans, before it does. Not
                // destructive: the comments stay in the stream, labelled and
                // quoting what they were attached to; the dialog exists so the
                // author sees it rather than discovers it.
                {
                    let quotes = orphan_warning.read().clone();
                    let n = quotes.len();
                    rsx! {
                        ConfirmDialog {
                            open: n > 0,
                            title: if n == 1 { "This edit orphans 1 inline comment".to_string() } else { format!("This edit orphans {n} inline comments") },
                            message: "The passages these comments were attached to are no longer in the article. The comments stay in the discussion, labelled, quoting what they referred to.".to_string(),
                            confirm_text: "Save anyway".to_string(),
                            cancel_text: "Go back".to_string(),
                            body: rsx! {
                                ul { class: "space-y-1 text-sm",
                                    for quote in quotes.iter() {
                                        li { key: "{quote}",
                                            blockquote { class: "border-l-2 border-amber-400 pl-2 italic text-muted truncate", "\u{201c}{quote}\u{201d}" }
                                        }
                                    }
                                }
                            },
                            onconfirm: move |_| {
                                orphan_warning.set(Vec::new());
                                handle_submit.call(true);
                            },
                            oncancel: move |_| orphan_warning.set(Vec::new()),
                        }
                    }
                }

                // SPEC-12.5.11: the orphan check could not run. Saying so,
                // rather than saving as if nothing were anchored, keeps the
                // promise that an orphaning edit is never silent.
                ConfirmDialog {
                    open: !orphan_check_error.read().is_empty(),
                    title: "Could not check for inline comments".to_string(),
                    message: format!(
                        "This save may detach inline comments from the passages they quote, and that could not be checked: {}",
                        orphan_check_error.read()
                    ),
                    confirm_text: "Save anyway".to_string(),
                    cancel_text: "Go back".to_string(),
                    onconfirm: move |_| {
                        orphan_check_error.set(String::new());
                        handle_submit.call(true);
                    },
                    oncancel: move |_| orphan_check_error.set(String::new()),
                }

                // SPEC-12.11.9: change note, edit mode only.
                // Why. Only on an edit: the creation snapshot has
                // no "why" beyond existing, and the server keeps a note only
                // on the version a save creates.
                if is_edit {
                    crate::components::Input {
                        name: "change_note",
                        label: "What changed? (optional)",
                        placeholder: "One line for the history, e.g. added the VPN fallback step",
                        maxlength: 500i64,
                        value: change_note.read().clone(),
                        oninput: move |e: FormEvent| change_note.set(e.value()),
                    }
                }

                div { class: "flex justify-end space-x-3",
                    Button {
                        variant: ButtonVariant::Secondary,
                        onclick: {
                            let to = cancel_route.clone();
                            move |_| {
                                // SPEC-12.11.4: cancel confirms when dirty or auto-created
                                // `auto_created()` as well as
                                // `dirty()`. An upload creates a real article,
                                // and an author who then edited their way back
                                // to the starting text is not dirty but does
                                // have a row and an image to answer for.
                                if dirty() || auto_created() {
                                    confirming_cancel.set(true);
                                } else {
                                    navigator.push(to.clone());
                                }
                            }
                        },
                        "Cancel"
                    }
                    Button {
                        r#type: "submit",
                        variant: ButtonVariant::Primary,
                        loading: *is_submitting.read(),
                        // Block submit while the server is unreachable.
                        disabled: !can_mutate,
                        title: (!can_mutate).then(|| "Can't save while the server is unreachable".to_string()),
                        "{submit_label}"
                    }
                }
            }
        }
    }
}

// ============================================================================
// Category create / edit modal
// ============================================================================

/// Create or edit a KB category. Posts to `/kb/categories` (create)
/// or puts to `/kb/categories/{id}` (edit), then calls `on_saved` so the home
/// grid refetches. Mirrors the article form's slug handling: the slug follows
/// the name until the author edits it, and is normalized through [`slugify`]
/// on save.
#[derive(Props, Clone, PartialEq)]
struct CategoryFormModalProps {
    edit: CategoryEdit,
    categories: Vec<KbCategory>,
    on_close: EventHandler<()>,
    on_saved: EventHandler<()>,
}

#[component]
fn CategoryFormModal(props: CategoryFormModalProps) -> Element {
    let existing = match &props.edit {
        CategoryEdit::New => None,
        CategoryEdit::Existing(c) => Some(c.clone()),
    };
    let is_edit = existing.is_some();
    let edit_id = existing.as_ref().map(|c| c.id);

    let mut name = use_signal(|| {
        existing
            .as_ref()
            .map(|c| c.name.clone())
            .unwrap_or_default()
    });
    let mut slug = use_signal(|| {
        existing
            .as_ref()
            .map(|c| c.slug.clone())
            .unwrap_or_default()
    });
    let mut description = use_signal(|| {
        existing
            .as_ref()
            .and_then(|c| c.description.clone())
            .unwrap_or_default()
    });
    let mut parent_id = use_signal(|| {
        existing
            .as_ref()
            .and_then(|c| c.parent_id)
            .map(|id| id.to_string())
            .unwrap_or_default()
    });
    let mut visibility = use_signal(|| {
        existing
            .as_ref()
            .map(|c| {
                if c.visibility.is_empty() {
                    "internal".to_string()
                } else {
                    c.visibility.clone()
                }
            })
            .unwrap_or_else(|| "internal".to_string())
    });
    let mut sort_order = use_signal(|| {
        existing
            .as_ref()
            .map(|c| c.sort_order.to_string())
            .unwrap_or_else(|| "0".to_string())
    });
    // In edit mode the slug is already published, so start it touched so
    // editing the name never clobbers an existing URL slug.
    let mut slug_touched = use_signal(|| is_edit);
    let mut is_submitting = use_signal(|| false);
    let mut error = use_signal(String::new);
    // Inline error slot for the required Name, fed by the FormGuard.
    let mut name_error = use_signal(String::new);
    // And one for the sort order, the page's only parsed field.
    let mut sort_order_error = use_signal(String::new);

    // Parent dropdown: "None" plus every other category. The category being
    // edited is excluded so it cannot be made its own parent.
    // SPEC-12.12.2: parent list excludes the category being edited
    let mut parent_options = vec![SelectOption::new("", "None (top-level)")];
    for c in props.categories.iter() {
        if Some(c.id) == edit_id {
            continue;
        }
        parent_options.push(SelectOption::new(c.id.to_string(), c.name.clone()));
    }

    let visibility_options = vec![
        SelectOption::new("internal", "Internal"),
        SelectOption::new("public", "Public"),
        SelectOption::new("client_specific", "Client-specific"),
    ];

    let title = if is_edit {
        "Edit Category"
    } else {
        "New Category"
    };
    let submit_label = if is_edit { "Save Changes" } else { "Create" };
    // Block create / update while the server is unreachable.
    // SPEC-12.4.1: disabled while the server is unreachable
    let can_mutate = crate::hooks::use_can_mutate();

    let on_saved = props.on_saved;
    let handle_submit = move |e: FormEvent| {
        e.prevent_default();
        error.set(String::new());

        // Required Name validated through the shared FormGuard (inline
        // slot + focus), for consistency with the other migrated forms.
        let mut guard = FormGuard::new();
        let name_val = name.read().trim().to_string();
        name_error.set(guard.field("name", &name_val, "Name", &[Rule::Required]));

        // SPEC-12.12.1: sort order checked alongside Name
        // Evaluated here rather than at the point of use, so a sort
        // order that will not parse is reported on its own field alongside a
        // missing Name instead of quietly becoming 0.
        sort_order_error.set(String::new());
        let sort_val = match parse_sort_order(&sort_order.read()) {
            Ok(v) => Some(v),
            Err(message) => {
                sort_order_error.set(message);
                guard.note_invalid(Some("sort_order"));
                None
            }
        };

        if guard.blocked() {
            return;
        }
        // Validated above: when the guard passes, the sort order parsed.
        let sort_val = sort_val.expect("sort order validated above");

        is_submitting.set(true);

        // SPEC-12.12.2: category save payload
        // Slug normalized through `slugify`, derived from the name when blank.
        let slug_raw = slug.read().trim().to_string();
        let slug_source = if slug_raw.is_empty() {
            &name_val
        } else {
            &slug_raw
        };
        let slug_val = slugify(slug_source);
        let description_val = description.read().trim().to_string();
        let description_opt = if description_val.is_empty() {
            None
        } else {
            Some(description_val)
        };
        let parent_opt = picked_uuid(&parent_id.read(), "category parent");
        let visibility_val = visibility.read().clone();

        spawn(async move {
            #[cfg(feature = "app")]
            {
                let result = match edit_id {
                    None => {
                        let body = CreateKbCategoryRequest {
                            name: name_val.clone(),
                            slug: slug_val.clone(),
                            description: description_opt.clone(),
                            parent_id: parent_opt,
                            visibility: visibility_val.clone(),
                            sort_order: sort_val,
                        };
                        crate::hooks::fetch::api::post_authed::<KbCategory, _>(
                            crate::hooks::kb_categories::ENDPOINT,
                            &body,
                        )
                        .await
                        .map(|_| ())
                    }
                    Some(id) => {
                        let body = UpdateKbCategoryRequest {
                            name: Some(name_val.clone()),
                            slug: Some(slug_val.clone()),
                            description: description_opt.clone(),
                            parent_id: parent_opt,
                            visibility: Some(visibility_val.clone()),
                            sort_order: Some(sort_val),
                        };
                        let path = format!("/kb/categories/{id}");
                        crate::hooks::fetch::api::put_authed::<KbCategory, _>(&path, &body)
                            .await
                            .map(|_| ())
                    }
                };
                match result {
                    Ok(()) => {
                        on_saved.call(());
                    }
                    Err(err) => {
                        error.set(format!("Could not save category: {err}"));
                    }
                }
            }
            #[cfg(not(feature = "app"))]
            {
                let _ = (
                    &name_val,
                    &slug_val,
                    &description_opt,
                    &parent_opt,
                    &visibility_val,
                    sort_val,
                    edit_id,
                );
            }
            is_submitting.set(false);
        });
    };

    rsx! {
        Modal {
            open: true,
            title: title.to_string(),
            size: ModalSize::Large,
            onclose: move |_| props.on_close.call(()),
            form {
                class: "space-y-4",
                onsubmit: handle_submit,

                if !error.read().is_empty() {
                    ErrorBanner { "{error.read()}" }
                }

                crate::components::Input {
                    name: "name",
                    label: "Name",
                    placeholder: "e.g. Networking",
                    required: true,
                    rules: vec![Rule::Required],
                    error: name_error.read().clone(),
                    value: name.read().clone(),
                    oninput: move |e: FormEvent| {
                        name_error.set(String::new());
                        name.set(e.value());
                        if let Some(s) = next_slug(&e.value(), slug_touched()) {
                            slug.set(s);
                        }
                    },
                }

                crate::components::Input {
                    name: "slug",
                    label: "Slug",
                    placeholder: "Leave blank to derive from the name",
                    help: "URL-safe identifier; normalized to lowercase hyphenated form on save, and auto-generated from the name when blank.",
                    value: slug.read().clone(),
                    oninput: move |e: FormEvent| {
                        slug_touched.set(true);
                        slug.set(e.value());
                    },
                }

                crate::components::Input {
                    name: "description",
                    label: "Description",
                    placeholder: "Short one-line description (optional)",
                    value: description.read().clone(),
                    oninput: move |e: FormEvent| description.set(e.value()),
                }

                div { class: "grid grid-cols-1 gap-4 sm:grid-cols-3",
                    Select {
                        name: "parent",
                        label: "Parent category",
                        options: parent_options,
                        value: parent_id.read().clone(),
                        onchange: move |e: FormEvent| parent_id.set(e.value()),
                    }
                    Select {
                        name: "visibility",
                        label: "Visibility",
                        options: visibility_options,
                        value: visibility.read().clone(),
                        onchange: move |e: FormEvent| visibility.set(e.value()),
                    }
                    crate::components::Input {
                        name: "sort_order",
                        label: "Sort order",
                        placeholder: "0",
                        help: "Lower numbers sort first within their level.",
                        value: sort_order.read().clone(),
                        error: sort_order_error.read().clone(),
                        oninput: move |e: FormEvent| {
                            sort_order_error.set(String::new());
                            sort_order.set(e.value());
                        },
                    }
                }

                div { class: "flex justify-end space-x-3 pt-2",
                    Button {
                        r#type: "button",
                        variant: ButtonVariant::Secondary,
                        onclick: move |_| props.on_close.call(()),
                        "Cancel"
                    }
                    Button {
                        r#type: "submit",
                        variant: ButtonVariant::Primary,
                        loading: *is_submitting.read(),
                        // Block submit while the server is unreachable.
                        disabled: !can_mutate,
                        title: (!can_mutate).then(|| "Can't save while the server is unreachable".to_string()),
                        "{submit_label}"
                    }
                }
            }
        }
    }
}

// ============================================================================
// Breadcrumb and tree-nav components
// ============================================================================

/// The trail already walks the category ancestors; a dedicated crumb
/// for the article that has none, so "KB > title" says it is uncategorised
/// rather than looking like a flat KB.
#[component]
// SPEC-12.13.1: ancestors, or an Uncategorised crumb
fn KbBreadcrumb(path: Vec<KbCategory>, title: String) -> Element {
    rsx! {
        nav { class: "flex items-center flex-wrap gap-1 text-sm text-muted",
            Link { to: Route::KBHome {}, class: "hover:text-content", "KB" }
            if path.is_empty() {
                ChevronRightIcon { size: IconSize::Small }
                span { class: "italic", "{UNCATEGORISED_CRUMB}" }
            }
            for cat in path.iter() {
                ChevronRightIcon { size: IconSize::Small }
                Link {
                    to: Route::KBArticleList { q: String::new(), tag: String::new(), category: cat.id.to_string() },
                    class: "hover:text-content",
                    "{cat.name}"
                }
            }
            ChevronRightIcon { size: IconSize::Small }
            span { class: "text-content font-medium", "{title}" }
        }
    }
}

#[component]
// SPEC-12.10.1: pruned tree plus uncategorized list.
fn KbTreeNav(
    categories: Vec<KbCategory>,
    articles: Vec<KbArticle>,
    current_id: String,
    // SPEC-12.5.8: the article list failed to load. Without this the rail
    // prunes every category and reads as a knowledge base with nothing in it.
    load_failed: bool,
) -> Element {
    if load_failed {
        return rsx! {
            p { class: "px-2 py-1 text-sm text-red-600 dark:text-red-400", role: "alert",
                "Could not load the article list."
            }
        };
    }
    let (roots, uncategorized) = build_kb_tree(&categories, &articles);
    // The nav lists what you can navigate to. An empty category is
    // an expanded, empty row; hide it here (the KB home grid still shows all).
    let roots = prune_empty_categories(&roots);
    rsx! {
        nav { class: "text-sm space-y-1",
            for node in roots.iter() {
                KbTreeCategory { node: node.clone(), current_id: current_id.clone() }
            }
            if !uncategorized.is_empty() {
                div { class: "pt-2 mt-2 border-t border-line",
                    p { class: "px-2 py-1 text-xs uppercase tracking-wide text-subtle", "Uncategorized" }
                    for a in uncategorized.iter() {
                        KbTreeArticle { article: a.clone(), current_id: current_id.clone() }
                    }
                }
            }
        }
    }
}

#[component]
fn KbTreeCategory(node: TreeNode, current_id: String) -> Element {
    let mut open = use_signal(|| true);
    rsx! {
        div {
            button {
                class: "w-full flex items-center gap-1 px-2 py-1 rounded text-left text-content hover:bg-surface-2",
                onclick: move |_| open.toggle(),
                span {
                    class: if open() { "rotate-90 transition-transform" } else { "transition-transform" },
                    ChevronRightIcon { size: IconSize::Small }
                }
                span { class: "font-medium truncate", "{node.category.name}" }
            }
            if open() {
                div { class: "ml-4 border-l border-line pl-2 space-y-1",
                    for child in node.children.iter() {
                        KbTreeCategory { node: child.clone(), current_id: current_id.clone() }
                    }
                    for a in node.articles.iter() {
                        KbTreeArticle { article: a.clone(), current_id: current_id.clone() }
                    }
                }
            }
        }
    }
}

#[component]
fn KbTreeArticle(article: KbArticle, current_id: String) -> Element {
    let is_current = article.id.to_string() == current_id;
    let base = "block px-2 py-1 rounded truncate hover:bg-surface-2";
    let cls = if is_current {
        format!(
            "{base} bg-accent-50 dark:bg-accent-900/40 text-accent-700 dark:text-accent-300 font-medium"
        )
    } else {
        format!("{base} text-content")
    };
    rsx! {
        Link { to: Route::KBArticleDetail { id: article.id.to_string() }, class: "{cls}", "{article.title}" }
    }
}

// ============================================================================
// Article actions, rating bar, read-mode button (the density toggle moved
// to /settings/appearance)
// ============================================================================

/// The controls that act on the article, as one full-width column.
/// Rendered in the right rail (inside an "Actions" card) and again inside the
/// header overflow menu, so the same set is reachable when the rail is not.
#[component]
// SPEC-12.1.7: three controls in fixed order
fn ArticleActions(
    article_id: String,
    article_title: String,
    confirming_delete: Signal<bool>,
    delete_error: Signal<String>,
    delete_busy: Signal<bool>,
) -> Element {
    let mut confirming_delete = confirming_delete;
    let mut delete_error = delete_error;
    // Block delete while the server is unreachable.
    // SPEC-12.4.1: disabled while the server is unreachable
    let can_mutate = crate::hooks::use_can_mutate();
    // Hide Edit + Delete affordances for ReadOnly callers.
    let can_write = crate::hooks::use_auth().read().can_write();
    // "Open ticket about this article" carries the article id + title + URL
    // on the query string; the ticket-new form pre-fills its title /
    // description and stamps `source_kb_article_id` on the create body.
    // Routed `Link` - a raw `<a href>` to an internal path is inert
    // in the desktop webview. The target is a string rather than a typed
    // `Route` because `Route::TicketNew` declares no query segment and its
    // `Display` would drop `?from_kb_*`; `Link` still renders the `href`, so
    // right-click / open in a new tab keeps working.
    let qs = format!(
        "from_kb_article={}&from_kb_title={}&from_kb_url={}",
        article_id,
        urlencoding_minimal(&article_title),
        urlencoding_minimal(&format!("/kb/articles/{article_id}")),
    );
    // The hierarchy. Edit is the primary act on an article and
    // leads; opening a ticket is the ordinary secondary one; Delete comes
    // last as a ghost button in the destructive colour, still behind the
    // ConfirmDialog. Before this Delete was a solid red block above the
    // others, the loudest thing on the page. Danger's red is a fixed
    // destructive colour, not the accent, so this reads the same on every
    // accent.
    rsx! {
        div { class: "flex flex-col gap-2",
            if can_write {
            LinkButton { to: Route::KBArticleEdit { id: article_id.clone() }, variant: ButtonVariant::Primary, class: "block w-full".to_string(), "Edit" }
            }
            LinkButton { to: format!("{}?{qs}", Route::TicketNew {}), variant: ButtonVariant::Secondary, class: "block w-full".to_string(), "Open ticket about this article" }
            // Delete affordance. Gated by the `ConfirmDialog`
            // rendered at the page root; success navigates back to the KB
            // landing.
            if can_write {
            Button {
                variant: ButtonVariant::Ghost,
                class: "w-full text-red-600 dark:text-red-400".to_string(),
                disabled: delete_busy() || !can_mutate,
                title: (!can_mutate).then(|| "Can't delete while the server is unreachable".to_string()),
                onclick: move |_| {
                    delete_error.set(String::new());
                    confirming_delete.set(true);
                },
                "Delete"
            }
            }
        }
    }
}

/// Header `...` menu exposing [`ArticleActions`] when the right
/// rail that normally carries them is not on screen: always while the rail is
/// collapsed (read mode), and below the `sm` breakpoint regardless.
#[component]
// SPEC-12.1.7: same controls in the header overflow menu
fn ArticleActionsMenu(
    article_id: String,
    article_title: String,
    confirming_delete: Signal<bool>,
    delete_error: Signal<String>,
    delete_busy: Signal<bool>,
    right_collapsed: Signal<bool>,
) -> Element {
    // Shared keyboard contract via use_dropdown_nav in menu
    // mode - Escape closes, Up/Down move the internal highlight.
    let mut nav = crate::hooks::dropdown_nav::use_dropdown_nav("kb-article-actions").menu();
    // ArticleActions renders Edit / Open ticket / Delete as three buttons
    // (see the ArticleActions component); keep in step with that count.
    const ARTICLE_ACTION_ROWS: usize = 3;
    // Hidden at >= sm only while the rail is showing the same actions.
    let wrapper_class = if right_collapsed() {
        "relative"
    } else {
        "relative sm:hidden"
    };
    rsx! {
        div { class: "{wrapper_class}",
            crate::components::Popover {
                open: nav.is_open(),
                label: "More actions",
                // ArticleActions renders Link/Button toolbar
                // controls, not `menuitem`s.
                role: crate::components::PopoverRole::None,
                title: "More",
                trigger_class: "px-2 py-1 text-muted hover:text-content",
                trigger: rsx! { span { aria_hidden: "true", "\u{22EF}" } },
                width: "w-56",
                ontoggle: move |_| {
                    if nav.is_open() {
                        nav.close();
                    } else {
                        nav.open();
                    }
                },
                onclose: move |_| nav.close(),
                onkeydown: move |e: KeyboardEvent| {
                    nav.keydown_menu(&e, ARTICLE_ACTION_ROWS);
                },
                ArticleActions {
                    article_id,
                    article_title,
                    confirming_delete,
                    delete_error,
                    delete_busy,
                }
            }
        }
    }
}

#[component]
// SPEC-12.1.8: vote buttons
fn RatingBar(
    article_id: String,
    counts: Signal<(i32, i32)>,
    my_vote: Signal<Option<String>>,
) -> Element {
    let mut counts = counts;
    let mut my_vote = my_vote;
    let mut busy = use_signal(|| false);
    // Block voting while the server is unreachable.
    // SPEC-12.4.1: disabled while the server is unreachable
    let can_mutate = crate::hooks::use_can_mutate();
    let (h, n) = counts();
    let active_vote = my_vote();
    let id_h = article_id.clone();
    let id_n = article_id.clone();

    // Active state classes: green for helpful, red for not_helpful, neutral otherwise.
    let helpful_class = if active_vote.as_deref() == Some("helpful") {
        "flex items-center gap-1 text-green-600 dark:text-green-400 font-semibold disabled:opacity-50"
    } else {
        "flex items-center gap-1 text-content hover:text-green-600 dark:hover:text-green-400 \
         disabled:opacity-50"
    };
    let not_helpful_class = if active_vote.as_deref() == Some("not_helpful") {
        "flex items-center gap-1 text-red-600 dark:text-red-400 font-semibold disabled:opacity-50"
    } else {
        "flex items-center gap-1 text-content hover:text-red-600 dark:hover:text-red-400 \
         disabled:opacity-50"
    };

    rsx! {
        div { class: "flex items-center gap-3 text-sm",
            button {
                class: "{helpful_class}",
                disabled: busy() || !can_mutate,
                aria_label: "Mark as helpful ({h} so far)",
                title: (!can_mutate).then(|| "Can't vote while the server is unreachable".to_string()),
                onclick: move |_| {
                    // SPEC-12.6.3: ignore a second concurrent vote
                    if busy() { return; }
                    busy.set(true);
                    let id = id_h.clone();
                    spawn(async move {
                        #[cfg(feature = "app")]
                        {
                            let path = format!("/kb/articles/{id}/helpful");
                            match crate::hooks::fetch::api::post_authed_typed::<KbArticleFeedback, _>(
                                &path,
                                &serde_json::json!({}),
                            )
                            .await
                            {
                                Ok(fb) => {
                                    counts.set((fb.helpful_count, fb.not_helpful_count));
                                    my_vote.set(fb.my_vote);
                                }
                                // SPEC-12.1.8: a lost vote is logged and said.
                                Err(e) => vote_failed(&id, &e),
                            }
                        }
                        #[cfg(not(feature = "app"))]
                        let _ = &id;
                        busy.set(false);
                    });
                },
                span { aria_hidden: "true", "\u{1F44D}" }
                span { class: "tabular-nums", "{h}" }
            }
            button {
                class: "{not_helpful_class}",
                disabled: busy() || !can_mutate,
                aria_label: "Mark as not helpful ({n} so far)",
                title: (!can_mutate).then(|| "Can't vote while the server is unreachable".to_string()),
                onclick: move |_| {
                    // SPEC-12.6.3: ignore a second concurrent vote
                    if busy() { return; }
                    busy.set(true);
                    let id = id_n.clone();
                    spawn(async move {
                        #[cfg(feature = "app")]
                        {
                            let path = format!("/kb/articles/{id}/not_helpful");
                            match crate::hooks::fetch::api::post_authed_typed::<KbArticleFeedback, _>(
                                &path,
                                &serde_json::json!({}),
                            )
                            .await
                            {
                                Ok(fb) => {
                                    counts.set((fb.helpful_count, fb.not_helpful_count));
                                    my_vote.set(fb.my_vote);
                                }
                                // SPEC-12.1.8: a lost vote is logged and said.
                                Err(e) => vote_failed(&id, &e),
                            }
                        }
                        #[cfg(not(feature = "app"))]
                        let _ = &id;
                        busy.set(false);
                    });
                },
                span { aria_hidden: "true", "\u{1F44E}" }
                span { class: "tabular-nums", "{n}" }
            }
        }
    }
}

/// A vote POST failed: log it against the article and tell the reader the
/// vote was not recorded, instead of letting the button return to idle as if
/// it had counted (SPEC-12.1.8).
#[cfg(feature = "app")]
fn vote_failed(article_id: &str, e: &crate::hooks::fetch::api::ApiError) {
    tracing::error!("kb vote failed for {article_id}: {e}");
    crate::hooks::toast::push_toast(
        crate::components::AlertType::Error,
        format!("Your vote was not recorded: {}", e.user_message()),
    );
}

#[component]
fn ReadModeButton(left_collapsed: Signal<bool>, right_collapsed: Signal<bool>) -> Element {
    let mut left_collapsed = left_collapsed;
    let mut right_collapsed = right_collapsed;
    let both = left_collapsed() && right_collapsed();
    rsx! {
        button {
            class: "p-1 text-muted hover:text-content",
            title: if both { "Exit read mode (show panels)" } else { "Read mode (hide panels)" },
            onclick: move |_| {
                let collapse = !(left_collapsed() && right_collapsed());
                left_collapsed.set(collapse);
                right_collapsed.set(collapse);
            },
            if both {
                // arrows pointing inward (minimize / compress)
                svg { class: "h-5 w-5", view_box: "0 0 24 24", fill: "none", stroke: "currentColor", stroke_width: "2", stroke_linecap: "round", stroke_linejoin: "round",
                    path { d: "M9 9L4 4M9 9V5M9 9H5" }
                    path { d: "M15 9l5-5M15 9V5M15 9h4" }
                    path { d: "M9 15l-5 5M9 15v4M9 15H5" }
                    path { d: "M15 15l5 5M15 15v4M15 15h4" }
                }
            } else {
                // arrows pointing outward (expand / fullscreen)
                svg { class: "h-5 w-5", view_box: "0 0 24 24", fill: "none", stroke: "currentColor", stroke_width: "2", stroke_linecap: "round", stroke_linejoin: "round",
                    path { d: "M4 9V4h5" }
                    path { d: "M20 9V4h-5" }
                    path { d: "M4 15v5h5" }
                    path { d: "M20 15v5h-5" }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    fn cat(id: Uuid, parent: Option<Uuid>, name: &str) -> KbCategory {
        KbCategory {
            id,
            name: name.to_string(),
            description: None,
            parent_id: parent,
            slug: name.to_lowercase(),
            visibility: "internal".into(),
            sort_order: 0,
        }
    }

    #[test]
    fn resolves_nested_path_root_first() {
        let root = Uuid::new_v4();
        let child = Uuid::new_v4();
        let cats = vec![cat(root, None, "Networking"), cat(child, Some(root), "VPN")];
        let path = resolve_category_path(Some(child), &cats);
        let names: Vec<_> = path.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, vec!["Networking", "VPN"]);
    }

    #[test]
    fn empty_when_no_category() {
        let cats = vec![cat(Uuid::new_v4(), None, "X")];
        assert!(resolve_category_path(None, &cats).is_empty());
    }

    #[test]
    fn empty_when_dangling() {
        let cats = vec![cat(Uuid::new_v4(), None, "X")];
        assert!(resolve_category_path(Some(Uuid::new_v4()), &cats).is_empty());
    }

    /// Resolved parent title reads as "Company version of <title>"; a
    /// missing one carries the explicit fallback, never a silent gap.
    #[test]
    fn parent_header_label_resolves_or_falls_back() {
        assert_eq!(
            parent_header_label(Some("Onboarding")),
            "Company version of Onboarding"
        );
        assert_eq!(
            parent_header_label(None),
            "Company version (parent unavailable)"
        );
        // An empty / whitespace-only parent title reads the same as a
        // missing one: a header saying "Company version of " with no name
        // would read as a broken template.
        assert_eq!(
            parent_header_label(Some("")),
            "Company version (parent unavailable)"
        );
        assert_eq!(
            parent_header_label(Some("   ")),
            "Company version (parent unavailable)"
        );
    }

    /// A blank sort order still saves as 0, a good one parses, and a
    /// bad one is a message rather than a silent 0.
    #[test]
    fn sort_order_reports_instead_of_defaulting() {
        assert_eq!(parse_sort_order(""), Ok(0));
        assert_eq!(parse_sort_order("   "), Ok(0));
        assert_eq!(parse_sort_order(" 12 "), Ok(12));
        assert_eq!(parse_sort_order("-3"), Ok(-3));
        assert!(parse_sort_order("first").is_err());
        assert!(parse_sort_order("1.5").is_err());
        assert!(parse_sort_order("2147483648").is_err());
    }

    /// Blank stays "none", a picked id parses, and anything else
    /// still reads as "none" but has been logged on the way through.
    #[test]
    fn picked_uuid_keeps_blank_as_none() {
        let id = Uuid::new_v4();
        assert_eq!(picked_uuid("", "article category"), None);
        assert_eq!(picked_uuid("   ", "article category"), None);
        assert_eq!(
            picked_uuid(&format!(" {id} "), "article category"),
            Some(id)
        );
        assert_eq!(picked_uuid("uncategorised", "article category"), None);
    }

    fn art(id: Uuid, category: Option<Uuid>, title: &str) -> KbArticle {
        KbArticle {
            id,
            title: title.to_string(),
            slug: title.to_lowercase(),
            author_id: None,
            author_name: None,
            updated_by_id: None,
            updated_by_name: None,
            current_version: 0,
            content: String::new(),
            summary: None,
            category_id: category,
            visibility: "internal".into(),
            status: "published".into(),
            view_count: 0,
            helpful_count: 0,
            not_helpful_count: 0,
            published_at: None,
            tags: vec![],
            company_ids: vec![],
            company_names: vec![],
            parent_article_id: None,
            created_at: None,
            updated_at: None,
            template_variables: vec![],
        }
    }

    #[test]
    fn nests_children_and_articles() {
        let root = Uuid::new_v4();
        let child = Uuid::new_v4();
        let cats = vec![cat(root, None, "Net"), cat(child, Some(root), "VPN")];
        let arts = vec![art(Uuid::new_v4(), Some(child), "Setup")];
        let (roots, uncat) = build_kb_tree(&cats, &arts);
        assert_eq!(roots.len(), 1);
        assert_eq!(roots[0].children.len(), 1);
        assert_eq!(roots[0].children[0].articles[0].title, "Setup");
        assert!(uncat.is_empty());
    }

    #[test]
    fn prunes_categories_with_no_articles_anywhere() {
        // Empty root drops; root that only holds a non-empty child survives,
        // and its own empty sibling child drops with it.
        let empty = Uuid::new_v4();
        let root = Uuid::new_v4();
        let child = Uuid::new_v4();
        let bare_child = Uuid::new_v4();
        let cats = vec![
            cat(empty, None, "Empty"),
            cat(root, None, "Net"),
            cat(child, Some(root), "VPN"),
            cat(bare_child, Some(root), "Unused"),
        ];
        let arts = vec![art(Uuid::new_v4(), Some(child), "Setup")];
        let (roots, _) = build_kb_tree(&cats, &arts);
        assert_eq!(roots.len(), 2);
        let pruned = prune_empty_categories(&roots);
        let names: Vec<_> = pruned.iter().map(|n| n.category.name.as_str()).collect();
        assert_eq!(names, vec!["Net"]);
        let kids: Vec<_> = pruned[0]
            .children
            .iter()
            .map(|n| n.category.name.as_str())
            .collect();
        assert_eq!(kids, vec!["VPN"]);
    }

    #[test]
    fn category_holding_its_own_article_survives_pruning() {
        let root = Uuid::new_v4();
        let cats = vec![cat(root, None, "Net")];
        let arts = vec![art(Uuid::new_v4(), Some(root), "Setup")];
        let (roots, _) = build_kb_tree(&cats, &arts);
        assert_eq!(prune_empty_categories(&roots).len(), 1);
        // The same category with its last article removed disappears.
        let (roots, _) = build_kb_tree(&cats, &[]);
        assert!(prune_empty_categories(&roots).is_empty());
    }

    #[test]
    fn uncategorized_bucket_collects_orphans() {
        let arts = vec![art(Uuid::new_v4(), None, "Loose")];
        let (roots, uncat) = build_kb_tree(&[], &arts);
        assert!(roots.is_empty());
        assert_eq!(uncat.len(), 1);
    }

    #[test]
    fn slug_follows_title_until_touched() {
        assert_eq!(next_slug("My Article", false), Some(slugify("My Article")));
        assert_eq!(next_slug("My Article", true), None);
    }

    #[test]
    fn slugify_normalizes_unsafe_author_input() {
        // A known bad-slug repro value becomes URL-safe.
        assert_eq!(
            slugify("Bad Slug With Spaces!!! <>"),
            "bad-slug-with-spaces"
        );
        // Already-valid slugs survive unchanged (idempotent).
        assert_eq!(slugify("my-valid-slug"), "my-valid-slug");
    }

    #[test]
    fn sanitize_tags_strips_markup_and_caps_length() {
        let tags = sanitize_tags(&format!("tag1, <script>, {}", "x".repeat(100)));
        // Markup chars are stripped, the over-long tag is capped to TAG_MAX.
        assert_eq!(
            tags,
            vec![
                "tag1".to_string(),
                "script".to_string(),
                "x".repeat(TAG_MAX)
            ]
        );
    }

    #[test]
    fn sanitize_tags_drops_empty_and_control_only() {
        // Whitespace-only, comma-only, and control-character-only entries drop out.
        assert_eq!(sanitize_tags("  , \t , a , "), vec!["a".to_string()]);
        assert!(sanitize_tags("").is_empty());
    }

    /// `resolve_company_names` used to issue one `GET
    /// /contacts/companies/{id}` per scoped company (N requests to render N
    /// scope badges). A source scan, not a runtime request count: like the
    /// `archive_scope_tests` module in `pages::contacts`, `use_resource` only
    /// runs under the `app` feature, so no host test can observe the actual
    /// HTTP calls a render makes. What is pinned instead is the shape of the
    /// function: exactly one network call, not one per loop iteration over
    /// `ids`, and that call is the batched list endpoint.
    #[test]
    fn resolve_company_names_issues_one_batched_request_not_one_per_id() {
        let src = include_str!("knowledge_base.rs");
        let body = src
            .split("async fn resolve_company_names")
            .nth(1)
            .expect("resolve_company_names not found")
            .split_once("\n}\n")
            .expect("function body not closed")
            .0;
        let network_calls = body.matches("fetch::api::get").count();
        assert_eq!(
            network_calls, 1,
            "resolve_company_names must issue exactly one network call \
             regardless of how many company ids are resolved (a 5+ company \
             article must cost one request, not five); found {network_calls} \
             call(s) in:\n{body}"
        );
        assert!(
            body.contains("get_all_authed"),
            "resolve_company_names must fetch companies through one batched \
             list call (get_all_authed), not a per-id GET"
        );
        assert!(
            !body.contains("/contacts/companies/{id}") && !body.contains("/contacts/companies/{"),
            "resolve_company_names must not build a per-id company URL"
        );
    }

    // The company-scope rules.

    fn scope(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs
            .iter()
            .map(|(id, name)| (id.to_string(), name.to_string()))
            .collect()
    }

    #[test]
    fn company_scope_error_only_for_empty_client_specific() {
        // The one case the server 422s.
        assert_eq!(
            company_scope_error("client_specific", &[]),
            Some("Select at least one company for a client-specific article.")
        );
        // One company is enough.
        assert_eq!(
            company_scope_error("client_specific", &scope(&[("id-1", "Acme Corp")])),
            None
        );
        // Every other visibility saves with no company at all.
        assert_eq!(company_scope_error("internal", &[]), None);
        assert_eq!(company_scope_error("public", &[]), None);
        assert_eq!(company_scope_error("", &[]), None);
    }

    #[test]
    fn company_scope_clear_note_names_what_is_lost() {
        let selected = scope(&[("id-1", "Acme Corp"), ("id-2", "Globex")]);
        assert_eq!(
            company_scope_clear_note("internal", &selected),
            "Saving as Internal removes the company scope (Acme Corp, Globex)."
        );
        assert_eq!(
            company_scope_clear_note("public", &selected),
            "Saving as Public removes the company scope (Acme Corp, Globex)."
        );
        // Nothing to lose: no selection, or the visibility that keeps it.
        assert!(company_scope_clear_note("internal", &[]).is_empty());
        assert!(company_scope_clear_note("client_specific", &selected).is_empty());
        // A company whose name did not resolve is still named, by its id, so
        // the note never understates what the save drops.
        assert_eq!(
            company_scope_clear_note("internal", &scope(&[("id-1", "")])),
            "Saving as Internal removes the company scope (id-1)."
        );
    }

    #[test]
    fn client_specific_badge_label_carries_the_count() {
        assert_eq!(
            client_specific_badge_label("client_specific", 2),
            "Client-specific (2)"
        );
        // A scoped-to-nothing article reads as (0) rather than as a plain
        // Client-specific badge, since no portal user can see it.
        assert_eq!(
            client_specific_badge_label("client_specific", 0),
            "Client-specific (0)"
        );
        // Every other visibility keeps the shared label untouched.
        assert_eq!(client_specific_badge_label("internal", 0), "Internal");
        assert_eq!(client_specific_badge_label("public", 3), "Public");
        assert_eq!(client_specific_badge_label("", 0), "Internal");
    }

    #[test]
    fn company_label_falls_back_to_the_id() {
        assert_eq!(company_label("id-1", "Acme Corp"), "Acme Corp");
        assert_eq!(company_label("id-1", "   "), "id-1");
    }

    #[test]
    fn add_scope_company_label_reads_by_count() {
        assert_eq!(add_scope_company_label(0), "Add a company");
        assert_eq!(add_scope_company_label(1), "Add another company");
    }

    /// A 422 field path for a templated article's row routes to the
    /// matching per-row slot, in either the bracket or the dotted
    /// shape (the validator layer's exact format is not something the
    /// SPA pins).
    #[test]
    fn tplvar_index_handles_both_server_shapes() {
        assert_eq!(parse_tplvar_index("template_variables[0].name"), Some(0));
        assert_eq!(
            parse_tplvar_index("template_variables[12].default"),
            Some(12)
        );
        assert_eq!(parse_tplvar_index("template_variables.3.name"), Some(3));
        assert_eq!(parse_tplvar_index("template_variables.0"), Some(0));
    }

    #[test]
    fn tplvar_index_rejects_unrelated_fields() {
        assert_eq!(parse_tplvar_index("title"), None);
        assert_eq!(parse_tplvar_index("company_ids[0]"), None);
        assert_eq!(parse_tplvar_index("template_variables"), None);
    }
}

/// The three editor and viewer fixes whose whole point is a lifecycle or a
/// route decision, none of which a rendered snapshot shows.
///
/// Source scans, deliberately. Each of these lives inside a `use_resource` or
/// an event handler that only runs under the `app` feature and needs a real
/// DOM, so no host test can drive them. What is being pinned is the decision,
/// and the decision is visible in the source.
#[cfg(test)]
mod editor_ux_tests {
    const SRC: &str = include_str!("knowledge_base.rs");

    /// The page's code, with two things removed.
    ///
    /// Comment bodies, so a test cannot pass on a phrase that appears only in
    /// the comment explaining it. And this module itself, because every
    /// assertion below quotes the pattern it is looking for, so a scan that
    /// included its own source would match itself and pass no matter what the
    /// page does. That is not hypothetical: it is what the first run of these
    /// tests did.
    fn code_only() -> String {
        let end = SRC
            .find("mod editor_ux_tests")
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

    /// AC1, the jump. The panes were swapped by a `match` on the tab, so the
    /// panel's height was whichever pane was mounted: a 16-row textarea, or a
    /// preview with `min-h-40`. On a short article the document shrank by two
    /// thirds and the browser clamped `scrollTop`, which is the jump. A floor
    /// on the panel is what makes the swap height-neutral.
    ///
    /// The panes and the switcher moved into `MarkdownEditor`, so what this
    /// page still owns is the height it asks that panel for. The pane
    /// behaviour is pinned in `components::markdown_editor`.
    #[test]
    fn the_body_panel_states_its_own_height() {
        let code = code_only();
        assert!(
            code.contains(r#"panel_class: "h-[calc(100vh-16rem)] min-h-[26rem]".to_string()"#),
            "a viewport height so the editor is not 18 rows on a screen with room \
             for forty, and a floor so it does not collapse on a short one"
        );
        assert!(
            code.contains("views: true"),
            "and the body is the editor that gets the switcher"
        );
        assert!(
            code.contains(r#"view_pref_key: "kb_view_mode".to_string()"#),
            "under this page's own key, so an author's choice here does not follow \
             them into a ticket"
        );
        assert!(
            !code.contains("min-h-40") && !code.contains("max-h-[34rem]"),
            "no second height on this page to disagree with the panel's"
        );
        assert!(
            !code.contains("kb_split_preview"),
            "the old split-only preference is gone, not left writing a key nothing \
             reads"
        );
    }

    /// AC5. Cancel was a plain `Link`, so it discarded a half-written article
    /// silently. It has to be a button that consults the dirty state.
    #[test]
    fn cancel_asks_before_discarding_unsaved_work() {
        let code = code_only();
        assert!(
            code.contains("confirming_cancel.set(true)"),
            "Cancel must open a confirmation when the form is dirty"
        );
        assert!(
            code.contains("\"Keep editing\".to_string()"),
            "and the dialog must offer a way back to editing, not just a way out"
        );
        // The clean-form path still leaves at once: a confirmation whose answer
        // is always the same is a click tax, not a safeguard.
        // The gate widened: an upload creates a real article, so a form that
        // is no longer dirty can still have a row to answer for. What has to
        // survive is that a form with NEITHER leaves at once, because a
        // confirmation whose answer is always the same is a click tax.
        assert!(
            code.contains("if dirty() || auto_created() {"),
            "an untouched form with nothing created must still cancel immediately"
        );
    }

    /// The save path keys on the article's id, never on the form's mode.
    ///
    /// An image upload on a NEW article creates the article, so from then on
    /// the form is editing a real row while its mode still says Create. A save
    /// that branched on the mode would POST a second article: the author would
    /// end up with an empty draft holding their image and a published copy
    /// holding a link to it.
    #[test]
    fn saving_after_an_upload_updates_the_article_the_upload_created() {
        let code = code_only();
        assert!(
            code.contains("let existing = article_id.read().clone();"),
            "the save has to ask which article exists, not which mode it started in"
        );
        assert!(
            !code.contains("let result = match &mode {"),
            "branching the save on the form mode is what creates the duplicate"
        );
    }

    /// An article that exists only because an upload needed somewhere to put
    /// a file is litter if the author then discards, so it is deleted - and
    /// a failure to delete it is said out loud rather than swallowed, which
    /// is the project-wide rule.
    #[test]
    fn discarding_removes_an_article_the_upload_created() {
        let code = code_only();
        assert!(
            code.contains("auto_created.set(true)"),
            "the form has to know the row was its own doing"
        );
        assert!(
            code.contains("if auto_created() {") && code.contains("delete_authed(&path)"),
            "and discard has to remove it"
        );
        assert!(
            code.contains("push_toast"),
            "a cleanup that failed leaves an article the author never meant to \
             create; they have to be told"
        );
        // The author is told what they are agreeing to. "Unsaved changes" would
        // be false once a row exists.
        assert!(
            code.contains("message: if auto_created() {"),
            "the confirmation has to say that discarding deletes the article"
        );
    }

    /// The upload never publishes anything.
    ///
    /// The author has pressed a file picker, not Publish. Creating the article
    /// at whatever status the form currently shows would put an unfinished
    /// article in front of readers because someone added a screenshot.
    #[test]
    fn an_upload_creates_a_draft_and_nothing_else() {
        let code = code_only();
        // The upload's create request is the first one in the file; the
        // submit handler's is the second. Sliced to the call that sends it
        // rather than to a brace, because the request body has nested ones.
        let create = code
            .split("let body = CreateKbArticleRequest {")
            .nth(1)
            .expect("the upload builds a create request");
        let create = &create[..create
            .find("post_authed::<KbArticle")
            .unwrap_or(create.len())];
        assert!(
            create.contains(r#"status: "draft".to_string()"#),
            "the auto-created article must be a draft, found: {create}"
        );
    }

    /// Paste goes through the platform listener and an `EventHandler`, and
    /// reuses the same uploader the picker and the drop use.
    ///
    /// The `EventHandler` is the load-bearing half: that listener runs with no
    /// dioxus scope, and a bare closure there is the earlier crash. Reusing
    /// `upload_image` is the other half, because it carries the type and size
    /// checks, the create-the-article-if-needed step and the error reporting;
    /// a second path would have to grow all of it again.
    #[test]
    fn a_pasted_image_takes_the_same_route_as_a_picked_one() {
        let code = code_only();
        assert!(
            code.contains("crate::platform::clipboard::on_paste_image("),
            "the paste listener lives in the platform layer"
        );
        assert!(
            code.contains("EventHandler::new(move |f: (String, String, Vec<u8>)| {"),
            "and reports through an EventHandler, which pushes its own scope"
        );
        // One uploader, two ways in from this page: declared once, then
        // reached by the toolbar's picker (through `on_file`) and the paste
        // handler. The drop zone moved into `MarkdownEditor`, where
        // it arrives through that same `on_file`, so a third path that built
        // its own would have to grow the size checks, the create-the-article
        // step and the error reporting all over again.
        assert_eq!(
            code.matches("upload_image").count(),
            3,
            "one declaration and two entry points: the picker and the paste"
        );
    }

    /// AC1 and AC3 of the metadata/editor spec: the toolbar wraps at narrow
    /// widths rather than scrolling actions off the edge, which is the chosen
    /// collapse strategy rather than being left to overflow.
    #[test]
    fn the_body_has_a_toolbar_that_wraps_rather_than_scrolling() {
        let code = code_only();
        // The toolbar reaches the body through `MarkdownEditor`,
        // which is what the ticket description mounts too.
        assert!(
            code.contains("crate::components::MarkdownEditor {"),
            "the body field needs a formatting toolbar"
        );
        const EDITOR: &str = include_str!("../components/markdown_editor.rs");
        assert!(
            EDITOR.contains("MarkdownToolbar {"),
            "and the editor is what mounts it"
        );
        const TOOLBAR: &str = include_str!("../components/markdown_toolbar.rs");
        assert!(
            TOOLBAR.contains("flex flex-wrap items-center"),
            "the toolbar wraps at narrow widths; without `flex-wrap` the later \
             groups scroll off the edge and become unreachable"
        );
        assert!(
            TOOLBAR.contains(r#"role: "toolbar""#)
                && TOOLBAR.contains(r#"aria_label: "Formatting""#),
            "and is announced as one thing rather than a run of loose buttons"
        );
    }

    /// AC2. The shortcut has to reach both audiences: a `title` is invisible to
    /// a screen reader and an `aria-label` is invisible to a mouse user.
    #[test]
    fn every_toolbar_button_names_its_action_and_shortcut_to_both_audiences() {
        const TOOLBAR: &str = include_str!("../components/markdown_toolbar.rs");
        assert!(
            TOOLBAR.contains(r#"title: "{described}""#)
                && TOOLBAR.contains(r#"aria_label: "{described}""#),
            "the same description feeds the tooltip and the accessible name"
        );
        assert!(
            TOOLBAR.contains(r#"format!("{label} ({k})")"#),
            "and it carries the shortcut, not just the action name"
        );
    }

    /// AC5. The marks have shortcuts, and the link shortcut opens the dialog
    /// rather than wrapping bare syntax, because a link needs a URL.
    #[test]
    fn the_body_field_takes_the_formatting_shortcuts() {
        // The handler moved into `MarkdownEditor` with the toolbar,
        // so the ticket description gets the same chords rather than a second
        // copy of them.
        const EDITOR: &str = include_str!("../components/markdown_editor.rs");
        assert!(
            EDITOR.contains("shortcut_action(chord, &key)"),
            "the body field routes Ctrl/Cmd chords to the shared mapping"
        );
        assert!(
            EDITOR.contains("mods.ctrl() || mods.meta()"),
            "both modifiers, so the same shortcut works on macOS and elsewhere \
             without the component asking which platform it is on"
        );
        assert!(
            EDITOR.contains(r#"key.eq_ignore_ascii_case("k")"#)
                && EDITOR.contains("link_shortcut.set(true)"),
            "Ctrl+K opens the link dialog, since a link needs a URL rather than a wrap"
        );
        assert!(
            code_only().contains("crate::components::MarkdownEditor {"),
            "and this page mounts the editor that carries them"
        );
    }

    /// AC10. The metadata block collapses, but never while the author still
    /// owes a required field: hiding an unfinished form hides the work.
    #[test]
    fn the_metadata_block_collapses_but_not_while_it_is_incomplete() {
        let code = code_only();
        assert!(
            code.contains("let incomplete = meta_must_be_open(&title_v, &slug_v);"),
            "an unfinished form is not collapsible"
        );
        assert!(
            code.contains("let open = meta_open();"),
            "the panel's open state is real, not derived from whether \
             the form is finished - a derived one collapsed around the focused \
             field on the first character typed"
        );
        assert!(
            code.contains("meta_open.set(true);"),
            "an unfinished form still forces the panel open; it is only the \
             closing direction that the author owns"
        );
        assert!(
            code.contains(r#"aria_expanded: if open { "true" } else { "false" }"#),
            "the disclosure state is exposed, not implied by a caret"
        );
    }

    /// AC7. The KB body renders through `components::Markdown`, which is where
    /// the interactive checkbox path lives. Calling `render_markdown`
    /// with `dangerous_inner_html` directly, which is what it did, means the
    /// `data-ti` indices and the delegated click listener never run and the
    /// checkboxes render permanently disabled.
    #[test]
    fn the_article_body_uses_the_shared_markdown_component() {
        let code = code_only();
        assert!(
            code.contains("crate::components::Markdown {"),
            "the article body must go through the shared component"
        );
        assert!(
            code.contains("interactive: can_mutate"),
            "and opt into the interactive checkbox path, gated on reachability because \
             a toggle PUTs the whole article"
        );
        // The last direct render path has been closed. The editor preview used to call
        // `render_markdown` directly, which is how it came to differ from the
        // published article in three ways at once: no resolved @mentions,
        // checkboxes rendered disabled, and a fixed prose density instead of
        // the reader's. A preview that is not the article is the defect the
        // preview exists to prevent.
        assert_eq!(
            code.matches("dangerous_inner_html: crate::utils::markdown::render_markdown")
                .count(),
            0,
            "no surface may render markdown directly any more; the editor preview and \
             the published article must go through the same component or they drift"
        );
    }
}

#[cfg(test)]
mod details_panel_tests {
    use super::meta_must_be_open;

    #[test]
    fn an_untouched_new_article_forces_the_panel_open() {
        assert!(meta_must_be_open("", ""));
        assert!(meta_must_be_open("   ", "  "));
    }

    #[test]
    fn one_character_is_enough_to_stop_forcing_it() {
        // The Title auto-fills the Slug, so both arrive non-empty in the same
        // event. This returning false is correct - what was wrong was letting
        // it CLOSE the panel, which pulled the focused input off the page.
        assert!(!meta_must_be_open("H", "h"));
    }

    #[test]
    fn a_missing_slug_forces_it_open_on_its_own() {
        // The author can clear the slug by hand once they have touched it, and
        // an article cannot be saved without one.
        assert!(meta_must_be_open("How to reset a password", ""));
    }

    #[test]
    fn a_complete_article_does_not_force_it() {
        assert!(!meta_must_be_open(
            "How to reset a password",
            "how-to-reset-a-password"
        ));
    }
}

/// The page hygiene items.
#[cfg(test)]
mod page_hygiene_tests {
    fn head() -> &'static str {
        let src = include_str!("knowledge_base.rs");
        &src[..src.find("mod page_hygiene_tests").expect("this module")]
    }

    /// Edit leads as the primary action, opening a ticket is a real
    /// secondary button, Delete is a ghost at the bottom, and no reading
    /// preference sits among the actions.
    #[test]
    fn the_actions_card_leads_with_edit_and_ends_with_a_demoted_delete() {
        let head = head();
        let actions = &head[head.find("fn ArticleActions(").expect("the card")..];
        let actions = &actions[..actions.find("fn ArticleActionsMenu(").expect("end of card")];
        // The rendered block, past the comment that names the
        // ticket link before the buttons.
        let actions = &actions[actions.find("rsx! {").expect("the rendered block")..];
        let edit = actions.find("\"Edit\"").expect("Edit");
        let ticket = actions
            .find("\"Open ticket about this article\"")
            .expect("Open ticket");
        let delete = actions.find("\"Delete\"").expect("Delete");
        assert!(
            edit < ticket && ticket < delete,
            "order: Edit, Open ticket, Delete"
        );
        assert!(
            actions.contains("LinkButton { to: Route::KBArticleEdit { id: article_id.clone() }, variant: ButtonVariant::Primary, class: \"block w-full\".to_string(), \"Edit\" }"),
            "Edit is the primary action"
        );
        assert!(
            actions.contains("LinkButton { to: format!(\"{}?{qs}\", Route::TicketNew {}), variant: ButtonVariant::Secondary, class: \"block w-full\".to_string(), \"Open ticket about this article\" }"),
            "Open ticket is a real secondary button"
        );
        assert!(
            actions.contains("variant: ButtonVariant::Ghost,\n                class: \"w-full text-red-600 dark:text-red-400\".to_string(),"),
            "Delete is a ghost in the destructive colour"
        );
        assert!(
            !actions.contains("ButtonVariant::Danger"),
            "no solid red block in the card"
        );
        assert!(
            !head.contains("fn DensityToggle("),
            "the density toggle left the page"
        );
        assert!(
            !head.contains("Comfortable"),
            "no density label on the article page"
        );
    }

    /// The density preference is still read here under the key the
    /// settings page writes, so a choice made before this keeps working.
    #[test]
    fn the_article_still_reads_the_density_the_settings_page_writes() {
        let head = head();
        assert!(head.contains("crate::utils::prefs::get_bool(\"kb_density\", true)"));
        let settings = include_str!("settings.rs");
        assert!(
            settings.contains("crate::utils::prefs::set_bool(\"kb_density\", next)"),
            "the Appearance page writes the same key"
        );
        assert!(
            settings.contains("name: \"kb_density\""),
            "as a labelled select"
        );
    }

    #[test]
    fn an_uncategorised_article_gets_its_own_crumb() {
        let head = head();
        let crumb = &head[head.find("fn KbBreadcrumb(").expect("the breadcrumb")..];
        let crumb = &crumb[..crumb.find("fn KbTreeNav(").expect("end")];
        assert!(crumb.contains("if path.is_empty() {"));
        assert!(crumb.contains("\"{UNCATEGORISED_CRUMB}\""));
        assert_eq!(super::UNCATEGORISED_CRUMB, "Uncategorised");
    }
}

/// Attribution, version rows, and the restore that shows its
/// diff first.
#[cfg(test)]
mod history_tests {
    use super::{attribution_parts, change_kind_label, person_label};
    use chrono::{DateTime, TimeZone, Utc};

    fn fixed(ts: &Option<DateTime<Utc>>) -> String {
        ts.map(|dt| dt.format("%b %d, %Y %H:%M").to_string())
            .unwrap_or_else(|| "-".to_string())
    }

    fn joined(parts: &[(String, Option<String>)]) -> String {
        parts.iter().map(|(t, _)| t.as_str()).collect()
    }

    #[test]
    fn the_header_names_the_author_and_the_editor_and_never_an_id() {
        let created = Some(Utc.with_ymd_and_hms(2026, 9, 7, 10, 12, 0).unwrap());
        let updated = Some(Utc.with_ymd_and_hms(2026, 9, 8, 9, 40, 0).unwrap());
        let parts = attribution_parts(
            Some("Ada Lovelace"),
            None,
            &created,
            Some("Grace Hopper"),
            None,
            &updated,
            fixed,
        );
        assert_eq!(
            joined(&parts),
            "Created by Ada Lovelace Sep 07, 2026 10:12 · Updated by Grace Hopper Sep 08, 2026 09:40"
        );
        // Every timestamp phrase carries its ISO form for the wrapping
        // `time` element (N5).
        assert_eq!(parts[1].1.as_deref(), Some("2026-09-07T10:12:00+00:00"));
        assert_eq!(parts[3].1.as_deref(), Some("2026-09-08T09:40:00+00:00"));
    }

    #[test]
    fn an_untouched_article_claims_no_editor() {
        let created = Some(Utc.with_ymd_and_hms(2026, 9, 7, 10, 12, 0).unwrap());
        let parts = attribution_parts(
            Some("Ada Lovelace"),
            None,
            &created,
            Some("Ada Lovelace"),
            None,
            &created,
            fixed,
        );
        let line = joined(&parts);
        assert!(!line.contains("Updated by"), "{line}");
    }

    #[test]
    fn a_missing_name_prints_unknown() {
        let created = Some(Utc.with_ymd_and_hms(2026, 9, 7, 10, 12, 0).unwrap());
        let updated = Some(Utc.with_ymd_and_hms(2026, 9, 8, 9, 40, 0).unwrap());
        let line = joined(&attribution_parts(
            None,
            None,
            &created,
            Some("  "),
            None,
            &updated,
            fixed,
        ));
        assert!(line.starts_with("Created by Unknown "), "{line}");
        assert!(line.contains("Updated by Unknown "), "{line}");
        assert_eq!(person_label(None), "Unknown");
        assert_eq!(person_label(Some(" ")), "Unknown");
        assert_eq!(person_label(Some(" Ada ")), "Ada");
    }

    #[test]
    fn a_version_row_leads_with_what_kind_of_change_it_was() {
        assert_eq!(change_kind_label("create", None), "Created");
        assert_eq!(change_kind_label("edit", None), "Edited");
        assert_eq!(change_kind_label("restore", Some(3)), "Restored from v3");
        assert_eq!(change_kind_label("restore", None), "Restored");
        // A kind this build does not know reads as an edit rather than
        // failing the page.
        assert_eq!(change_kind_label("merge", None), "Edited");
    }

    /// The card never repeats the article title per row, restore goes
    /// through a dialog that shows the diff, a failed restore is reported
    /// rather than swallowed, and the edit form sends its note.
    #[test]
    fn restore_shows_its_diff_and_reports_its_failure() {
        let src = include_str!("knowledge_base.rs");
        let head = &src[..src.find("mod history_tests").expect("this module")];
        let card = &head[head.find("fn VersionHistoryCard(").expect("the card")..];
        let card = &card[..card
            .find("// New / edit article pages")
            .expect("end of card")];
        assert!(
            card.contains("ConfirmDialog {")
                && card.contains(
                    "LineDiffView { old: live_content.clone(), new: target_content.clone() }"
                ),
            "restore confirms on a dialog that shows the live body against the version"
        );
        assert!(
            card.contains(
                "restore_error.set(format!(\"Could not restore: {}\", err.user_message()))"
            ),
            "a failed restore is reported inside the dialog"
        );
        assert!(
            !card.contains("if crate::hooks::fetch::api::post_authed::<KbArticle, _>(&path, &serde_json::json!({})).await.is_ok()"),
            "the one-click, swallow-the-error restore is gone"
        );
        assert!(
            card.contains("Badge { variant: BadgeVariant::Gray, \"Current\" }"),
            "the live version is marked"
        );
        assert!(
            !card.contains("p { class: \"mt-0.5 text-muted truncate\", \"{title}\" }"),
            "the row no longer repeats the article title"
        );
        assert!(
            head.contains("change_note: change_note_opt.clone(),"),
            "the edit form sends its note on the PUT"
        );
        assert!(
            head.contains("if !is_contact {\n                                VersionHistoryCard {"),
            "the history is not rendered on a contact session"
        );
    }
}

/// The table of contents and the linked tickets panel.
#[cfg(test)]
mod rail_tests {
    use super::{relation_label, toc_indent_rem, KB_ARTICLE_BODY_ID};

    fn head() -> &'static str {
        let src = include_str!("knowledge_base.rs");
        &src[..src.find("mod rail_tests").expect("this module")]
    }

    #[test]
    fn the_shallowest_heading_is_flush_and_each_level_steps_in() {
        assert_eq!(toc_indent_rem(2, 2), 0.75);
        assert_eq!(toc_indent_rem(3, 2), 1.5);
        assert_eq!(
            toc_indent_rem(1, 2),
            0.75,
            "a level above the minimum does not go negative"
        );
    }

    #[test]
    fn a_relation_reads_as_what_it_means() {
        assert_eq!(relation_label("source"), "Opened from this article");
        assert_eq!(relation_label("procedure"), "Works this procedure");
        assert_eq!(relation_label("other"), "other");
    }

    /// The body wrapper's id cannot be a heading id (slugs are lower-case),
    /// the watcher observes inside it, and the contents link marks the
    /// current section with more than colour.
    #[test]
    fn the_toc_follows_the_body_it_wraps() {
        let head = head();
        assert!(KB_ARTICLE_BODY_ID.chars().any(|c| c.is_ascii_uppercase()));
        assert!(
            head.contains("div { id: KB_ARTICLE_BODY_ID,"),
            "the body renders inside the root"
        );
        assert!(
            head.contains(
                "crate::platform::dom::watch_active_heading(KB_ARTICLE_BODY_ID, on_active);"
            ),
            "the watcher observes that root"
        );
        let toc = &head[head.find("fn ArticleToc(").expect("the toc")..];
        let toc = &toc[..toc.find("fn toc_indent_rem(").expect("end")];
        assert!(toc.contains("\"aria-current\": if is_active { \"true\" } else { \"false\" },"));
        assert!(
            toc.contains("\"border-l-2 border-accent font-medium text-content\""),
            "border and weight, not colour alone"
        );
        assert!(
            toc.contains("e.prevent_default();"),
            "the router stays out of a hash jump"
        );
        assert!(
            toc.contains("if headings.is_empty() {\n        return rsx! {};"),
            "no empty contents card"
        );
    }

    /// The rail order and the contact gate: linked tickets is staff only,
    /// the contents sit above the history.
    #[test]
    fn the_rail_gates_the_tickets_and_orders_the_cards() {
        let head = head();
        let rail = &head[head
            .find("MeasuredDurationCard { article_id: props.id.clone() }")
            .expect("rail")..];
        let tickets = rail
            .find("LinkedTicketsCard { article_id: props.id.clone() }")
            .expect("tickets card");
        let toc = rail
            .find("ArticleToc { content: article.content.clone() }")
            .expect("toc");
        let versions = rail.find("VersionHistoryCard {").expect("versions");
        assert!(
            tickets < toc && toc < versions,
            "tickets, contents, versions"
        );
        let before_tickets = &rail[..tickets];
        assert!(
            before_tickets.trim_end().ends_with("if !is_contact {"),
            "tickets are staff only: {before_tickets}"
        );
    }
}

/// The editor shows the inline anchors and warns before it
/// orphans one.
#[cfg(test)]
mod editor_anchor_tests {
    fn head() -> &'static str {
        let src = include_str!("knowledge_base.rs");
        &src[..src.find("mod editor_anchor_tests").expect("this module")]
    }

    /// The form submits through the acknowledgement flow: the first call
    /// passes false and stops on an orphan with the dialog open; the dialog's
    /// "Save anyway" calls again with true; "Go back" clears it. The check
    /// runs before the save is armed, and only on an edit that has anchors.
    #[test]
    fn a_save_that_orphans_an_anchor_asks_first_and_never_blocks() {
        let head = head();
        assert!(head.contains("let handle_submit = use_callback(move |ack: bool| {"));
        assert!(
            head.contains("handle_submit.call(false);"),
            "the form's own submit"
        );
        assert!(
            head.contains("handle_submit.call(true);"),
            "Save anyway re-enters acknowledged"
        );
        // The decision moved into `orphan_check`, which also
        // reports a check that could not run; the call site is what is pinned.
        let check = head.find("match orphan_check(").expect("the check");
        let armed = head[check..]
            .find("is_submitting.set(true);")
            .expect("the arming");
        assert!(armed > 0, "the check runs before the save is armed");
        assert!(head.contains("confirm_text: \"Save anyway\".to_string(),"));
        assert!(head.contains("cancel_text: \"Go back\".to_string(),"));
        assert!(head.contains("oncancel: move |_| orphan_warning.set(Vec::new()),"));
        assert!(!head.contains("destructive: true,\n                            onconfirm: move |_| {\n                                orphan_warning.set(Vec::new());"), "not a destructive dialog");
    }

    /// The preview loop places the same marks the article page does, on the
    /// editor's own preview box, and only for an edit.
    #[test]
    fn the_preview_reuses_the_article_placement_on_the_editor_pane() {
        let head = head();
        assert!(
            head.contains("if edit_id_for_comments.is_some() {"),
            "a create places nothing"
        );
        assert!(head.contains("crate::components::markdown_editor_preview_id(KB_SOURCE_ID)"));
        assert!(head.contains("crate::pages::kb_inline::place(&text, &roots)"));
        assert!(head.contains("crate::platform::anchor_dom::apply_highlights(&preview, &specs);"));
        assert!(
            head.contains("crate::platform::timer::sleep_ms(700).await;"),
            "a debounce, not a keystroke"
        );
    }
}

/// The nine error-visibility findings from the specification pass.
///
/// The decisions that can be pulled out of a hook are tested directly. The rest
/// live inside a `use_resource` or an event handler that only runs under the
/// `app` feature with a real DOM, so, as in `editor_ux_tests`, what is pinned is
/// the decision as it appears in the source.
#[cfg(test)]
mod error_visibility_tests {
    use super::*;
    use crate::utils::error::FieldError;

    /// The page's code without comment bodies and without this module, so an
    /// assertion can neither pass on a comment nor match its own pattern.
    fn code() -> String {
        let src = include_str!("knowledge_base.rs");
        let end = src
            .find("mod error_visibility_tests")
            .expect("this module is part of this file");
        src[..end]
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

    /// The source between `start` and the first `end` after it.
    fn between(code: &str, start: &str, end: &str) -> String {
        let from = code.find(start).unwrap_or_else(|| panic!("{start}"));
        let rest = &code[from..];
        rest[..rest
            .find(end)
            .unwrap_or_else(|| panic!("{end} after {start}"))]
            .to_string()
    }

    fn fe(field: &str, message: &str) -> FieldError {
        FieldError {
            field: field.to_string(),
            message: message.to_string(),
            code: "invalid".to_string(),
        }
    }

    /// Finding 1: a failed vote POST was dropped by an `if let Ok` with no
    /// else, and the button went back to idle as if it had counted.
    #[test]
    fn a_failed_vote_is_logged_and_said() {
        let code = code();
        let bar = between(&code, "fn RatingBar(", "fn vote_failed(");
        assert_eq!(
            bar.matches("Err(e) => vote_failed(&id, &e)").count(),
            2,
            "both the helpful and the not-helpful POST report a failure"
        );
        let helper = between(&code, "fn vote_failed(", "fn ReadModeButton(");
        assert!(helper.contains("tracing::error!") && helper.contains("{article_id}"));
        assert!(helper.contains("Your vote was not recorded"));
    }

    /// Finding 2: the vote seed failed silently, and neither it nor the scoped
    /// companies lookup re-ran on a tenant switch (SPEC-12.6.1).
    #[test]
    fn the_vote_seed_logs_a_failure_and_follows_the_tenant() {
        let code = code();
        assert!(
            !code.contains("if let Ok(fb)"),
            "no vote result is dropped on the floor"
        );
        let seed = between(&code, "use_reactive!(|id_for_vote|", "}));");
        assert!(seed.contains("active_tenant_generation()"));
        assert!(seed.contains("tracing::warn!(\"kb vote seed failed for {id_for_vote}: {e}\")"));
        let scoped = between(
            &code,
            "let scoped_companies_resource = use_resource(",
            "});",
        );
        assert!(scoped.contains("active_tenant_generation()"));
    }

    /// Finding 3: a 422 on `title` landed in the Template variables banner.
    #[test]
    fn only_template_variable_errors_reach_the_template_banner() {
        let fields = vec![
            fe("title", "Title is required"),
            fe("slug", "Slug is taken"),
            fe("template_variables[1].name", "Name is required"),
            fe("template_variables[9].name", "Row nine is gone"),
            fe("template_variables", "Too many variables"),
        ];
        let (rows, banner) = route_template_var_errors(&fields, Vec::new(), 2, &[0, 1]);
        assert_eq!(rows, vec![String::new(), "Name is required".to_string()]);
        assert_eq!(
            banner,
            vec![
                "Row nine is gone".to_string(),
                "Too many variables".to_string()
            ],
            "title and slug errors belong to the top banner alone"
        );
    }

    #[test]
    fn a_second_error_on_a_row_is_appended_not_replaced() {
        let fields = vec![fe("template_variables.0.name", "Second")];
        let (rows, banner) = route_template_var_errors(&fields, vec!["First".to_string()], 1, &[0]);
        assert_eq!(rows, vec!["First; Second".to_string()]);
        assert!(banner.is_empty());
    }

    /// UI row 0 is blank and dropped before send, so UI row 1 (named "x")
    /// lands at POSTed index 0. A 422 on `template_variables[0]`
    /// must translate through the map and land in `row_errors[1]`, the UI
    /// row that produced it, not in `row_errors[0]`, the blank row the user
    /// never touched.
    #[test]
    fn a_posted_index_translates_to_the_ui_row_that_produced_it() {
        let fields = vec![fe("template_variables[0].name", "Invalid name")];
        let posted_index_map = vec![1]; // POSTed index 0 came from UI row 1
        let (rows, banner) = route_template_var_errors(&fields, Vec::new(), 2, &posted_index_map);
        assert_eq!(rows, vec![String::new(), "Invalid name".to_string()]);
        assert!(banner.is_empty());
    }

    /// An index with no corresponding UI row (map empty, or index out of its
    /// bounds) still falls back to the banner, unchanged from current
    /// behavior.
    #[test]
    fn an_unmapped_posted_index_falls_back_to_the_banner() {
        let fields = vec![fe("template_variables[0].name", "Orphaned")];
        let (rows, banner) = route_template_var_errors(&fields, Vec::new(), 1, &[]);
        assert_eq!(rows, vec![String::new()]);
        assert_eq!(banner, vec!["Orphaned".to_string()]);

        let fields = vec![fe("template_variables[5].name", "Out of range")];
        let (rows, banner) = route_template_var_errors(&fields, Vec::new(), 1, &[0]);
        assert_eq!(rows, vec![String::new()]);
        assert_eq!(banner, vec!["Out of range".to_string()]);
    }

    /// Finding 4: a failed load rendered the "No ticket-driving articles yet"
    /// empty state.
    #[test]
    fn a_failed_ticket_driving_load_is_not_the_empty_state() {
        let code = code();
        assert!(
            code.contains("let top_driving_failed = matches!(*top_driving_snapshot, Some(None));")
        );
        let card = between(
            &code,
            "Card { title: \"Top ticket-driving articles\"",
            "No ticket-driving articles yet.",
        );
        let failed = card
            .find("if top_driving_failed")
            .expect("the failure branch");
        let loading = card
            .find("top_driving_loading")
            .expect("the loading branch");
        assert!(
            failed < loading,
            "the failure is decided before loading and empty"
        );
        assert!(card.contains("Could not load ticket-driving articles."));
    }

    /// Finding 5: a failed tree load pruned the rail to nothing.
    #[test]
    fn a_failed_tree_load_says_so_in_the_rail() {
        let code = code();
        assert_eq!(
            code.matches("load_failed: tree_failed,").count(),
            2,
            "list and detail pages"
        );
        assert_eq!(
            code.matches(
                "let tree_failed = matches!(*tree_articles_resource.read_unchecked(), Some(None));"
            )
            .count(),
            2
        );
        let nav = between(&code, "fn KbTreeNav(", "build_kb_tree(");
        assert!(nav.contains("if load_failed") && nav.contains("Could not load the article list."));
    }

    /// Finding 6: a failed comments fetch became an empty list and the
    /// orphan warning was skipped.
    #[test]
    fn an_orphan_check_that_cannot_run_says_so() {
        assert_eq!(
            orphan_check(Some(&Err("Network error.".to_string())), "a", "b", &[]),
            OrphanCheck::Unavailable("Network error.".to_string())
        );
        assert!(matches!(
            orphan_check(None, "a", "b", &[]),
            OrphanCheck::Unavailable(_)
        ));
        assert_eq!(
            orphan_check(Some(&Ok(Vec::new())), "a", "b", &[]),
            OrphanCheck::Clear
        );
        let code = code();
        assert!(code
            .contains("OrphanCheck::Unavailable(why) => { orphan_check_error.set(why); return; }"));
        assert!(
            !code.contains(".flatten() .unwrap_or_default()"),
            "no Err folds into an empty list"
        );
    }

    /// Finding 7: a parse failure of the page's own picks was discarded.
    #[test]
    fn template_picks_parse_and_a_bad_string_renders_with_none() {
        let picks = parse_template_picks(r#"{"host":"vpn"}"#);
        assert_eq!(picks.get("host").map(String::as_str), Some("vpn"));
        assert!(parse_template_picks("not json").is_empty());
        let code = code();
        assert!(!code.contains("serde_json::from_str(&picks_debounced.read()).unwrap_or_default()"));
        let helper = between(&code, "fn parse_template_picks(", "fn picked_uuid(");
        assert!(helper.contains("tracing::error!"));
    }

    /// Finding 8: a toggle that could not be applied returned silently with
    /// the DOM checkbox flipped.
    #[test]
    fn a_task_toggle_that_cannot_apply_restores_the_box_and_says_so() {
        let code = code();
        let miss = between(&code, "toggle_task(&src, i) else {", "return; };");
        assert!(miss.contains("tracing::warn!"));
        assert!(miss.contains("push_toast"));
        assert!(
            miss.contains("ar.restart()"),
            "re-fetch to put the box back"
        );
    }

    /// Finding 9: "-3" is accepted, so the message cannot say 0 is the floor.
    #[test]
    fn the_sort_order_message_names_the_range_it_accepts() {
        assert_eq!(parse_sort_order("-3"), Ok(-3));
        let message = parse_sort_order("first").expect_err("not a number");
        assert!(message.contains("-2147483648"), "{message}");
        assert!(!message.contains("between 0"), "{message}");
    }
}
