//! Inline comments on the rendered article.
//!
//! A comment anchored to a passage: the reader selects text, presses
//! "Comment on selection", and the anchor is captured from the RENDERED
//! text (`utils::anchor::capture`) and sent with the comment.
//! On every render of the body, every anchored root is resolved against the
//! rendered text again (`utils::anchor::resolve`), the ranges are split at
//! every overlap (`split_overlaps`) and wrapped in `<mark>` elements after
//! sanitizing (`platform::anchor_dom`), and a marker in the left gutter says
//! how many threads sit at each passage. An anchor that no longer resolves
//! is reported to the stream as an orphan: the comment stays, labelled,
//! quoting what it was attached to. Clicking a mark, its marker, or pressing
//! Enter on a focused mark opens the threads at that passage.
//!
//! What this module owns is the orchestration; the resolver is pure and
//! tested on strings, the DOM work lives in the platform layer.
// SPEC-12.7.3: no HTTP endpoint is called here; the comment POST belongs to the composer.

use dioxus::prelude::*;

use crate::components::{Button, ButtonSize, ButtonVariant};
use crate::modules::kb::KbComment;
use crate::pages::knowledge_base::KB_ARTICLE_BODY_ID;
use crate::platform::anchor_dom::{self, MarkPosition, MarkSpec};
use crate::utils::anchor::{self, Anchor};

/// The selection hint: nothing selected inside the article.
const NO_SELECTION_HINT: &str = "Select some of the article text first, then press this.";
/// The selection hint: the article body could not be read (SPEC-12.5.7).
const NOT_READY_HINT: &str = "The article text is not ready yet. Try again in a moment.";
/// The selection hint: a selection exists but cannot be anchored, such as
/// one that is only spaces or line breaks.
const UNANCHORABLE_HINT: &str =
    "That selection cannot be attached to the article. Select a few words of the text instead.";

/// A comment that carries an anchor this client cannot read. `place` skips it,
/// so it is neither marked nor an orphan; the callers log it so a malformed
/// anchor is findable rather than silently invisible (SPEC-12.2.4).
pub fn anchor_unreadable(c: &KbComment) -> bool {
    c.anchor
        .as_ref()
        .is_some_and(|json| Anchor::from_json(json).is_none())
}

/// The live roots whose anchor cannot be read, by id.
pub fn unreadable_anchors(roots: &[KbComment]) -> Vec<uuid::Uuid> {
    roots
        .iter()
        .filter(|c| !c.deleted && c.parent_id.is_none() && anchor_unreadable(c))
        .map(|c| c.id)
        .collect()
}

/// Turn the reader's selection into an anchor, or the hint that says why it
/// could not be. A selection that exists but cannot be anchored gets its own
/// message and a log of the range, instead of the "select something" hint
/// that claimed there was no selection at all.
fn capture_selection(text: &str, range: std::ops::Range<usize>) -> Result<Anchor, &'static str> {
    Anchor::capture(text, range.clone()).ok_or_else(|| {
        tracing::warn!(
            "kb inline comment: selection {range:?} in a {} character body cannot be anchored",
            text.chars().count()
        );
        UNANCHORABLE_HINT
    })
}

/// Resolve every anchored, live root against `text`: the fragments to mark,
/// in document order, and the roots that no longer resolve.
// SPEC-12.2.4: only live root comments own anchors; unresolved anchors are orphans.
pub fn place(text: &str, roots: &[KbComment]) -> (Vec<MarkSpec>, Vec<uuid::Uuid>) {
    let mut ranges: Vec<(String, std::ops::Range<usize>)> = Vec::new();
    let mut orphans: Vec<uuid::Uuid> = Vec::new();
    for c in roots.iter().filter(|c| !c.deleted && c.parent_id.is_none()) {
        let Some(a) = c.anchor.as_ref().and_then(Anchor::from_json) else {
            continue;
        };
        match anchor::resolve(text, &a) {
            Some(r) => ranges.push((c.id.to_string(), r)),
            None => orphans.push(c.id),
        }
    }
    ranges.sort_by_key(|(_, r)| r.start);
    let specs = anchor::split_overlaps(&ranges)
        .into_iter()
        .map(|f| MarkSpec {
            start: f.range.start,
            end: f.range.end,
            ids: f.owners,
        })
        .collect();
    (specs, orphans)
}

/// The quotes of the anchored roots that resolve in the article
/// as saved (`before`) and no longer resolve in the unsaved body (`after`).
/// What the editor warns about on save. A root already orphaned before the
/// edit is not this edit's doing and is left out.
// SPEC-12.2.5: charge an edit only with anchors it breaks.
///
/// `people` is the directory the article page renders mentions with, so the
/// text compared here is the text the page's anchors were placed in.
pub fn orphaned_by_edit(
    before: &str,
    after: &str,
    roots: &[KbComment],
    people: &[crate::utils::mentions::Mention],
) -> Vec<String> {
    let before_text = crate::utils::markdown::rendered_text(before, people);
    let after_text = crate::utils::markdown::rendered_text(after, people);
    roots
        .iter()
        .filter(|c| !c.deleted && c.parent_id.is_none())
        .filter_map(|c| c.anchor.as_ref().and_then(Anchor::from_json))
        .filter(|a| {
            anchor::resolve(&before_text, a).is_some() && anchor::resolve(&after_text, a).is_none()
        })
        .map(|a| a.exact)
        .collect()
}

/// A stable fingerprint of what the placement depends on, so the effect
/// re-runs exactly when the body or an anchor changed.
// SPEC-12.6.5: hash of body plus id, deleted flag and anchor of each root.
fn placement_key(content: &str, roots: &[KbComment]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    content.hash(&mut h);
    for c in roots {
        c.id.hash(&mut h);
        c.deleted.hash(&mut h);
        c.anchor.as_ref().map(|a| a.to_string()).hash(&mut h);
    }
    h.finish()
}

#[component]
pub fn InlineComments(
    article_id: String,
    content: String,
    comments_resource: Resource<Option<Vec<KbComment>>>,
    orphans: Signal<Vec<uuid::Uuid>>,
    focus_thread: Signal<Option<uuid::Uuid>>,
    on_changed: EventHandler<()>,
) -> Element {
    let roots: Vec<KbComment> = comments_resource
        .read_unchecked()
        .clone()
        .flatten()
        .unwrap_or_default();
    let mut markers = use_signal(Vec::<MarkPosition>::new);
    let mut open_at = use_signal(|| None::<Vec<String>>);
    let mut pending = use_signal(|| None::<Anchor>);
    let mut hint = use_signal(String::new);
    let can_mutate = crate::hooks::use_can_mutate();
    // Hide "Comment on selection" and composer for ReadOnly callers.
    let can_write = crate::hooks::use_auth().read().can_write();
    let mut orphans = orphans;
    let mention_directory = crate::hooks::use_mention_directory(true);
    let people = crate::hooks::mention_people(&mention_directory);

    // Re-place on every change of the body or of the anchors: read the
    // rendered text, unwrap yesterday's marks, resolve, wrap, measure.
    #[cfg(feature = "app")]
    {
        let key = placement_key(&content, &roots);
        let roots_for_effect = roots.clone();
        use_effect(use_reactive!(|key| {
            let _ = key;
            let roots = roots_for_effect.clone();
            spawn(async move {
                // SPEC-12.5.7: no body in the DOM yet means nothing to mark.
                let Some(text) = anchor_dom::text_of(KB_ARTICLE_BODY_ID).await else {
                    return;
                };
                // SPEC-12.6.5: clear, place, apply, then measure, in that order.
                anchor_dom::clear_highlights(KB_ARTICLE_BODY_ID);
                // Once per change of body or anchors, not per placement pass:
                // the editor preview runs `place` on a timer.
                for id in unreadable_anchors(&roots) {
                    tracing::warn!(
                        "kb inline comment {id} has an anchor this client cannot read; not marked"
                    );
                }
                let (specs, orphan_ids) = place(&text, &roots);
                anchor_dom::apply_highlights(KB_ARTICLE_BODY_ID, &specs);
                // SPEC-12.21.3: publish orphan ids to the stream.
                orphans.set(orphan_ids);
                markers.set(anchor_dom::mark_positions(KB_ARTICLE_BODY_ID).await);
            });
        }));
        let on_open = EventHandler::new(move |ids: Vec<String>| open_at.set(Some(ids)));
        // SPEC-12.1.14: mark activation opens the passage dialog.
        use_effect(move || anchor_dom::watch_mark_activation(KB_ARTICLE_BODY_ID, on_open));
    }

    let open_ids: Vec<KbComment> = open_at()
        .map(|ids| {
            roots
                .iter()
                .filter(|c| ids.iter().any(|id| *id == c.id.to_string()))
                .cloned()
                .collect()
        })
        .unwrap_or_default();

    rsx! {
        // The gutter: one marker per passage, at the mark's own height.
        // SPEC-12.1.14, SPEC-12.21.1: one gutter marker per passage.
        div { class: "pointer-events-none absolute left-0 top-0 h-full w-7", "aria-label": "Inline comment markers",
            for m in markers.read().iter().cloned() {
                {
                    let n = m.ids.len();
                    let label = if n == 1 { "1 inline comment".to_string() } else { format!("{n} inline comments") };
                    let ids = m.ids.clone();
                    rsx! {
                        button {
                            key: "{m.ids.join(\",\")}",
                            r#type: "button",
                            class: "pointer-events-auto absolute left-0 flex h-5 min-w-5 items-center justify-center rounded-full bg-amber-300 px-1 text-[10px] font-semibold text-amber-950 ring-2 ring-surface hover:bg-amber-400 focus:outline-none focus:ring-accent dark:bg-amber-500 dark:text-amber-950",
                            style: "top: {m.top}px",
                            title: "{label}",
                            "aria-label": "{label}",
                            onclick: move |_| open_at.set(Some(ids.clone())),
                            "{n}"
                        }
                    }
                }
            }
        }

        div { class: "mt-4 space-y-3",
            // Select-to-comment. `mousedown` is prevented so the click does
            // not collapse the selection it is about to capture.
            div { class: "flex items-center gap-3",
                // The wrapper takes the mousedown: the default action of a
                // mousedown on a button collapses the selection, and it is
                // decided after the event has bubbled here.
                // SPEC-12.4.6: keep the selection alive until it is captured.
                if can_write {
                span { onmousedown: move |e: MouseEvent| e.prevent_default(),
                Button {
                    variant: ButtonVariant::Secondary,
                    size: ButtonSize::Small,
                    // SPEC-12.1.15, SPEC-12.4.1: disabled with a reason while the server is unreachable.
                    disabled: !can_mutate,
                    title: (!can_mutate).then(|| "Can't comment while the server is unreachable".to_string()),
                    onclick: move |_| {
                        spawn(async move {
                            let Some(range) = anchor_dom::selection_in(KB_ARTICLE_BODY_ID).await else {
                                // SPEC-12.1.15: no live selection.
                                hint.set(NO_SELECTION_HINT.to_string());
                                return;
                            };
                            // SPEC-12.5.7: after a click the reader expects an
                            // answer, so an unreadable body says so.
                            let Some(text) = anchor_dom::text_of(KB_ARTICLE_BODY_ID).await else {
                                tracing::warn!("kb inline comment: the article body could not be read after a selection");
                                hint.set(NOT_READY_HINT.to_string());
                                return;
                            };
                            // SPEC-12.21.4: captured selection opens the composer and clears hint and selection.
                            match capture_selection(&text, range) {
                                Ok(a) => {
                                    hint.set(String::new());
                                    pending.set(Some(a));
                                    anchor_dom::clear_selection();
                                }
                                Err(why) => hint.set(why.to_string()),
                            }
                        });
                    },
                    "Comment on selection"
                }
                }
                }
                if !hint().is_empty() {
                    span { class: "text-xs text-muted", "{hint}" }
                }
            }

            // The threads at the activated passage.
            // SPEC-12.1.14, SPEC-12.21.2: dialog listing the threads at the passage.
            if let Some(ids) = open_at() {
                PassageThreadsPanel {
                    ids: ids.clone(),
                    open_ids: open_ids.clone(),
                    onclose: move |_| open_at.set(None),
                    onopen_thread: move |id: uuid::Uuid| {
                        // SPEC-12.21.2: Open thread focuses the stream row.
                        focus_thread.set(Some(id));
                        open_at.set(None);
                        crate::platform::dom::scroll_into_view(&format!("kb-comment-{id}"), true);
                    },
                }
            }

            // The composer for a captured passage.
            // SPEC-12.1.15, SPEC-12.21.4: composer for the captured passage.
            if let Some(a) = pending().filter(|_| can_write) {
                div { class: "rounded-md border border-accent/40 bg-surface-2 p-3",
                    p { class: "text-xs text-muted", "Commenting on:" }
                    blockquote { class: "mt-1 border-l-2 border-amber-400 pl-2 text-sm italic text-content", "\u{201c}{a.exact}\u{201d}" }
                    div { class: "mt-3",
                        crate::pages::kb_activity::CommentComposer {
                            article_id: article_id.clone(),
                            parent_id: None,
                            anchor: Some(a.to_json()),
                            author_name: String::new(),
                            author_avatar: None,
                            can_mutate,
                            people: people.clone(),
                            placeholder: "Comment on this passage, @mention people".to_string(),
                            submit_label: "Comment".to_string(),
                            on_posted: move |_| {
                                pending.set(None);
                                on_changed.call(());
                            },
                            // SPEC-12.9.5: cancel clears only local state.
                            on_cancel: Some(EventHandler::new(move |_: ()| pending.set(None))),
                        }
                    }
                }
            }
        }
    }
}

/// Props for [`PassageThreadsPanel`].
#[derive(Props, Clone, PartialEq)]
struct PassageThreadsPanelProps {
    /// The ids the activated mark carried, including any that no longer
    /// resolve to a live comment (reported in `open_ids`'s absence).
    ids: Vec<String>,
    /// The live comments among `ids`, in display order.
    open_ids: Vec<KbComment>,
    /// Escape, or the panel's own "Close" button.
    onclose: EventHandler<()>,
    /// A thread's "Open thread" button.
    onopen_thread: EventHandler<uuid::Uuid>,
}

/// The threads listed at an activated passage: a focus-trapped
/// `role="dialog"` that takes focus on mount and restores it to whatever
/// activated the passage on unmount, the same contract [`SideDialog`]
/// gives the asset drawer. Rendered only while a passage is activated (the
/// `if let` at the call site), so mount and unmount line up with open and
/// close.
///
/// [`SideDialog`]: crate::components::SideDialog
#[component]
fn PassageThreadsPanel(props: PassageThreadsPanelProps) -> Element {
    let trigger = use_hook(crate::platform::dom::capture_focus);
    use_drop(move || trigger.restore());

    let panel_id = use_hook(|| {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(0);
        format!(
            "kb-inline-threads-panel-{}",
            NEXT.fetch_add(1, Ordering::Relaxed)
        )
    });

    let onclose = props.onclose;
    let onopen_thread = props.onopen_thread;
    let ids = props.ids;
    let open_ids = props.open_ids;

    rsx! {
        div {
            id: "{panel_id}",
            class: "rounded-md border border-line bg-surface p-3 shadow-sm",
            tabindex: "-1",
            role: "dialog",
            aria_modal: "true",
            "aria-label": "Comments on this passage",
            onmounted: {
                let panel_id = panel_id.clone();
                move |e: MountedEvent| {
                    let panel_id = panel_id.clone();
                    spawn(async move {
                        // A dialog that did not take focus also does not
                        // get the Escape key, so say so.
                        if let Err(err) = e.set_focus(true).await {
                            tracing::warn!("passage threads panel could not take focus: {err:?}");
                        }
                        // Keep Tab inside the panel once it has focus.
                        crate::platform::dom::trap_focus(&panel_id);
                    });
                }
            },
            onkeydown: move |e: KeyboardEvent| {
                if e.key() == Key::Named(NamedKey::Escape) {
                    // Mirrors SideDialog: stop the innermost dialog's Esc
                    // from also closing a dialog it happens to be nested in.
                    e.stop_propagation();
                    onclose.call(());
                }
            },

            div { class: "flex items-center justify-between",
                p { class: "text-sm font-medium text-content",
                    if open_ids.len() == 1 { "Comment on this passage" } else { "Comments on this passage" }
                }
                Button { variant: ButtonVariant::Ghost, size: ButtonSize::Small, onclick: move |_| onclose.call(()), "Close" }
            }
            if open_ids.is_empty() {
                // SPEC-12.5.7: stale ids render a message, not an empty list.
                p { class: "mt-1 text-xs text-subtle", "These comments are no longer in the list ({ids.len()})." }
            }
            ul { class: "mt-2 divide-y divide-line",
                for c in open_ids.iter() {
                    {
                        // SPEC-12.1.14: body excerpt capped at 120 characters.
                        let excerpt: String = c.body.chars().take(120).collect();
                        let id = c.id;
                        rsx! {
                            li { key: "{c.id}", class: "flex items-start justify-between gap-3 py-2 text-sm",
                                div { class: "min-w-0",
                                    span { class: "font-medium text-content", "{c.author_name}" }
                                    p { class: "truncate text-muted", "{excerpt}" }
                                }
                                Button {
                                    variant: ButtonVariant::Link,
                                    size: ButtonSize::Small,
                                    onclick: move |_| onopen_thread.call(id),
                                    "Open thread"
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
mod tests {
    use super::*;

    fn root(exact: &str, prefix: &str, suffix: &str, deleted: bool) -> KbComment {
        KbComment {
            id: uuid::Uuid::new_v4(),
            article_id: uuid::Uuid::new_v4(),
            parent_id: None,
            author_id: uuid::Uuid::new_v4(),
            author_name: "Ada".into(),
            author_avatar_url: None,
            body: "hi".into(),
            anchor: Some(serde_json::json!({
                "type": "TextQuoteSelector", "exact": exact, "prefix": prefix, "suffix": suffix
            })),
            anchor_version: Some(1),
            created_at: chrono::Utc::now(),
            edited_at: None,
            resolved_at: None,
            resolved_by_name: None,
            deleted,
            replies: Vec::new(),
        }
    }

    /// Two anchors that overlap become three fragments, the middle one owned
    /// by both; a quote that is gone is an orphan; a deleted comment is
    /// neither marked nor reported.
    #[test]
    fn placement_marks_overlaps_and_reports_orphans() {
        let text = "Restart the router before you call the customer back.";
        let a = root("Restart the router", "", "before", false);
        let b = root("router before you call", "the", "the", false);
        let gone = root("Escalate to the vendor", "", "", false);
        let deleted = root("call the customer", "", "", true);
        let (specs, orphans) = place(text, &[a.clone(), b.clone(), gone.clone(), deleted.clone()]);
        let owners: Vec<Vec<String>> = specs.iter().map(|s| s.ids.clone()).collect();
        assert_eq!(
            owners,
            vec![
                vec![a.id.to_string()],
                vec![a.id.to_string(), b.id.to_string()],
                vec![b.id.to_string()],
            ],
            "{specs:?}"
        );
        assert_eq!(specs[0].start, 0);
        assert_eq!(specs[2].end, text.find("call").unwrap() + "call".len());
        assert_eq!(orphans, vec![gone.id]);
    }

    /// An edit that removes an anchored sentence orphans that anchor and no
    /// other; an anchor that was already an orphan is not this edit's doing.
    #[test]
    fn an_edit_is_charged_only_with_the_anchors_it_breaks() {
        let before = "# Steps

Restart the router. Then call the customer back.
";
        let kept = root("call the customer", "", "", false);
        let broken = root("Restart the router", "", "", false);
        let already = root("Escalate to the vendor", "", "", false);
        let after = "# Steps

Then call the customer back.
";
        assert_eq!(
            orphaned_by_edit(before, after, &[kept, broken, already], &[]),
            vec!["Restart the router".to_string()]
        );
        assert!(orphaned_by_edit(
            before,
            before,
            &[root("Restart the router", "", "", false)],
            &[]
        )
        .is_empty());
    }

    /// An anchor that does not parse is skipped by `place`, so
    /// nothing marked it and nothing called it an orphan. It is now named.
    #[test]
    fn an_unreadable_anchor_is_named_rather_than_silently_skipped() {
        let mut broken = root("x", "", "", false);
        broken.anchor = Some(serde_json::json!({ "type": "Nonsense" }));
        let fine = root("Restart", "", "", false);
        let mut unanchored = root("y", "", "", false);
        unanchored.anchor = None;
        let mut deleted = broken.clone();
        deleted.id = uuid::Uuid::new_v4();
        deleted.deleted = true;
        let all = [broken.clone(), fine.clone(), unanchored.clone(), deleted];
        assert!(anchor_unreadable(&broken));
        assert!(!anchor_unreadable(&fine) && !anchor_unreadable(&unanchored));
        assert_eq!(unreadable_anchors(&all), vec![broken.id], "live roots only");
        let (specs, orphans) = place("Restart the router", &all);
        assert_eq!(specs.len(), 1);
        assert!(orphans.is_empty(), "still not an orphan: it never resolved");
        let src = include_str!("kb_inline.rs");
        let head = &src[..src.find("mod tests").expect("this module")];
        assert!(head.contains("for id in unreadable_anchors(&roots) {"));
    }

    /// A selection that exists but cannot be anchored is not told
    /// to "select some text first".
    #[test]
    fn a_selection_that_cannot_be_anchored_says_why() {
        let text = "Restart   the router";
        assert!(capture_selection(text, 0..7).is_ok());
        assert_eq!(
            capture_selection(text, 7..10).unwrap_err(),
            UNANCHORABLE_HINT,
            "spaces only"
        );
        assert_eq!(
            capture_selection(text, 5..99).unwrap_err(),
            UNANCHORABLE_HINT,
            "past the end"
        );
        assert_ne!(UNANCHORABLE_HINT, NO_SELECTION_HINT);
    }

    /// The click on "Comment on selection" always answers, even
    /// when the body cannot be read.
    #[test]
    fn an_unreadable_body_after_a_click_shows_a_hint() {
        let src = include_str!("kb_inline.rs");
        let head = &src[..src.find("mod tests").expect("this module")];
        let click = &head[head
            .find("anchor_dom::selection_in(KB_ARTICLE_BODY_ID)")
            .expect("the click")..];
        let miss = &click[click
            .find("anchor_dom::text_of(KB_ARTICLE_BODY_ID).await else {")
            .expect("the read")..];
        let miss = &miss[..miss.find("return;").expect("the early return")];
        assert!(
            miss.contains("hint.set(NOT_READY_HINT.to_string());"),
            "{miss}"
        );
        assert!(miss.contains("tracing::warn!"));
        assert!(click.contains("match capture_selection(&text, range)"));
    }

    #[test]
    fn the_placement_key_moves_with_the_body_or_an_anchor_and_not_with_a_body_edit_of_a_comment() {
        let a = root("x", "", "", false);
        let k1 = placement_key("body", std::slice::from_ref(&a));
        assert_eq!(k1, placement_key("body", std::slice::from_ref(&a)));
        assert_ne!(k1, placement_key("body changed", std::slice::from_ref(&a)));
        let mut b = a.clone();
        b.body = "a different comment text".into();
        assert_eq!(
            k1,
            placement_key("body", &[b]),
            "the comment's text is not a placement input"
        );
        let mut c = a.clone();
        c.deleted = true;
        assert_ne!(k1, placement_key("body", &[c]));
    }
}

/// [`PassageThreadsPanel`] carries the same accessibility contract as
/// [`SideDialog`](crate::components::SideDialog): a labelled, modal
/// `role="dialog"`, a Tab trap, and focus handed to the panel on mount and
/// back to the trigger on unmount.
#[cfg(test)]
mod passage_threads_panel_tests {
    use super::*;

    fn render(app: fn() -> Element) -> String {
        let mut dom = VirtualDom::new(app);
        dom.rebuild_in_place();
        dioxus_ssr::render(&dom)
    }

    fn comment(body: &str) -> KbComment {
        KbComment {
            id: uuid::Uuid::new_v4(),
            article_id: uuid::Uuid::new_v4(),
            parent_id: None,
            author_id: uuid::Uuid::new_v4(),
            author_name: "Ada".into(),
            author_avatar_url: None,
            body: body.into(),
            anchor: None,
            anchor_version: None,
            created_at: chrono::Utc::now(),
            edited_at: None,
            resolved_at: None,
            resolved_by_name: None,
            deleted: false,
            replies: Vec::new(),
        }
    }

    #[component]
    fn WithOneThread() -> Element {
        let c = comment("BODY-MARKER");
        rsx! {
            PassageThreadsPanel {
                ids: vec![c.id.to_string()],
                open_ids: vec![c],
                onclose: move |_| {},
                onopen_thread: move |_: uuid::Uuid| {},
            }
        }
    }

    #[test]
    fn panel_is_a_labelled_modal_dialog_with_its_threads() {
        let html = render(WithOneThread);
        assert!(html.contains(r#"role="dialog""#), "got: {html}");
        assert!(html.contains(r#"aria-modal="true""#), "got: {html}");
        assert!(
            html.contains(r#"aria-label="Comments on this passage""#),
            "got: {html}"
        );
        assert!(html.contains("BODY-MARKER"), "got: {html}");
    }

    #[test]
    fn mount_takes_focus_installs_the_tab_trap_and_escape_closes() {
        let src = include_str!("kb_inline.rs");
        let component = src
            .split_once("fn PassageThreadsPanel(")
            .expect("PassageThreadsPanel exists")
            .1
            .split_once("#[cfg(test)]")
            .map_or_else(|| src, |(before, _)| before);
        assert!(
            component.contains("e.set_focus(true).await"),
            "the panel must take focus on mount"
        );
        assert!(
            component.contains("crate::platform::dom::trap_focus(&panel_id)"),
            "Tab must be trapped inside the panel once it has focus"
        );
        assert!(
            component.contains("Key::Named(NamedKey::Escape)")
                && component.contains("onclose.call(())"),
            "Escape must close the panel"
        );
    }
}
