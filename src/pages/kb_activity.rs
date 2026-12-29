//! The activity stream at the foot of a knowledge base article.
//!
//! One stream of two things the page already fetches: the comments and the
//! versions, merged by time, oldest first, so "what happened to this
//! article" reads top to bottom. Tabs narrow it to comments or history; a
//! version event is one line that opens to the version diff; a comment is
//! a thread one reply deep, resolvable at the root, editable by its author
//! or an admin, and its text goes through the same `components::Markdown`
//! as the article, so there is no second, laxer render path for a body
//! someone else typed. The composer is the same editor as everywhere else,
//! with the same `@handle` autocomplete; the server records and notifies
//! the mention.
//!
//! No server activity endpoint: the merge is the client's, because both
//! halves are already on it and the order is a sort.

use chrono::{DateTime, Utc};
use dioxus::prelude::*;

use crate::components::{
    Avatar, Button, ButtonSize, ButtonVariant, Card, ConfirmDialog, ErrorBanner, Popover,
    PopoverRole,
};
use crate::hooks::dropdown_nav::use_dropdown_nav;
use crate::modules::kb::{
    CreateKbCommentRequest, KbArticle, KbArticleVersion, KbComment, UpdateKbCommentRequest,
};
use crate::pages::knowledge_base::{change_kind_label, person_label, when_label, LineDiffView};
use crate::utils::datetime::fmt_relative;

/// Which slice of the stream is showing. Remembered in `prefs` under
/// `kb_activity_tab`, which is what "Activity settings" is here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tab {
    All,
    Comments,
    History,
}

impl Tab {
    pub const ALL: [Tab; 3] = [Tab::All, Tab::Comments, Tab::History];

    pub fn key(self) -> &'static str {
        match self {
            Tab::All => "all",
            Tab::Comments => "comments",
            Tab::History => "history",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Tab::All => "All activity",
            Tab::Comments => "Comments",
            Tab::History => "History",
        }
    }

    // SPEC-12.1.11: an unrecognized stored key falls back to All activity.
    pub fn from_key(key: &str) -> Tab {
        match key {
            "comments" => Tab::Comments,
            "history" => Tab::History,
            _ => Tab::All,
        }
    }

    /// The tab an arrow key lands on: left goes back, right goes on, both
    /// wrapping, the WAI-ARIA tabs pattern.
    // SPEC-12.1.11: arrow-key tab stepping wraps at both ends.
    pub fn step(self, forward: bool) -> Tab {
        let idx = Tab::ALL.iter().position(|t| *t == self).unwrap_or(0);
        let n = Tab::ALL.len();
        let next = if forward {
            (idx + 1) % n
        } else {
            (idx + n - 1) % n
        };
        Tab::ALL[next]
    }
}

/// One thing in the stream.
// SPEC-12.2.3: client-only union of fetched DTOs; no server schema of its own.
#[derive(Clone, Debug, PartialEq)]
pub enum Entry {
    /// A root comment with its replies.
    Thread(KbComment),
    /// A version, with the version before it for the diff.
    Version {
        version: KbArticleVersion,
        previous: Option<KbArticleVersion>,
    },
}

impl Entry {
    fn at(&self) -> DateTime<Utc> {
        match self {
            Entry::Thread(c) => c.created_at,
            Entry::Version { version, .. } => version.created_at.unwrap_or_default(),
        }
    }
}

/// Merge the two halves by time, oldest first, and apply the tab and the
/// resolved filter. Versions come newest first from the card's fetch, so the
/// previous version of each is the one after it in that order.
///
/// `focused` carries the thread an "Open thread" action pointed at; that
/// thread is included even when the current tab is History or it is
/// resolved and show_resolved is off, so the link never dead-ends.
// SPEC-12.1.12, SPEC-12.6.4: merge by time, tab and resolved filters, predecessor pairing.
// SPEC-12.21.2: an Open-thread target shows regardless of tab or resolved filter.
pub fn build_stream(
    comments: &[KbComment],
    versions_newest_first: &[KbArticleVersion],
    tab: Tab,
    show_resolved: bool,
    focused: Option<uuid::Uuid>,
) -> Vec<Entry> {
    let mut out: Vec<Entry> = Vec::new();
    for c in comments {
        let is_focused = focused == Some(c.id);
        let in_tab = tab != Tab::History;
        let in_resolved = show_resolved || c.resolved_at.is_none();
        if is_focused || (in_tab && in_resolved) {
            out.push(Entry::Thread(c.clone()));
        }
    }
    if tab != Tab::Comments {
        for (idx, v) in versions_newest_first.iter().enumerate() {
            out.push(Entry::Version {
                version: v.clone(),
                previous: versions_newest_first.get(idx + 1).cloned(),
            });
        }
    }
    out.sort_by_key(Entry::at);
    out
}

/// The versions with no `created_at`. `Entry::at` sorts them as the epoch,
/// first in the stream, and the row shows "-"; the card logs these ids once
/// per load so the gap is findable.
pub fn undated_versions(versions: &[KbArticleVersion]) -> Vec<uuid::Uuid> {
    versions
        .iter()
        .filter(|v| v.created_at.is_none())
        .map(|v| v.id)
        .collect()
}

/// What an empty stream says, or `None` when the slice the tab shows failed
/// to load: its error banner explains the emptiness, and "No history to
/// show." under "Could not load the history." would claim there is none
/// (SPEC-12.5.6).
pub fn empty_state(tab: Tab, comments_failed: bool, versions_failed: bool) -> Option<&'static str> {
    let failed = match tab {
        Tab::Comments => comments_failed,
        Tab::History => versions_failed,
        Tab::All => comments_failed || versions_failed,
    };
    if failed {
        return None;
    }
    Some(match tab {
        Tab::Comments => "No comments yet. Start the discussion below.",
        Tab::History => "No history to show.",
        Tab::All => "Nothing has happened here yet.",
    })
}

// SPEC-12.3.6: the only persisted state in this scope.
const TAB_PREF: &str = "kb_activity_tab";
const RESOLVED_PREF: &str = "kb_activity_show_resolved";

#[component]
pub fn ArticleActivity(
    article: KbArticle,
    versions_resource: Resource<Option<Vec<KbArticleVersion>>>,
    /// Read by the page and shared with the inline layer.
    comments_resource: Resource<Option<Vec<KbComment>>>,
    /// The anchored roots whose passage is no longer in the article, as
    /// the inline layer found on this render.
    orphans: Signal<Vec<uuid::Uuid>>,
    /// The thread a mark asked to jump to.
    focus_thread: Signal<Option<uuid::Uuid>>,
) -> Element {
    let article_id = article.id.to_string();
    let mut comments_resource = comments_resource;
    // SPEC-12.1.11, SPEC-12.20.1: restore the persisted tab and resolved preference.
    let mut tab = use_signal(|| Tab::from_key(&crate::utils::prefs::get_str(TAB_PREF, "all")));
    let mut show_resolved = use_signal(|| crate::utils::prefs::get_bool(RESOLVED_PREF, false));
    // Disclosure of a plain checkbox, not a command menu, so it goes
    // through Popover's menu-less role and gets Escape-to-close from
    // use_dropdown_nav the same way OverflowActions does.
    let mut settings_nav = use_dropdown_nav("kb-activity-settings").menu();
    let mut error = use_signal(String::new);
    use_effect(move || {
        if let Some(Some(versions)) = &*versions_resource.read() {
            for id in undated_versions(versions) {
                tracing::warn!("kb article version {id} has no created_at; it sorts first in the activity stream");
            }
        }
    });
    let auth = crate::hooks::auth::use_auth();
    let (me, my_name, my_avatar, is_admin, can_write) = {
        let a = auth.read();
        (
            a.user.as_ref().map(|u| u.id),
            a.user
                .as_ref()
                .map(|u| {
                    format!("{} {}", u.first_name, u.last_name)
                        .trim()
                        .to_string()
                })
                .unwrap_or_default(),
            a.user.as_ref().and_then(|u| u.avatar_url.clone()),
            a.is_admin(),
            a.can_write(),
        )
    };
    let can_mutate = crate::hooks::use_can_mutate();
    let mention_directory = crate::hooks::use_mention_directory(true);

    let comments_snap = comments_resource.read_unchecked().clone();
    let versions_snap = versions_resource.read_unchecked().clone();
    let comments: Vec<KbComment> = comments_snap.clone().flatten().unwrap_or_default();
    // SPEC-12.20.12: not enforced here, see the tracked defect (a failed versions fetch shows an empty History tab, not "Could not load the history.").
    let versions: Vec<KbArticleVersion> = versions_snap.clone().flatten().unwrap_or_default();
    let stream = build_stream(&comments, &versions, tab(), show_resolved(), focus_thread());
    let comments_failed = matches!(comments_snap, Some(None));
    // The fetch already logged the failure (`knowledge_base.rs`); this is the
    // reader's half of it.
    let versions_failed = matches!(versions_snap, Some(None));
    let loading = comments_snap.is_none();
    // SPEC-12.6.4: mutations restart the shared comments resource.
    let on_changed = EventHandler::new(move |_: ()| comments_resource.restart());
    let people = crate::hooks::mention_people(&mention_directory);

    rsx! {
        div { class: "mt-8",
            Card { title: "Activity",
                div { class: "flex items-center justify-between gap-3 border-b border-line pb-2 mb-4",
                    // The three slices, a real tablist so the arrow keys
                    // walk it.
                    div {
                        role: "tablist",
                        "aria-label": "Activity",
                        class: "inline-flex gap-1 rounded-lg bg-surface-2 p-1",
                        // SPEC-12.1.11: ArrowLeft/ArrowRight walk the tablist and move focus.
                        onkeydown: move |e: KeyboardEvent| {
                            let next = match e.key() {
                                Key::Named(NamedKey::ArrowRight) => Some(tab().step(true)),
                                Key::Named(NamedKey::ArrowLeft) => Some(tab().step(false)),
                                _ => None,
                            };
                            if let Some(next) = next {
                                e.prevent_default();
                                tab.set(next);
                                crate::utils::prefs::set_str(TAB_PREF, next.key());
                                crate::platform::dom::focus_by_id(&format!("kb-activity-tab-{}", next.key()));
                            }
                        },
                        for t in Tab::ALL {
                            {
                                let selected = tab() == t;
                                let cls = if selected {
                                    "bg-surface text-content shadow-sm"
                                } else {
                                    "text-muted hover:text-content"
                                };
                                rsx! {
                                    button {
                                        key: "{t.key()}",
                                        id: "kb-activity-tab-{t.key()}",
                                        r#type: "button",
                                        role: "tab",
                                        "aria-selected": if selected { "true" } else { "false" },
                                        tabindex: if selected { "0" } else { "-1" },
                                        class: "rounded-md px-3 py-1 text-xs font-medium focus:outline-none focus:ring-2 focus:ring-accent {cls}",
                                        // SPEC-12.20.1: clicking a tab selects and persists it.
                                        onclick: move |_| {
                                            tab.set(t);
                                            crate::utils::prefs::set_str(TAB_PREF, t.key());
                                        },
                                        "{t.label()}"
                                    }
                                }
                            }
                        }
                    }
                    // "Activity settings": what stays folded.
                    div { class: "relative",
                        Popover {
                            open: settings_nav.is_open(),
                            label: "Activity settings",
                            role: PopoverRole::None,
                            trigger_class: "text-xs text-muted hover:text-content",
                            trigger: rsx! {
                                "Activity settings "
                                span { aria_hidden: "true", "\u{25be}" }
                            },
                            width: "w-56",
                            ontoggle: move |_| {
                                if settings_nav.is_open() {
                                    settings_nav.close();
                                } else {
                                    settings_nav.open();
                                }
                            },
                            onclose: move |_| settings_nav.close(),
                            onkeydown: move |e: KeyboardEvent| {
                                settings_nav.keydown_menu(&e, 1);
                            },
                            label { class: "flex items-center gap-2 text-sm text-content",
                                input {
                                    r#type: "checkbox",
                                    checked: show_resolved(),
                                    onchange: move |e: FormEvent| {
                                        let on = e.checked();
                                        // SPEC-12.20.1: persist the resolved-thread visibility.
                                        show_resolved.set(on);
                                        crate::utils::prefs::set_bool(RESOLVED_PREF, on);
                                    },
                                }
                                "Show resolved threads"
                            }
                        }
                    }
                }

                if !error.read().is_empty() {
                    ErrorBanner { "{error.read()}" }
                }
                // SPEC-12.5.6: a failed comments fetch is shown beside the history half.
                if comments_failed {
                    ErrorBanner { "Could not load the comments." }
                }
                if versions_failed && tab() != Tab::Comments {
                    ErrorBanner { "Could not load the history." }
                }

                // SPEC-12.20.2: loading and per-tab empty states.
                if loading && stream.is_empty() {
                    p { class: "text-sm text-subtle", "Loading…" }
                } else if stream.is_empty() {
                    if let Some(text) = empty_state(tab(), comments_failed, versions_failed) {
                        p { class: "text-sm text-subtle italic", "{text}" }
                    }
                } else {
                    // P2-13: the comments/history stream mutates in place as
                    // the active tab or data changes.
                    ul { class: "space-y-4", aria_live: "polite",
                        for entry in stream.iter() {
                            match entry {
                                Entry::Thread(root) => rsx! {
                                    li { key: "c-{root.id}", id: "kb-comment-{root.id}",
                                        CommentThread {
                                            root: root.clone(),
                                            article_id: article_id.clone(),
                                            me,
                                            is_admin,
                                            can_mutate,
                                            people: people.clone(),
                                            orphaned: orphans.read().contains(&root.id),
                                            focused: focus_thread() == Some(root.id),
                                            on_changed,
                                            on_error: move |m: String| error.set(m),
                                        }
                                    }
                                },
                                Entry::Version { version, previous } => rsx! {
                                    li { key: "v-{version.id}",
                                        VersionEvent { version: version.clone(), previous: previous.clone() }
                                    }
                                },
                            }
                        }
                    }
                }

                // The composer: the same editor as everywhere, the reader's own
                // disc beside it, Ctrl/Cmd+Enter to send.
                // SPEC-12.20.3: no root composer on the History tab.
                // Hide composer from ReadOnly callers.
                if can_write && tab() != Tab::History {
                    div { class: "mt-6 pt-4 border-t border-line",
                        CommentComposer {
                            article_id: article_id.clone(),
                            parent_id: None,
                            anchor: None,
                            author_name: my_name.clone(),
                            author_avatar: my_avatar.clone(),
                            can_mutate,
                            people: people.clone(),
                            placeholder: "Write a comment, @mention people".to_string(),
                            submit_label: "Comment".to_string(),
                            // SPEC-12.20.11: a successful root post clears the page banner.
                            on_posted: move |_| {
                                error.set(String::new());
                                on_changed.call(());
                            },
                            on_cancel: None,
                        }
                    }
                }
            }
        }
    }
}

/// A version as a stream line: what kind of change, by whom, when, the note,
/// and a disclosure to the diff against the version before.
#[component]
// SPEC-12.20.4: version line, note, timestamp fallback and diff toggle.
fn VersionEvent(version: KbArticleVersion, previous: Option<KbArticleVersion>) -> Element {
    let mut open = use_signal(|| false);
    let kind = change_kind_label(&version.change_kind, version.restored_from_version);
    let who = person_label(version.edited_by_name.as_deref());
    let when = version
        .created_at
        .map(fmt_relative)
        .unwrap_or_else(|| "-".to_string());
    let absolute = when_label(&version.created_at);
    let note = version
        .change_note
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let n = version.version_number;
    rsx! {
        div { class: "flex gap-3 text-sm",
            Avatar { name: who.clone() }
            div { class: "min-w-0 flex-1",
                p { class: "text-content",
                    span { class: "font-medium", "{who}" }
                    " {kind.to_lowercase()} the article (v{n}) "
                    time {
                        class: "text-subtle",
                        title: "{absolute}",
                        datetime: "{version.created_at.map(|d| d.to_rfc3339()).unwrap_or_default()}",
                        "{when}"
                    }
                }
                if let Some(note) = note {
                    p { class: "italic text-muted", "\u{201c}{note}\u{201d}" }
                }
                if let Some(previous) = previous.as_ref() {
                    button {
                        r#type: "button",
                        class: "mt-1 text-xs text-accent hover:opacity-90",
                        "aria-expanded": if open() { "true" } else { "false" },
                        onclick: move |_| open.toggle(),
                        if open() { "Hide changes" } else { "Show changes" }
                    }
                    if open() {
                        div { class: "mt-2",
                            LineDiffView { old: previous.content.clone(), new: version.content.clone() }
                        }
                    }
                }
            }
        }
    }
}

/// A root comment with its replies, the reply composer under it, and the
/// resolve control on the root. A resolved thread folds to one line.
#[component]
fn CommentThread(
    root: KbComment,
    article_id: String,
    me: Option<uuid::Uuid>,
    is_admin: bool,
    can_mutate: bool,
    people: Vec<crate::utils::mentions::Mention>,
    /// The passage this thread was anchored to is gone.
    orphaned: bool,
    /// A mark asked to jump here.
    focused: bool,
    on_changed: EventHandler<()>,
    on_error: EventHandler<String>,
) -> Element {
    let mut replying = use_signal(|| false);
    let mut busy = use_signal(|| false);
    // Hide reply/resolve affordances from ReadOnly callers.
    let can_write = crate::hooks::use_auth().read().can_write();
    // A thread whose anchor does not parse shows no quote; once per
    // mount, name it in the log so the missing quote is findable.
    use_hook(|| {
        if crate::pages::kb_inline::anchor_unreadable(&root) {
            tracing::warn!(
                "kb comment {} has an anchor this client cannot read; no quote shown",
                root.id
            );
        }
    });
    let resolved = root.resolved_at.is_some();
    let root_id = root.id;
    let reply_count = root.replies.len();
    // A resolved comment with no `resolved_by_name` is logged through the
    // shared helper (no id on the wire) so the "someone" substitution is
    // findable.
    // SPEC-12.20.5: logged "someone" placeholder for a missing resolver name.
    let (resolver, resolver_title) = match root
        .resolved_by_name
        .clone()
        .filter(|n| !n.trim().is_empty())
    {
        Some(name) => (name, None),
        None => {
            let shown = "someone".to_string();
            let title =
                crate::utils::unresolved("kb_activity.comment_resolver", "user", None, &shown);
            (shown, Some(title))
        }
    };
    // SPEC-12.6.3, SPEC-12.4.1: busy and can_mutate guard on resolve/unresolve.
    let set_resolved = use_callback(move |resolve: bool| {
        if busy() || !can_mutate {
            return;
        }
        busy.set(true);
        spawn(async move {
            #[cfg(feature = "app")]
            {
                // SPEC-12.7.2: resolve/unresolve endpoints; failure text per SPEC-12.5.6.
                let verb = if resolve { "resolve" } else { "unresolve" };
                let path = format!("/kb/comments/{root_id}/{verb}");
                match crate::hooks::fetch::api::post_authed_typed::<KbComment, _>(
                    &path,
                    &serde_json::json!({}),
                )
                .await
                {
                    Ok(_) => on_changed.call(()),
                    Err(e) => {
                        on_error.call(format!("Could not {verb} the thread: {}", e.user_message()))
                    }
                }
            }
            #[cfg(not(feature = "app"))]
            let _ = resolve;
            busy.set(false);
        });
    });

    // An anchored root quotes its passage; an orphan says the passage is
    // gone and keeps the quote, which is what it has left.
    // SPEC-12.20.6: anchored root quotes its passage.
    let quote = root
        .anchor
        .as_ref()
        .and_then(crate::utils::anchor::Anchor::from_json)
        .map(|a| a.exact);
    let root_for_jump = root.id.to_string();
    let frame = if focused {
        "rounded-md border border-accent p-3 ring-2 ring-accent"
    } else {
        "rounded-md border border-line p-3"
    };
    rsx! {
        div { class: "{frame}",
            if let Some(quote) = quote.as_ref() {
                div { class: "mb-2 flex items-start justify-between gap-2",
                    blockquote { class: "min-w-0 border-l-2 border-amber-400 pl-2 text-sm italic text-muted truncate", "\u{201c}{quote}\u{201d}" }
                    if orphaned {
                        span { class: "shrink-0 rounded-full bg-surface-2 px-2 py-0.5 text-xs text-muted", title: "The text this comment was attached to is no longer in the article",
                            "Refers to text that is no longer in the article"
                        }
                    } else if !resolved {
                        Button {
                            variant: ButtonVariant::Link,
                            size: ButtonSize::Small,
                            onclick: move |_| crate::platform::anchor_dom::focus_mark(crate::pages::knowledge_base::KB_ARTICLE_BODY_ID, &root_for_jump),
                            "Show in article"
                        }
                    }
                }
            }
            // SPEC-12.1.13: a resolved root folds to one line with Unresolve.
            if resolved {
                // Folded: one line, and the way back.
                div { class: "flex items-center justify-between gap-3 text-sm",
                    p { class: "text-muted truncate",
                        span { class: "font-medium text-content", "{root.author_name}" }
                        ": "
                        span { class: "line-through", "{root.body}" }
                        if let Some(ref t) = resolver_title {
                            span { class: "ml-2 text-xs text-subtle", title: "{t}", "resolved by {resolver}" }
                        } else {
                            span { class: "ml-2 text-xs text-subtle", "resolved by {resolver}" }
                        }
                        if reply_count > 0 {
                            span { class: "ml-2 text-xs text-subtle", "({reply_count} replies)" }
                        }
                    }
                    if can_write {
                        Button {
                            variant: ButtonVariant::Link,
                            size: ButtonSize::Small,
                            disabled: busy() || !can_mutate,
                            onclick: move |_| set_resolved.call(false),
                            "Unresolve"
                        }
                    }
                }
            } else {
                CommentBody {
                    comment: root.clone(),
                    article_id: article_id.clone(),
                    me,
                    is_admin,
                    can_mutate,
                    people: people.clone(),
                    on_changed,
                    on_error,
                    extra: rsx! {
                        if can_write {
                            Button {
                                variant: ButtonVariant::Link,
                                size: ButtonSize::Small,
                                disabled: !can_mutate,
                                onclick: move |_| replying.toggle(),
                                "Reply"
                            }
                            Button {
                                variant: ButtonVariant::Link,
                                size: ButtonSize::Small,
                                disabled: busy() || !can_mutate,
                                onclick: move |_| set_resolved.call(true),
                                "Resolve"
                            }
                        }
                    },
                }
                if !root.replies.is_empty() {
                    ul { class: "mt-3 ml-8 space-y-3 border-l border-line pl-4",
                        for reply in root.replies.iter() {
                            li { key: "{reply.id}",
                                CommentBody {
                                    comment: reply.clone(),
                                    article_id: article_id.clone(),
                                    me,
                                    is_admin,
                                    can_mutate,
                                    people: people.clone(),
                                    on_changed,
                                    on_error,
                                    extra: rsx! {},
                                }
                            }
                        }
                    }
                }
                if replying() {
                    div { class: "mt-3 ml-8",
                        CommentComposer {
                            article_id: article_id.clone(),
                            parent_id: Some(root_id),
                            anchor: None,
                            author_name: String::new(),
                            author_avatar: None,
                            can_mutate,
                            people: people.clone(),
                            placeholder: "Write a reply, @mention people".to_string(),
                            submit_label: "Reply".to_string(),
                            on_posted: move |_| {
                                replying.set(false);
                                on_changed.call(());
                            },
                            on_cancel: Some(EventHandler::new(move |_: ()| replying.set(false))),
                        }
                    }
                }
            }
        }
    }
}

/// One comment: disc, name, when, edited mark, the body through the shared
/// renderer, and Edit / Delete for its author or an admin. `extra` is what
/// the caller adds beside those (Reply and Resolve on a root).
#[component]
fn CommentBody(
    comment: KbComment,
    article_id: String,
    me: Option<uuid::Uuid>,
    is_admin: bool,
    can_mutate: bool,
    people: Vec<crate::utils::mentions::Mention>,
    on_changed: EventHandler<()>,
    on_error: EventHandler<String>,
    extra: Element,
) -> Element {
    let mut editing = use_signal(|| false);
    let mut draft = use_signal(String::new);
    let mut busy = use_signal(|| false);
    let mut confirming_delete = use_signal(|| false);
    let mut delete_error = use_signal(String::new);
    let id = comment.id;
    let mine = me == Some(comment.author_id);
    // ReadOnly cannot mutate even their own past comments.
    let can_write = crate::hooks::use_auth().read().can_write();
    // SPEC-12.4.5, SPEC-12.20.7: Edit/Delete only for author or admin.
    let may_change = !comment.deleted && can_write && (mine || is_admin);
    let when = fmt_relative(comment.created_at);
    let absolute = crate::utils::datetime::fmt_datetime_pref(comment.created_at);
    let body_for_edit = comment.body.clone();

    rsx! {
        ConfirmDialog {
            open: confirming_delete(),
            title: "Delete this comment?".to_string(),
            message: "The text goes; the thread keeps its place so replies still read in order.".to_string(),
            confirm_text: "Delete".to_string(),
            destructive: true,
            loading: busy(),
            error: delete_error(),
            // SPEC-12.20.8, SPEC-12.6.3: delete fires only from the confirm, guarded by busy.
            onconfirm: move |_| {
                if busy() {
                    return;
                }
                busy.set(true);
                spawn(async move {
                    #[cfg(feature = "app")]
                    {
                        match crate::hooks::fetch::api::delete_authed(&format!("/kb/comments/{id}")).await {
                            // SPEC-12.9.4: the row stays; the body becomes "Comment deleted" after refresh.
                            Ok(()) => {
                                confirming_delete.set(false);
                                on_changed.call(());
                            }
                            Err(e) => delete_error.set(format!("Could not delete the comment: {e}")),
                        }
                    }
                    busy.set(false);
                });
            },
            oncancel: move |_| confirming_delete.set(false),
        }
        div { class: "flex gap-3",
            Avatar { name: comment.author_name.clone(), url: comment.author_avatar_url.clone() }
            div { class: "min-w-0 flex-1",
                div { class: "flex items-center gap-2 text-sm",
                    span { class: "font-medium text-content", "{comment.author_name}" }
                    time {
                        class: "text-subtle",
                        title: "{absolute}",
                        datetime: "{comment.created_at.to_rfc3339()}",
                        "{when}"
                    }
                    if comment.edited_at.is_some() && !comment.deleted {
                        span { class: "text-xs text-subtle", "(edited)" }
                    }
                }
                if comment.deleted {
                    // SPEC-12.9.4, SPEC-12.1.13: deleted placeholder keeps the thread position.
                    p { class: "mt-1 text-sm italic text-subtle", "Comment deleted" }
                } else if editing() {
                    div { class: "mt-2 space-y-2",
                        crate::components::MarkdownEditor {
                            name: "kb_comment_edit".to_string(),
                            label: "Edit comment".to_string(),
                            label_hidden: true,
                            rows: 4,
                            value: draft(),
                            people: people.clone(),
                            oninput: move |next: String| draft.set(next),
                        }
                        div { class: "flex gap-2",
                            Button {
                                variant: ButtonVariant::Primary,
                                size: ButtonSize::Small,
                                loading: busy(),
                                disabled: busy() || draft().trim().is_empty() || !can_mutate,
                                onclick: move |_| {
                                    busy.set(true);
                                    let body = draft().trim().to_string();
                                    spawn(async move {
                                        #[cfg(feature = "app")]
                                        {
                                            // SPEC-12.20.9: PUT the trimmed draft; failure keeps the editor open.
                                            let path = format!("/kb/comments/{id}");
                                            match crate::hooks::fetch::api::put_authed::<KbComment, _>(&path, &UpdateKbCommentRequest { body }).await {
                                                Ok(_) => {
                                                    editing.set(false);
                                                    on_changed.call(());
                                                }
                                                Err(e) => on_error.call(format!("Could not save the comment: {e}")),
                                            }
                                        }
                                        #[cfg(not(feature = "app"))]
                                        let _ = body;
                                        busy.set(false);
                                    });
                                },
                                "Save"
                            }
                            Button {
                                variant: ButtonVariant::Secondary,
                                size: ButtonSize::Small,
                                onclick: move |_| editing.set(false),
                                "Cancel"
                            }
                        }
                    }
                } else {
                    // SPEC-12.20.7: shared Markdown renderer, no second render path.
                    // The same renderer and sanitizer as the article.
                    // `people` is the directory `ArticleActivity` already
                    // fetched once for the whole page, handed down instead
                    // of this comment's `Markdown` fetching its own copy.
                    div { class: "mt-1 text-sm",
                        crate::components::Markdown { content: comment.body.clone(), people: Some(people.clone()) }
                    }
                }
                if !comment.deleted && !editing() {
                    div { class: "mt-1 flex items-center gap-1",
                        {extra}
                        if may_change {
                            Button {
                                variant: ButtonVariant::Link,
                                size: ButtonSize::Small,
                                disabled: !can_mutate,
                                onclick: move |_| {
                                    draft.set(body_for_edit.clone());
                                    editing.set(true);
                                },
                                "Edit"
                            }
                            // The button only opens the dialog; the
                            // DELETE fires from its onconfirm.
                            Button {
                                variant: ButtonVariant::Link,
                                size: ButtonSize::Small,
                                class: "text-red-600 dark:text-red-400".to_string(),
                                disabled: !can_mutate,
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
        }
    }
}

/// The editor plus a send button; a root composer shows the author's disc,
/// a reply composer sits inside the thread and can be cancelled.
#[component]
// SPEC-12.20.10, SPEC-12.4.1: composer submit rules and guards.
pub(crate) fn CommentComposer(
    article_id: String,
    parent_id: Option<uuid::Uuid>,
    /// The passage a root is about.
    anchor: Option<serde_json::Value>,
    author_name: String,
    author_avatar: Option<String>,
    can_mutate: bool,
    people: Vec<crate::utils::mentions::Mention>,
    placeholder: String,
    submit_label: String,
    on_posted: EventHandler<()>,
    on_cancel: Option<EventHandler<()>>,
) -> Element {
    let mut text = use_signal(String::new);
    let mut busy = use_signal(|| false);
    let mut error = use_signal(String::new);
    let submit = use_callback(move |_: ()| {
        let body = text().trim().to_string();
        if body.is_empty() || busy() || !can_mutate {
            return;
        }
        busy.set(true);
        error.set(String::new());
        let id = article_id.clone();
        let anchor = anchor.clone();
        spawn(async move {
            #[cfg(feature = "app")]
            {
                // SPEC-12.7.2, SPEC-12.20.10: create comment or reply, with optional anchor.
                let path = format!("/kb/articles/{id}/comments");
                let req = CreateKbCommentRequest {
                    body,
                    parent_id,
                    anchor: anchor.clone(),
                };
                match crate::hooks::fetch::api::post_authed_typed::<KbComment, _>(&path, &req).await
                {
                    Ok(_) => {
                        text.set(String::new());
                        on_posted.call(());
                    }
                    Err(e) => error.set(format!("Could not post: {}", e.user_message())),
                }
            }
            #[cfg(not(feature = "app"))]
            let _ = (&id, &body, parent_id, &anchor);
            busy.set(false);
        });
    });
    let show_avatar = !author_name.is_empty();
    rsx! {
        div { class: "flex gap-3",
            if show_avatar {
                Avatar { name: author_name.clone(), url: author_avatar.clone() }
            }
            div {
                class: "min-w-0 flex-1 space-y-2",
                // SPEC-12.20.10: Ctrl/Cmd+Enter submits like the button.
                // Ctrl/Cmd+Enter sends; the keydown bubbles up from the
                // editor's textarea.
                onkeydown: move |e: KeyboardEvent| {
                    if e.key() == Key::Named(NamedKey::Enter) && (e.modifiers().ctrl() || e.modifiers().meta()) {
                        e.prevent_default();
                        submit.call(());
                    }
                },
                if !error().is_empty() {
                    p { class: "text-sm text-red-600 dark:text-red-400", "{error}" }
                }
                crate::components::MarkdownEditor {
                    name: "kb_comment".to_string(),
                    label: "Comment".to_string(),
                    label_hidden: true,
                    placeholder: placeholder.clone(),
                    rows: 3,
                    disabled: !can_mutate,
                    value: text(),
                    people: people.clone(),
                    oninput: move |next: String| text.set(next),
                }
                div { class: "flex items-center gap-2",
                    Button {
                        variant: ButtonVariant::Primary,
                        size: ButtonSize::Small,
                        loading: busy(),
                        disabled: busy() || text().trim().is_empty() || !can_mutate,
                        title: (!can_mutate).then(|| "Can't comment while the server is unreachable".to_string()),
                        onclick: move |_| submit.call(()),
                        "{submit_label}"
                    }
                    if let Some(cancel) = on_cancel {
                        Button {
                            variant: ButtonVariant::Secondary,
                            size: ButtonSize::Small,
                            onclick: move |_| cancel.call(()),
                            "Cancel"
                        }
                    }
                    span { class: "text-xs text-subtle", "Ctrl+Enter to send" }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{TimeZone, Timelike};

    fn at(h: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 9, 8, h, 0, 0).unwrap()
    }

    fn comment(h: u32, resolved: bool) -> KbComment {
        KbComment {
            id: uuid::Uuid::new_v4(),
            article_id: uuid::Uuid::new_v4(),
            parent_id: None,
            author_id: uuid::Uuid::new_v4(),
            author_name: "Ada".into(),
            author_avatar_url: None,
            body: "hi".into(),
            anchor: None,
            anchor_version: None,
            created_at: at(h),
            edited_at: None,
            resolved_at: resolved.then(|| at(h + 1)),
            resolved_by_name: resolved.then(|| "Grace".to_string()),
            deleted: false,
            replies: Vec::new(),
        }
    }

    fn version(n: i32, h: u32) -> KbArticleVersion {
        KbArticleVersion {
            id: uuid::Uuid::new_v4(),
            article_id: uuid::Uuid::new_v4(),
            version_number: n,
            title: "t".into(),
            content: format!("body {n}"),
            edited_by_name: Some("Ada".into()),
            change_note: None,
            change_kind: if n == 1 {
                "create".into()
            } else {
                "edit".into()
            },
            restored_from_version: None,
            created_at: Some(at(h)),
        }
    }

    /// Oldest first across both kinds, each version paired with the one
    /// before it, resolved threads folded away unless asked for.
    #[test]
    fn the_stream_merges_by_time_and_pairs_each_version_with_its_predecessor() {
        let comments = vec![comment(10, false), comment(13, true)];
        let versions = vec![version(2, 12), version(1, 9)];
        let all = build_stream(&comments, &versions, Tab::All, true, None);
        let order: Vec<u32> = all.iter().map(|e| e.at().hour()).collect();
        assert_eq!(order, [9, 10, 12, 13]);
        match &all[2] {
            Entry::Version { version, previous } => {
                assert_eq!(version.version_number, 2);
                assert_eq!(previous.as_ref().map(|p| p.version_number), Some(1));
            }
            other => panic!("expected v2: {other:?}"),
        }
        match &all[0] {
            Entry::Version { previous, .. } => {
                assert!(previous.is_none(), "v1 has nothing before it")
            }
            other => panic!("expected v1: {other:?}"),
        }
        let hidden = build_stream(&comments, &versions, Tab::All, false, None);
        assert_eq!(hidden.len(), 3, "the resolved thread is folded away");
        assert!(
            build_stream(&comments, &versions, Tab::Comments, true, None)
                .iter()
                .all(|e| matches!(e, Entry::Thread(_)))
        );
        assert!(build_stream(&comments, &versions, Tab::History, true, None)
            .iter()
            .all(|e| matches!(e, Entry::Version { .. })));
    }

    /// Open-thread brings a specific thread forward regardless of tab or
    /// resolved filter: tapping it on an unresolved Comments pane has to
    /// still work from History and from an All view with resolved-off.
    #[test]
    fn an_open_thread_target_shows_in_every_tab() {
        let resolved = comment(13, true);
        let unresolved = comment(10, false);
        let comments = vec![unresolved.clone(), resolved.clone()];
        let versions = vec![version(1, 9)];

        // On the History tab, no focused thread means no threads at all.
        let history_none = build_stream(&comments, &versions, Tab::History, true, None);
        assert!(history_none
            .iter()
            .all(|e| matches!(e, Entry::Version { .. })));

        // Focused resolved thread shows under History even though show_resolved is off.
        let history_focused =
            build_stream(&comments, &versions, Tab::History, false, Some(resolved.id));
        assert!(history_focused
            .iter()
            .any(|e| matches!(e, Entry::Thread(c) if c.id == resolved.id)));

        // Focused unresolved thread shows under Comments with resolved-off.
        let comments_focused = build_stream(
            &comments,
            &versions,
            Tab::Comments,
            false,
            Some(resolved.id),
        );
        assert!(comments_focused
            .iter()
            .any(|e| matches!(e, Entry::Thread(c) if c.id == resolved.id)));
    }

    /// A failed history load was flattened to an empty list and read "No
    /// history to show." with no error.
    #[test]
    fn a_failed_history_load_is_not_an_empty_history() {
        assert_eq!(empty_state(Tab::History, false, true), None);
        assert_eq!(empty_state(Tab::All, false, true), None);
        assert_eq!(empty_state(Tab::All, true, false), None);
        assert_eq!(
            empty_state(Tab::Comments, false, true),
            Some("No comments yet. Start the discussion below."),
            "the history failing says nothing about the comments"
        );
        assert_eq!(
            empty_state(Tab::History, false, false),
            Some("No history to show.")
        );
        let src = include_str!("kb_activity.rs");
        let head = &src[..src.find("mod tests").expect("this module")];
        assert!(head.contains("let versions_failed = matches!(versions_snap, Some(None));"));
        assert!(head.contains("ErrorBanner { \"Could not load the history.\" }"));
    }

    /// A version with no timestamp sorts as the epoch; its id is logged
    /// so the odd ordering can be traced.
    #[test]
    fn an_undated_version_is_named() {
        let mut undated = version(3, 11);
        undated.created_at = None;
        let dated = version(2, 10);
        assert_eq!(
            undated_versions(&[dated, undated.clone()]),
            vec![undated.id]
        );
        let src = include_str!("kb_activity.rs");
        let head = &src[..src.find("mod tests").expect("this module")];
        assert!(head.contains("for id in undated_versions(versions) {"));
    }

    /// A thread with an unreadable anchor showed no quote and left no
    /// trace.
    #[test]
    fn a_thread_with_an_unreadable_anchor_is_logged() {
        let src = include_str!("kb_activity.rs");
        let head = &src[..src.find("mod tests").expect("this module")];
        let thread = &head[head.find("fn CommentThread(").expect("the thread")..];
        assert!(thread.contains("if crate::pages::kb_inline::anchor_unreadable(&root) {"));
        let mut c = comment(9, false);
        c.anchor = Some(serde_json::json!({ "type": "Nonsense" }));
        assert!(crate::pages::kb_inline::anchor_unreadable(&c));
    }

    #[test]
    fn the_tabs_wrap_and_remember_by_key() {
        assert_eq!(Tab::All.step(true), Tab::Comments);
        assert_eq!(Tab::History.step(true), Tab::All);
        assert_eq!(Tab::All.step(false), Tab::History);
        for t in Tab::ALL {
            assert_eq!(Tab::from_key(t.key()), t);
        }
        assert_eq!(Tab::from_key("garbage"), Tab::All);
    }

    /// The composer says what it is for, a body renders through the shared
    /// renderer and never a second path, the tabs are a real tablist, and
    /// the stream mounts on a staff session only.
    #[test]
    fn the_stream_uses_the_shared_renderer_and_mounts_for_staff_only() {
        let src = include_str!("kb_activity.rs");
        let head = &src[..src.find("mod tests").expect("this module")];
        assert!(head.contains("placeholder: \"Write a comment, @mention people\".to_string(),"));
        assert!(head.contains(
            "crate::components::Markdown { content: comment.body.clone(), people: Some(people.clone()) }"
        ));
        assert!(
            !head.contains("dangerous_inner_html"),
            "no second render path"
        );
        assert!(head.contains("role: \"tablist\","));
        assert!(head.contains("Key::Named(NamedKey::ArrowRight) => Some(tab().step(true)),"));
        assert!(head
            .contains("e.key() == Key::Named(NamedKey::Enter) && (e.modifiers().ctrl() || e.modifiers().meta())"));
        let page = include_str!("knowledge_base.rs");
        assert!(
            page.contains("if !is_contact {\n                                crate::pages::kb_activity::ArticleActivity {"),
            "staff only"
        );
    }
}
