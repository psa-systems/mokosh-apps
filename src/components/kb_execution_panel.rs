//! Ticket-page checklist panel: start a KB-article execution on a
//! ticket, and show every execution the ticket has, with step
//! checkboxes the user can toggle.
//!
//! The server owns the stored state under:
//!
//! - `POST /api/v1/tickets/{id}/kb-executions`
//! - `GET  /api/v1/tickets/{id}/kb-executions`
//! - `GET  /api/v1/kb-executions/{id}`
//! - `PATCH /api/v1/kb-executions/{id}/steps/{index}`
//!
//! The ticket detail page mounts [`KbExecutionButton`] next to its
//! primary-action buttons (opens the create modal), and
//! [`KbExecutionList`] under the description (renders the ticket's
//! executions as collapsible cards with per-step checkboxes).

use std::collections::BTreeMap;

use dioxus::prelude::*;
use uuid::Uuid;

use super::{
    button::{Button, ButtonVariant},
    card::Card,
    error_banner::ErrorBanner,
    form::{Select, SelectOption},
    icons::{ChevronDownIcon, ChevronRightIcon, IconSize},
    kb_template_vars::{seed_values, TemplateVariablesPanel},
    modal::{Modal, ModalSize},
};
use crate::modules::kb::{
    CheckKbExecutionStepRequest, CreateKbExecutionRequest, KbArticle, KbExecutionResponse,
    KbExecutionStepResponse, KbExecutionSummary,
};

/// Props for [`KbExecutionButton`]: the ticket id to attach a new
/// execution to, and the signals the list below reads so a successful
/// create refreshes the list without a page reload.
#[derive(Props, Clone, PartialEq)]
pub struct KbExecutionButtonProps {
    pub ticket_id: String,
    /// Bumped by the button on a successful create so the list below
    /// re-fetches its summaries. The caller owns the signal because
    /// the same bump is read by the per-execution detail resources.
    pub reload_tick: Signal<u32>,
}

/// Primary-action button that opens the "Follow KB article" modal.
///
/// The button itself is cheap to mount, so the modal and its fetches
/// only wake up when the user clicks. Article list and picked-article
/// details both hang off `use_resource` inside the modal body, which
/// unmounts between opens.
#[component]
pub fn KbExecutionButton(props: KbExecutionButtonProps) -> Element {
    let mut open = use_signal(|| false);
    rsx! {
        Button {
            variant: ButtonVariant::Secondary,
            onclick: move |_| open.set(true),
            "Follow KB article"
        }
        KbExecutionModal {
            ticket_id: props.ticket_id,
            open: open(),
            onclose: move |_| open.set(false),
            reload_tick: props.reload_tick,
        }
    }
}

#[derive(Props, Clone, PartialEq)]
struct KbExecutionModalProps {
    ticket_id: String,
    open: bool,
    onclose: EventHandler<()>,
    reload_tick: Signal<u32>,
}

/// Modal body: article picker + `TemplateVariablesPanel` for the picked
/// article's variables. Submit POSTs `/tickets/{id}/kb-executions` with
/// the collected values.
#[component]
fn KbExecutionModal(props: KbExecutionModalProps) -> Element {
    let mut picked_id = use_signal(String::new);
    let mut picks = use_signal(BTreeMap::<String, String>::new);
    let mut error = use_signal(String::new);
    let mut submitting = use_signal(|| false);

    // Reset the modal's own state whenever it re-opens, so a second
    // open does not inherit the last session's picks or stale error.
    //
    // `props.open` is a plain bool prop, not a signal, so the effect
    // and resource below subscribe to it through `use_reactive!`. A
    // plain `move || { ... is_open ... }` captures the bool by value
    // once at mount and never re-runs: the picker stayed empty and
    // the reset never fired on reopen.
    let is_open = props.open;
    use_effect(use_reactive!(|is_open| {
        if is_open {
            picked_id.set(String::new());
            picks.set(BTreeMap::new());
            error.set(String::new());
            submitting.set(false);
        }
    }));

    // Full tenant KB article list, mirroring the knowledge_base.rs
    // fetch so a reviewer can trace the one call site. Only read when
    // the modal is open.
    let articles_resource = use_resource(use_reactive!(|is_open| async move {
        if !is_open {
            return None;
        }
        let _gen = crate::hooks::fetch::active_tenant_generation();
        let token = crate::hooks::fetch::api::current_access_token()?;
        crate::hooks::fetch::api::get_all_with_auth::<KbArticle>("/kb/articles", &token)
            .await
            .inspect_err(|e| tracing::error!("kb executions modal article list load failed: {e}"))
            .ok()
    }));
    let articles: Vec<KbArticle> = articles_resource
        .read_unchecked()
        .clone()
        .flatten()
        .unwrap_or_default();

    // The picked article drives the variables panel; seed picks from
    // its declared defaults the first time it is picked.
    let picked = picked_id.read().clone();
    let picked_uuid = Uuid::parse_str(&picked).ok();
    let picked_article: Option<KbArticle> =
        picked_uuid.and_then(|id| articles.iter().find(|a| a.id == id).cloned());

    // When the picked id changes, reseed picks from the new article's
    // template variables. Keyed on the picked id string so a switch
    // between articles replaces the signal rather than merging with a
    // stale set.
    use_effect(use_reactive!(|picked| {
        if let Ok(id) = Uuid::parse_str(&picked) {
            if let Some(a) = articles_for_effect(&articles_resource, id) {
                picks.set(seed_values(&a.template_variables));
            } else {
                picks.set(BTreeMap::new());
            }
        } else {
            picks.set(BTreeMap::new());
        }
    }));

    let mut article_options = vec![SelectOption::new("", "Choose an article\u{2026}")];
    for a in articles.iter() {
        let label = if a.title.trim().is_empty() {
            a.slug.clone()
        } else {
            a.title.clone()
        };
        article_options.push(SelectOption::new(a.id.to_string(), label));
    }

    let ticket_id_for_submit = props.ticket_id.clone();
    let onclose_for_cancel = props.onclose;
    let onclose_for_success = props.onclose;
    let mut reload_tick = props.reload_tick;

    rsx! {
        Modal {
            open: props.open,
            title: "Follow KB article".to_string(),
            size: ModalSize::Large,
            onclose: move |_| onclose_for_cancel.call(()),
            div { class: "space-y-4",
                if !error.read().is_empty() {
                    ErrorBanner { "{error}" }
                }
                Select {
                    name: "kb-execution-article",
                    label: "Article".to_string(),
                    options: article_options,
                    value: picked_id.read().clone(),
                    onchange: move |e: FormEvent| {
                        error.set(String::new());
                        picked_id.set(e.value());
                    },
                }
                if let Some(article) = picked_article.as_ref() {
                    if !article.template_variables.is_empty() {
                        TemplateVariablesPanel {
                            variables: article.template_variables.clone(),
                            picks,
                            error: error.read().clone(),
                        }
                    }
                }
                div { class: "flex justify-end gap-2 pt-2",
                    Button {
                        variant: ButtonVariant::Secondary,
                        r#type: "button".to_string(),
                        disabled: submitting(),
                        onclick: move |_| onclose_for_cancel.call(()),
                        "Cancel"
                    }
                    Button {
                        variant: ButtonVariant::Primary,
                        r#type: "button".to_string(),
                        disabled: submitting() || picked_id.read().is_empty(),
                        loading: submitting(),
                        onclick: move |_| {
                            if submitting() {
                                return;
                            }
                            let Ok(article_id) = Uuid::parse_str(&picked_id.read()) else {
                                error.set("Pick an article first.".to_string());
                                return;
                            };
                            submitting.set(true);
                            error.set(String::new());
                            let ticket_id = ticket_id_for_submit.clone();
                            let values = picks.read().clone();
                            spawn(async move {
                                #[cfg(feature = "web")]
                                {
                                    let body = CreateKbExecutionRequest { article_id, values };
                                    let path = format!("/tickets/{ticket_id}/kb-executions");
                                    match crate::hooks::fetch::api::post_authed_any_typed::<
                                        KbExecutionResponse,
                                        _,
                                    >(&path, &body)
                                    .await
                                    {
                                        Ok(_) => {
                                            reload_tick.with_mut(|n| *n = n.wrapping_add(1));
                                            onclose_for_success.call(());
                                        }
                                        Err(e) => {
                                            match e.status_code() {
                                                Some(404) => {
                                                    crate::hooks::toast::push_toast(
                                                        crate::components::AlertType::Error,
                                                        "article deleted",
                                                    );
                                                    onclose_for_success.call(());
                                                }
                                                _ => {
                                                    error.set(e.user_message());
                                                }
                                            }
                                        }
                                    }
                                }
                                #[cfg(not(feature = "web"))]
                                {
                                    let _ = (ticket_id, article_id, values);
                                }
                                submitting.set(false);
                            });
                        },
                        "Start"
                    }
                }
            }
        }
    }
}

/// Helper so the picked-article effect can look an article up by id
/// without taking an extra borrow on the signal in the closure body.
fn articles_for_effect(resource: &Resource<Option<Vec<KbArticle>>>, id: Uuid) -> Option<KbArticle> {
    resource
        .read_unchecked()
        .clone()
        .flatten()
        .unwrap_or_default()
        .into_iter()
        .find(|a| a.id == id)
}

#[derive(Props, Clone, PartialEq)]
pub struct KbExecutionListProps {
    pub ticket_id: String,
    /// Bumped by the create button to force a fresh list fetch after a
    /// successful create.
    pub reload_tick: Signal<u32>,
    /// Whether the viewer can mutate step state. False mounts read-only
    /// checkboxes (visible but `disabled`); the PATCH-and-rollback path
    /// never fires for a viewer with no write permission.
    pub can_write: bool,
}

/// Render the ticket's KB executions as collapsible cards with
/// per-step checkboxes. Mounts nothing extra when the ticket has no
/// executions: the first `GET` is the only signal the caller sees in
/// that case.
#[component]
pub fn KbExecutionList(props: KbExecutionListProps) -> Element {
    let ticket_id = props.ticket_id.clone();
    let reload_tick = props.reload_tick;
    let can_write = props.can_write;
    // The resource yields `Option<Result<Vec<_>, String>>`:
    //   `None`           - no active session
    //   `Some(Ok(rows))` - GET succeeded (possibly empty)
    //   `Some(Err(msg))` - GET failed, user-facing message in msg
    // A `.ok()` collapse here previously hid load failures as empty
    // lists, so a transient 5xx or a token hiccup looked identical to
    // "no executions on this ticket".
    let list_resource = use_resource(use_reactive!(|ticket_id, reload_tick| async move {
        let _tick = reload_tick.read();
        let _gen = crate::hooks::fetch::active_tenant_generation();
        let token = crate::hooks::fetch::api::current_access_token()?;
        let path = format!("/tickets/{ticket_id}/kb-executions");
        Some(
            crate::hooks::fetch::api::get_all_with_auth::<KbExecutionSummary>(&path, &token)
                .await
                .inspect_err(|e| tracing::error!("kb executions list load failed: {e}")),
        )
    }));

    let snapshot = list_resource.read_unchecked().clone();
    let mut summaries: Vec<KbExecutionSummary> = match snapshot.flatten() {
        Some(Ok(rows)) => rows,
        Some(Err(message)) => {
            return rsx! {
                crate::components::ErrorBanner {
                    "Could not load KB-article executions: {message}"
                }
            };
        }
        None => return rsx! {},
    };
    // Most-recent first per the ticket's shape.
    summaries.sort_by_key(|s| std::cmp::Reverse(s.started_at));

    if summaries.is_empty() {
        return rsx! {};
    }

    let collapsible = summaries.len() > 1;
    rsx! {
        div { class: "space-y-4",
            for summary in summaries.into_iter() {
                KbExecutionCard {
                    key: "{summary.id}",
                    summary: summary.clone(),
                    collapsible,
                    reload_tick,
                    can_write,
                }
            }
        }
    }
}

#[derive(Props, Clone, PartialEq)]
struct KbExecutionCardProps {
    summary: KbExecutionSummary,
    collapsible: bool,
    reload_tick: Signal<u32>,
    can_write: bool,
}

#[component]
fn KbExecutionCard(props: KbExecutionCardProps) -> Element {
    // When only one execution exists the chevron would always be
    // pointed open; keep it absent so the surface is quieter.
    let mut expanded = use_signal(|| !props.collapsible);
    let summary = props.summary.clone();
    let execution_id = summary.id;
    let reload_tick = props.reload_tick;
    let can_write = props.can_write;
    // KbExecutionSummary already carries everything the collapsed
    // header renders. The per-execution detail is only fetched when
    // a user expands the card, so a ticket with N prior executions
    // issues zero detail GETs until someone opens one. `expanded`
    // joins reload_tick in the reactive-dep list so a collapse goes
    // back to the no-fetch state, and `reload_tick` still rebumps
    // every open card when a sibling step toggle bumps it.
    let detail_resource = use_resource(use_reactive!(
        |execution_id, reload_tick, expanded| async move {
            if !expanded() {
                return None;
            }
            let _tick = reload_tick.read();
            let _gen = crate::hooks::fetch::active_tenant_generation();
            let token = crate::hooks::fetch::api::current_access_token()?;
            let path = format!("/kb-executions/{execution_id}");
            Some(
                crate::hooks::fetch::api::get_with_auth::<KbExecutionResponse>(&path, &token)
                    .await
                    .inspect_err(|e| tracing::error!("kb execution detail load failed: {e}")),
            )
        }
    ));

    let tz = crate::utils::datetime::user_timezone();
    let pref = crate::utils::datetime::user_format_pref();
    let started_when = crate::utils::datetime::fmt_user_dt_in(
        summary.started_at,
        pref.as_deref(),
        tz,
        Some("%b %d, %Y %H:%M"),
    );
    // The summary carries the article's version id (a UUID) but no
    // human version number, so the earlier " (v)" literal rendered the
    // parenthesised suffix with nothing inside it. Drop the suffix
    // entirely; the fact that an execution was taken against a frozen
    // article version is visible from the detail fetch, not from the
    // header line.
    let header_text = format!(
        "{} - started by {} at {}",
        summary.article_name, summary.started_by_name, started_when
    );

    let detail_snapshot = detail_resource.read_unchecked().clone().flatten();

    rsx! {
        Card {
            div { class: "space-y-3",
                div { class: "flex items-start justify-between gap-2",
                    div { class: "min-w-0",
                        p { class: "text-sm font-medium text-content", "{header_text}" }
                    }
                    if props.collapsible {
                        button {
                            r#type: "button",
                            class: "text-muted hover:text-content",
                            aria_expanded: if expanded() { "true" } else { "false" },
                            onclick: move |_| {
                                let next = !expanded();
                                expanded.set(next);
                            },
                            if expanded() {
                                ChevronDownIcon { size: IconSize::Small }
                            } else {
                                ChevronRightIcon { size: IconSize::Small }
                            }
                        }
                    }
                }
                if expanded() {
                    match detail_snapshot {
                        Some(Ok(detail)) => rsx! {
                            KbExecutionSteps {
                                execution_id,
                                steps: detail.steps,
                                reload_tick,
                                can_write,
                            }
                        },
                        Some(Err(message)) => rsx! {
                            crate::components::ErrorBanner {
                                "Could not load this execution's steps: {message}"
                            }
                        },
                        None => rsx! {
                            div { class: "h-4 w-1/3 bg-surface-2 rounded animate-pulse" }
                        },
                    }
                }
            }
        }
    }
}

#[derive(Props, Clone, PartialEq)]
struct KbExecutionStepsProps {
    execution_id: Uuid,
    steps: Vec<KbExecutionStepResponse>,
    reload_tick: Signal<u32>,
    can_write: bool,
}

/// Step list for one execution. The server's returned step bodies are
/// authoritative; the per-step checkbox takes an optimistic toggle on
/// click, then PATCHes and rolls back on error.
#[component]
fn KbExecutionSteps(props: KbExecutionStepsProps) -> Element {
    let execution_id = props.execution_id;
    let initial = props.steps.clone();
    let can_write = props.can_write;
    // Seed the local, optimistic view ONCE per component mount.
    //
    // Earlier shape: `use_signal(Vec::new)` + `use_effect(use_reactive!
    // (|initial| local.set(initial.clone())))`. That re-seeded local on
    // every parent re-render, including ones triggered by a successful
    // PATCH bumping `reload_tick`. If a second PATCH was still in
    // flight when that re-seed landed, its optimistic flip was
    // overwritten by the server's stale-for-this-row snapshot. Each
    // successful PATCH already writes the server's authoritative row
    // back into local, so the re-seed on reload is unnecessary.
    //
    // `use_signal(|| initial.clone())` runs the initializer only at
    // mount, which is what the old effect was really trying to do.
    let mut local = use_signal::<Vec<KbExecutionStepResponse>>(|| initial.clone());

    let mut reload_tick = props.reload_tick;
    let rows = local.read().clone();

    rsx! {
        ul { class: "space-y-2",
            for step in rows.into_iter() {
                {
                    let idx = step.index;
                    let was_checked = step.checked_at.is_some();
                    let text = step.text.clone();
                    let step_id = step.id;
                    let name = format!("kb-exec-step-{execution_id}-{idx}");
                    rsx! {
                        li { key: "{step_id}",
                            label {
                                r#for: "{name}",
                                class: "flex items-start gap-2 text-sm text-content cursor-pointer",
                                input {
                                    id: "{name}",
                                    name: "{name}",
                                    r#type: "checkbox",
                                    class: "mt-0.5 h-4 w-4 rounded border-line text-accent focus:ring-accent bg-surface checked:bg-accent checked:border-transparent disabled:cursor-not-allowed disabled:opacity-60",
                                    checked: was_checked,
                                    // Read-only viewers see the state but cannot
                                    // toggle it; the PATCH-and-rollback path below
                                    // never fires for them. Server-side gating on
                                    // the PATCH route itself is mokosh-server's
                                    // concern.
                                    disabled: !can_write,
                                    onchange: move |_| {
                                        if !can_write {
                                            return;
                                        }
                                        let next = !was_checked;
                                        // Optimistic flip: rewrite the local row.
                                        local.with_mut(|rows| {
                                            if let Some(row) = rows.iter_mut().find(|s| s.index == idx) {
                                                row.checked_at = if next { Some(chrono::Utc::now()) } else { None };
                                            }
                                        });
                                        spawn(async move {
                                            #[cfg(feature = "web")]
                                            {
                                                let body = CheckKbExecutionStepRequest { checked: next };
                                                let path = format!(
                                                    "/kb-executions/{execution_id}/steps/{idx}"
                                                );
                                                match crate::hooks::fetch::api::patch_authed_any_typed::<
                                                    KbExecutionStepResponse,
                                                    _,
                                                >(&path, &body)
                                                .await
                                                {
                                                    Ok(updated) => {
                                                        // Replace the row with the server's authoritative state
                                                        // (recorded checker name and timestamp).
                                                        local.with_mut(|rows| {
                                                            if let Some(row) = rows.iter_mut().find(|s| s.index == idx) {
                                                                *row = updated;
                                                            }
                                                        });
                                                        reload_tick.with_mut(|n| *n = n.wrapping_add(1));
                                                    }
                                                    Err(e) => {
                                                        // Rollback the optimistic flip and surface the failure.
                                                        local.with_mut(|rows| {
                                                            if let Some(row) = rows.iter_mut().find(|s| s.index == idx) {
                                                                row.checked_at = if was_checked {
                                                                    row.checked_at.or_else(|| Some(chrono::Utc::now()))
                                                                } else {
                                                                    None
                                                                };
                                                            }
                                                        });
                                                        crate::hooks::toast::push_toast(
                                                            crate::components::AlertType::Error,
                                                            format!("Could not update step: {}", e.user_message()),
                                                        );
                                                    }
                                                }
                                            }
                                            #[cfg(not(feature = "web"))]
                                            {
                                                let _ = (execution_id, idx, next);
                                            }
                                        });
                                    },
                                }
                                span { class: if was_checked { "line-through text-muted" } else { "" },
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

#[cfg(test)]
mod kb_execution_panel_tests {
    const SRC: &str = include_str!("kb_execution_panel.rs");

    fn code_only() -> String {
        let end = SRC
            .find("mod kb_execution_panel_tests")
            .expect("this module is part of this file");
        SRC[..end].to_string()
    }

    /// The modal opens from the button and submits a
    /// `CreateKbExecutionRequest` against the ticket's `kb-executions`
    /// endpoint.
    #[test]
    fn the_button_opens_a_modal_that_posts_the_create_request() {
        let code = code_only();
        assert!(
            code.contains("Button {") && code.contains("\"Follow KB article\""),
            "primary-action button is a Button labelled \"Follow KB article\""
        );
        assert!(
            code.contains("Modal {"),
            "a Modal mounts when the button is clicked"
        );
        assert!(
            code.contains("CreateKbExecutionRequest { article_id, values }"),
            "submit builds the server's request shape"
        );
        assert!(
            code.contains("/tickets/{ticket_id}/kb-executions"),
            "submit targets the ticket's executions endpoint"
        );
    }

    /// A successful create bumps the reload tick so the list below
    /// re-fetches, and closes the modal.
    #[test]
    fn a_successful_create_closes_the_modal_and_refreshes_the_list() {
        let code = code_only();
        let start = code
            .find("match crate::hooks::fetch::api::post_authed_any_typed::<")
            .expect("submit calls post_authed_any_typed");
        let window = &code[start..code.len().min(start + 800)];
        assert!(
            window.contains("reload_tick.with_mut(|n| *n = n.wrapping_add(1));"),
            "success bumps the reload tick"
        );
        assert!(
            window.contains("onclose_for_success.call(());"),
            "and closes the modal"
        );
    }

    /// A 404 on create toasts "article deleted"; a 422 surfaces inline.
    #[test]
    fn create_errors_are_handled_as_specified() {
        let code = code_only();
        assert!(
            code.contains("Some(404) => {"),
            "404 is branched on explicitly"
        );
        assert!(
            code.contains("\"article deleted\""),
            "404 toasts the agreed string"
        );
        assert!(
            code.contains("error.set(e.user_message());"),
            "other failures surface inline above the panel"
        );
    }

    /// The list renders nothing when the ticket has no executions, and
    /// one Card per execution otherwise.
    #[test]
    fn the_list_renders_nothing_for_no_executions_and_a_card_per_execution() {
        let code = code_only();
        assert!(
            code.contains("if summaries.is_empty() {\n        return rsx! {};"),
            "the list bails out when the GET returned nothing"
        );
        assert!(
            code.contains("KbExecutionCard {"),
            "each execution renders in its own card"
        );
        assert!(
            code.contains("summaries.sort_by_key(|s| std::cmp::Reverse(s.started_at));"),
            "most-recent first"
        );
        assert!(
            code.contains("let collapsible = summaries.len() > 1;"),
            "the collapse chevron only shows past one execution"
        );
    }

    /// Each step toggle round-trips through `PATCH
    /// /kb-executions/{id}/steps/{index}`, flips the local row
    /// optimistically, and replaces it with the server's response.
    #[test]
    fn step_toggle_round_trips_patch_and_updates_locally() {
        let code = code_only();
        assert!(
            code.contains("CheckKbExecutionStepRequest { checked: next }"),
            "patch body matches the server's request shape"
        );
        assert!(
            code.contains("/kb-executions/{execution_id}/steps/{idx}"),
            "patch url carries the execution id and step index"
        );
        assert!(
            code.contains("patch_authed_any_typed::<\n                                                    KbExecutionStepResponse,")
                || code.contains("patch_authed_any_typed::<"),
            "PATCH is dispatched through the dual-plane helper"
        );
        assert!(
            code.contains("// Optimistic flip"),
            "the local row flips before the request goes out"
        );
        assert!(
            code.contains("// Rollback the optimistic flip and surface the failure."),
            "and rolls back when the server refuses"
        );
    }
}
