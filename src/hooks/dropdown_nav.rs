//! The one keyboard contract every typeahead dropdown follows.
//!
//! The app's five comboboxes (`CompanyPicker`, `ContactPicker`,
//! `AssetPicker`, `SuggestInput`, `GlobalSearch`) used to open only from
//! `oninput` and handle no keys at all, so a dropdown could not be opened by
//! focusing the field, arrowed through, or committed with Tab. Rather than
//! five copies of the same state machine (which is how `GlobalSearch` ended
//! up with Escape and nobody else did), they share [`use_dropdown_nav`].
//!
//! The contract, documented in `docs/form-conventions.md`:
//! focus or click opens, Up/Down move the highlight (clamped, never
//! wrapping), Enter takes the highlighted row, Tab takes the highlighted row
//! (or the first one) and moves to the next field, Escape closes without
//! committing.
//!
//! A picker that has to end up holding a record (company, contact,
//! asset, product) opts into [`DropdownNav::enter_takes_first_match`], so
//! Enter takes the first row when nothing is highlighted rather than falling
//! through to the form. A free-text field with optional suggestions
//! ([`SuggestInput`]) does not: there, Enter would overwrite what was typed
//! with a suggestion the user never chose.
//!
//! [`SuggestInput`]: crate::components::SuggestInput
//!
//! Handlers go on the field's wrapper `div`, never on the shared [`Input`]:
//! keydown bubbles up from the focused input, and a handler was already moved
//! off `Input` because handlers there interfered with inline-error
//! rendering on the ticket-create form.
//!
//! [`Input`]: crate::components::Input

use std::sync::atomic::{AtomicUsize, Ordering};

use dioxus::prelude::*;

/// What a key press means for a dropdown in a given state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NavAction {
    /// Not ours: leave the key to the browser.
    Ignore,
    /// Open the list (if closed) and highlight this row. `None` when there
    /// are no rows to highlight.
    Open(Option<usize>),
    /// Take this row. `prevent_default` is false for Tab, whose default
    /// (focus moves on) is exactly what should happen after committing.
    /// `trigger` lets a caller distinguish the key or gesture that fired
    /// the commit (Enter, Tab, Arrow+Enter, pointer click).
    Commit {
        index: usize,
        prevent_default: bool,
        trigger: NavTrigger,
    },
    /// Close without committing, leaving the typed text alone.
    Close,
}

/// Which gesture produced a commit. Call sites that treat Enter and Tab
/// differently (an inline create row that fires on Enter but refuses Tab,
/// a submit that only trips on Enter) read it to decide.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NavTrigger {
    /// Pointer click on a row.
    Click,
    /// Enter on the highlighted row (or the first match in a record picker).
    Enter,
    /// Tab on the highlighted row (only when the picker opts into
    /// `tab_takes_first_match`, or a row is already highlighted).
    Tab,
    /// Shift+Tab. Never produces a commit today, present for symmetry.
    ShiftTab,
    /// Arrow-driven commit (reserved; the current hook arrows to highlight,
    /// it does not auto-commit).
    ArrowCommit,
}

/// Move the highlight one row, clamped at both ends rather than wrapping, so
/// holding Down parks on the last row instead of hiding it by jumping back to
/// the first. An out-of-range `active` (the row set shrank under it) clamps in
/// before it moves.
pub fn step_index(active: Option<usize>, len: usize, forward: bool) -> Option<usize> {
    // SPEC-4.16.1: clamped, never wrapping; empty list has no highlight.
    if len == 0 {
        return None;
    }
    Some(match active {
        // Nothing highlighted yet: both directions land on the first row.
        None => 0,
        Some(i) => {
            let i = i.min(len - 1);
            if forward {
                (i + 1).min(len - 1)
            } else {
                i.saturating_sub(1)
            }
        }
    })
}

/// The row Tab takes: the highlighted one, or the first row when nothing is
/// highlighted. `None` when the list has nothing to take.
pub fn commit_index(active: Option<usize>, len: usize) -> Option<usize> {
    // SPEC-4.16.2: stale highlight falls back to row 0.
    if len == 0 {
        return None;
    }
    Some(active.filter(|i| *i < len).unwrap_or(0))
}

/// The navigable row set of a picker whose result rows are followed by an
/// optional inline "+ Create" action. Owned here because the create action's
/// index is what makes the no-match path work: with nothing matching the typed
/// text, the create action is row 0 and Enter therefore starts a new record.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NavRows {
    /// Every navigable row, the create action included.
    pub len: usize,
    /// Index of the trailing create action, when the picker offers one.
    pub create_index: Option<usize>,
}

impl NavRows {
    // SPEC-4.16.3: the create action is the trailing row.
    pub fn new(results: usize, has_create: bool) -> Self {
        Self {
            len: results + usize::from(has_create),
            create_index: has_create.then_some(results),
        }
    }
}

/// Fold a name down to what makes two spellings of it the same contact or
/// company: trim, lowercase, and drop whitespace and the punctuation marks
/// a duplicate is most likely to vary on (space, hyphen, underscore, dot),
/// so `"Smith Jones"`, `"smith-jones"`, `"Smith_Jones"` and `"Smith.Jones"`
/// all fold to the same key. The apostrophe is not in the drop set, so a
/// name like `"O'Hara"` only matches another spelling that keeps it too.
fn normalise(s: &str) -> String {
    s.trim()
        .to_lowercase()
        .chars()
        .filter(|c| !matches!(c, ' ' | '-' | '_' | '.'))
        .collect()
}

/// Find a row whose name, folded through [`normalise`], matches `query`
/// exactly. Used by a picker's inline-create path and a New-X form's submit
/// guard to offer "Use existing" instead of silently creating a duplicate
/// that only differs from an existing row by case, whitespace or
/// punctuation. An empty (post-trim) query never matches, so an empty-named
/// row cannot false-positive against a blank query.
pub fn find_match_in_rows<T>(
    query: &str,
    rows: &[T],
    extract_name: impl Fn(&T) -> &str,
) -> Option<usize> {
    let key = normalise(query);
    if key.is_empty() {
        return None;
    }
    rows.iter()
        .position(|row| normalise(extract_name(row)) == key)
}

/// Which contract [`decide`] follows. A picker (a field of values to
/// commit into a form) and a menu (a floating panel of actions) share
/// most of the key shape - Escape closes, arrows move a highlight - but
/// commit differently. In a picker Tab commits the highlighted row and
/// moves on to the next field; in a menu there is no field to move on to
/// and every row is a real `<button>` whose Enter is the browser's own,
/// so Tab and Enter must not commit through the hook.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NavMode {
    /// Field of values, with Tab-commits-and-moves-on and Enter-commits.
    Combobox,
    /// Floating panel of actions. Tab and Enter fall through to the
    /// browser (Tab walks the rows, Enter fires the focused button).
    Menu,
}

/// The whole key state machine, free of Dioxus and the DOM so it is unit
/// testable. `len` counts every navigable row, including a trailing inline
/// "+ Create" action. `create_index` names that trailing row, when any,
/// so the hook can refuse to commit it on Tab (Tab-into-create would open
/// the inline-create modal without the user ever asking for it).
/// `enter_takes_first` and `tab_takes_first` are the picker's opt-ins
/// from [`DropdownNav::enter_takes_first_match`] /
/// [`DropdownNav::tab_takes_first_match`]; `stale` is true when the row
/// set still reflects an older query (the debounce has not caught up),
/// so Enter / Tab must not commit a row the user is about to see
/// change. `mode` is the picker/menu switch [`NavMode`] documents.
#[allow(clippy::too_many_arguments)]
pub fn decide(
    key: &Key,
    shift: bool,
    open: bool,
    active: Option<usize>,
    len: usize,
    create_index: Option<usize>,
    enter_takes_first: bool,
    tab_takes_first: bool,
    stale: bool,
    mode: NavMode,
) -> NavAction {
    match key {
        // SPEC-4.16.4: arrows open and move in both modes.
        Key::Named(NamedKey::ArrowDown) => NavAction::Open(step_index(active, len, true)),
        Key::Named(NamedKey::ArrowUp) => NavAction::Open(step_index(active, len, false)),
        // In a record picker Enter takes the first row when nothing
        // is highlighted, so a typed name is accepted without arrowing to it
        // first. Everywhere else it only ever takes a row the user actually
        // highlighted, and otherwise stays the form's key.
        //
        // When the debounce has not caught up (`stale`), the first row is
        // the first row of the OLD query, so committing it on Enter would
        // duplicate the live-site bug of committing a record the user
        // never saw. Fall through to Ignore until the row set settles.
        //
        // In a menu Enter stays the browser's key so a focused
        // menu button fires its own onclick; the hook owns highlight only.
        // SPEC-4.16.5: Enter commits only in an open combobox; menu Enter is the browser's.
        Key::Named(NamedKey::Enter) if open && mode == NavMode::Combobox => {
            if stale {
                return NavAction::Ignore;
            }
            let index = if enter_takes_first {
                commit_index(active, len)
            } else {
                active.filter(|i| *i < len)
            };
            match index {
                Some(index) => NavAction::Commit {
                    index,
                    prevent_default: true,
                    trigger: NavTrigger::Enter,
                },
                None => NavAction::Ignore,
            }
        }
        // Shift+Tab backs out of the field. Before the v2 rewrite it fell
        // through to Ignore, which left the panel open after focus moved
        // on (static P0, live P1-12). It now closes unconditionally; a
        // menu has no field to move on to either way, so the arm still
        // excludes menu mode.
        Key::Named(NamedKey::Tab) if open && shift && mode == NavMode::Combobox => NavAction::Close,
        // Tab in an open combobox. Three new rules relative to v1:
        //   - Nothing to commit is Close (not Ignore): the old arm left
        //     the full-viewport backdrop mounted, which then ate every
        //     subsequent click (live P1-12).
        //   - A stale row set ignores, like Enter above.
        //   - The inline-create pseudo-row is never a Tab target: Tab
        //     into the create row closed the panel in the old code only
        //     by accident, and when it did commit it opened the modal
        //     mid-blur and tripped the Dioxus mount panic (live P0-2).
        //   - `tab_takes_first` is the picker-level opt-in; default is
        //     off so Tab past an empty optional picker leaves it empty
        //     (live P0-4).
        // SPEC-4.16.6: Tab commits without prevent_default; SPEC-4.16.7: otherwise ignored.
        Key::Named(NamedKey::Tab) if open && !shift && mode == NavMode::Combobox => {
            if stale {
                return NavAction::Ignore;
            }
            let index = if tab_takes_first {
                commit_index(active, len)
            } else {
                active.filter(|i| *i < len)
            };
            match index {
                Some(i) if Some(i) == create_index => NavAction::Close,
                Some(index) => NavAction::Commit {
                    index,
                    prevent_default: false,
                    trigger: NavTrigger::Tab,
                },
                None => NavAction::Close,
            }
        }
        // Closed already is fine: Escape stays available for the call site's
        // own teardown (GlobalSearch collapses its entry).
        // SPEC-4.16.8: Escape always closes; every other key is ignored below.
        Key::Named(NamedKey::Escape) => NavAction::Close,
        _ => NavAction::Ignore,
    }
}

/// Per-instance suffix for the row / panel element ids, so two pickers on one
/// form (the contact form renders a `CompanyPicker` per company link) never
/// share an `aria-activedescendant` target.
static NEXT_SEQ: AtomicUsize = AtomicUsize::new(0);

/// Open + highlight state for one dropdown, plus the handlers and the ARIA
/// ids that go with it. `Copy`, so it drops straight into `move` closures.
#[derive(Clone, Copy)]
pub struct DropdownNav {
    open: Signal<bool>,
    active: Signal<Option<usize>>,
    base: &'static str,
    seq: usize,
    enter_takes_first: bool,
    tab_takes_first: bool,
    mode: NavMode,
}

/// Hook it up once per combobox. `id_base` only has to be readable; the
/// instance number keeps the ids unique.
pub fn use_dropdown_nav(id_base: &'static str) -> DropdownNav {
    let open = use_signal(|| false);
    let active = use_signal(|| None);
    // SPEC-4.17.1: closed, combobox mode, unique per-instance sequence.
    let seq = use_hook(|| NEXT_SEQ.fetch_add(1, Ordering::Relaxed));
    DropdownNav {
        open,
        active,
        base: id_base,
        seq,
        enter_takes_first: false,
        tab_takes_first: false,
        mode: NavMode::Combobox,
    }
}

impl DropdownNav {
    /// Opt Enter into taking the first row when nothing is
    /// highlighted, for a picker whose field has to end up holding a record.
    /// Chain it onto [`use_dropdown_nav`]; it changes no state, so calling it
    /// on every render is free.
    ///
    /// Left off for a free-text field with optional suggestions, where Enter
    /// taking an unhighlighted suggestion would replace what the user typed.
    // SPEC-4.17.2: builder flag only; no signal state changes.
    pub fn enter_takes_first_match(mut self) -> Self {
        self.enter_takes_first = true;
        self
    }

    /// Opt Tab into taking the first row when nothing is highlighted. Off
    /// by default so Tab past an empty optional picker leaves the field
    /// empty, which was the live P0-4 bug.
    pub fn tab_takes_first_match(mut self) -> Self {
        self.tab_takes_first = true;
        self
    }

    /// Opt this instance into menu semantics (Tab and Enter fall
    /// through to the browser, so Tab keeps walking the rows and Enter
    /// fires the focused button's own onclick). Chain it onto
    /// [`use_dropdown_nav`] for a floating panel of actions rather than a
    /// field of values to commit.
    // SPEC-4.17.2: builder switch to menu mode.
    pub fn menu(mut self) -> Self {
        self.mode = NavMode::Menu;
        self
    }

    /// The active mode.
    pub fn mode(&self) -> NavMode {
        self.mode
    }

    /// Is the panel showing? A tracked read, for render and event handlers.
    pub fn is_open(&self) -> bool {
        *self.open.read()
    }

    /// The read to use inside `use_effect` / `use_memo`: a tracked read there
    /// subscribes the effect to this dropdown's own state.
    // SPEC-4.17.7: untracked read for effects.
    pub fn is_open_untracked(&self) -> bool {
        *self.open.peek()
    }

    /// The highlighted row, if any.
    pub fn active_index(&self) -> Option<usize> {
        *self.active.read()
    }

    /// Is this row the highlighted one?
    pub fn is_active(&self, index: usize) -> bool {
        self.active_index() == Some(index)
    }

    /// `id` of the panel, and the field wrapper's `aria-controls` target.
    // SPEC-4.17.3: id formats are part of the ARIA wiring.
    pub fn panel_id(&self) -> String {
        format!("{}-{}-listbox", self.base, self.seq)
    }

    /// `id` of one row, and the `aria-activedescendant` target when active.
    pub fn row_id(&self, index: usize) -> String {
        format!("{}{index}", self.row_id_prefix())
    }

    /// The row-id prefix, for a panel whose rows are rendered by a child
    /// component that only knows its own slice of the list (`GlobalSearch`
    /// groups its hits into sections).
    // SPEC-4.17.3: prefix shared with row_id.
    pub fn row_id_prefix(&self) -> String {
        format!("{}-{}-opt-", self.base, self.seq)
    }

    /// `aria-activedescendant` for the field wrapper; `None` renders nothing.
    // SPEC-4.17.4: aria-activedescendant target, none when nothing is highlighted.
    pub fn active_descendant(&self) -> Option<String> {
        self.active_index().map(|i| self.row_id(i))
    }

    /// `aria-expanded` for the field wrapper.
    // SPEC-4.17.4: aria-expanded string.
    pub fn expanded(&self) -> &'static str {
        if self.is_open() {
            "true"
        } else {
            "false"
        }
    }

    /// A row's class list: the call site's own recipe plus the highlight on
    /// the active row, which is the same `bg-surface-2` the hover state uses.
    // SPEC-4.17.5: highlight class on the active row only.
    pub fn row_class(&self, index: usize, base: &str) -> String {
        if self.is_active(index) {
            format!("{base} bg-surface-2")
        } else {
            base.to_string()
        }
    }

    /// `aria-selected` for a row.
    // SPEC-4.17.4: aria-selected string.
    pub fn row_selected(&self, index: usize) -> &'static str {
        if self.is_active(index) {
            "true"
        } else {
            "false"
        }
    }

    /// Show the panel, keeping any highlight. Wired to `onfocusin` and
    /// `onclick` on the field wrapper, so tabbing in and clicking both open.
    // SPEC-4.17.6: open keeps the highlight.
    pub fn open(&mut self) {
        self.open.set(true);
    }

    /// Show the panel and drop the highlight. Wired to `oninput`, where the
    /// row set is about to change under the old index.
    // SPEC-4.17.6: open_fresh drops the highlight.
    pub fn open_fresh(&mut self) {
        self.open.set(true);
        self.active.set(None);
    }

    /// Hide the panel and reset the highlight, committing nothing.
    // SPEC-4.17.6: close hides and resets the highlight.
    pub fn close(&mut self) {
        self.open.set(false);
        self.active.set(None);
    }

    /// The keydown handler. Attach to the field wrapper `div`; `len` is the
    /// current navigable row count and `commit` takes a row index. Returns
    /// what it did so a call site can add its own teardown on `Close`.
    ///
    /// Menu callers pass a no-op `commit` because [`NavMode::Menu`]
    /// never returns `NavAction::Commit`; they can also call
    /// [`keydown_menu`](Self::keydown_menu) instead, which needs no closure.
    ///
    /// This entry defaults `create_index` to `None` and `stale` to `false`;
    /// pickers that offer an inline-create row or guard against a stale
    /// debounced query use [`keydown_with`](Self::keydown_with).
    pub fn keydown<F: FnOnce(usize)>(
        &mut self,
        e: &KeyboardEvent,
        len: usize,
        commit: F,
    ) -> NavAction {
        self.keydown_with(
            e,
            NavRows {
                len,
                create_index: None,
            },
            false,
            commit,
        )
    }

    /// Shape-aware keydown. `rows` carries the row count and the index of
    /// the trailing inline-create pseudo-row, so Tab into that row returns
    /// `Close` rather than tripping the Dioxus mount panic by opening the
    /// modal mid-blur. `stale` is true when the caller knows the row set
    /// is still catching up to the typed query; while stale, Enter and Tab
    /// ignore rather than commit a row the user is about to see change.
    pub fn keydown_with<F: FnOnce(usize)>(
        &mut self,
        e: &KeyboardEvent,
        rows: NavRows,
        stale: bool,
        commit: F,
    ) -> NavAction {
        let key = e.key();
        let action = decide(
            &key,
            e.modifiers().shift(),
            self.is_open(),
            self.active_index(),
            rows.len,
            rows.create_index,
            self.enter_takes_first,
            self.tab_takes_first,
            stale,
            self.mode,
        );
        match action {
            NavAction::Ignore => {}
            // SPEC-4.17.8: open, highlight and scroll the row into view.
            NavAction::Open(index) => {
                // Without this the caret jumps to either end of the field
                // while the user is moving through the list.
                e.prevent_default();
                self.open.set(true);
                self.active.set(index);
                if let Some(i) = index {
                    self.scroll_row_into_view(i, key == Key::Named(NamedKey::ArrowUp));
                }
            }
            NavAction::Commit {
                index,
                prevent_default,
                trigger: _,
            } => {
                // SPEC-4.17.9: close first, then hand the index to the caller.
                if prevent_default {
                    e.prevent_default();
                }
                self.close();
                commit(index);
            }
            // SPEC-4.17.10: the action is returned so callers can add teardown.
            NavAction::Close => self.close(),
        }
        action
    }

    /// The menu-mode keydown handler. Same shape as
    /// [`keydown`](Self::keydown) but takes no `commit` closure, because
    /// [`NavMode::Menu`] never returns `NavAction::Commit` - Enter and Tab
    /// are the browser's keys, so the menu row's own onclick fires on
    /// Enter when the row is focused.
    pub fn keydown_menu(&mut self, e: &KeyboardEvent, len: usize) -> NavAction {
        // SPEC-4.17.11: keydown with a no-op commit.
        self.keydown(e, len, |_| {})
    }

    /// Follow the highlight past the edge of the panel's `max-h-*` scroll box.
    fn scroll_row_into_view(&self, index: usize, align_top: bool) {
        #[cfg(feature = "app")]
        {
            // Through the platform boundary, not `web_sys`
            // directly. `feature = "app"` is the app-runtime gate and is
            // on for the desktop build too, so a direct browser call here
            // would not compile against the wasm-only bindings.
            crate::platform::dom::scroll_into_view(&self.row_id(index), align_top);
        }
        #[cfg(not(feature = "app"))]
        {
            // SPEC-4.17.12: no scrolling without the app runtime.
            let _ = (index, align_top);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn down_starts_at_the_first_row_and_clamps_at_the_last() {
        assert_eq!(step_index(None, 3, true), Some(0));
        assert_eq!(step_index(Some(0), 3, true), Some(1));
        assert_eq!(step_index(Some(2), 3, true), Some(2));
    }

    #[test]
    fn up_clamps_at_the_first_row_and_never_wraps() {
        assert_eq!(step_index(Some(2), 3, false), Some(1));
        assert_eq!(step_index(Some(0), 3, false), Some(0));
        // No highlight yet: Up lands on the first row rather than the last,
        // which is the same clamped-at-the-top rule.
        assert_eq!(step_index(None, 3, false), Some(0));
    }

    #[test]
    fn an_empty_list_has_nothing_to_highlight() {
        assert_eq!(step_index(None, 0, true), None);
        assert_eq!(step_index(Some(4), 0, false), None);
        assert_eq!(commit_index(None, 0), None);
        assert_eq!(commit_index(Some(1), 0), None);
    }

    #[test]
    fn a_stale_index_clamps_into_the_shorter_list() {
        assert_eq!(step_index(Some(9), 3, true), Some(2));
        assert_eq!(step_index(Some(9), 3, false), Some(1));
        assert_eq!(commit_index(Some(9), 3), Some(0));
    }

    #[test]
    fn tab_takes_the_first_row_when_nothing_is_highlighted() {
        assert_eq!(commit_index(None, 3), Some(0));
        assert_eq!(commit_index(Some(2), 3), Some(2));
    }

    /// The two Enter contracts, so a call site's arguments read as the picker
    /// they belong to. A record picker opts in; a free-text field
    /// with suggestions does not.
    const RECORD: bool = true;
    const FREE_TEXT: bool = false;
    /// The mode the tests written before menu mode all ran under; kept as a name so
    /// the picker suite reads the same after threading the mode arg in.
    const PICKER: NavMode = NavMode::Combobox;
    const MENU: NavMode = NavMode::Menu;

    /// A fresh-row-set call: no inline-create, no tab-first opt-in, not
    /// stale. The tests written before v2 added those knobs read the same
    /// through this shim.
    fn decide1(
        key: &Key,
        shift: bool,
        open: bool,
        active: Option<usize>,
        len: usize,
        enter_takes_first: bool,
        mode: NavMode,
    ) -> NavAction {
        decide(
            key,
            shift,
            open,
            active,
            len,
            None,
            enter_takes_first,
            false,
            false,
            mode,
        )
    }

    #[test]
    fn arrows_open_a_closed_list() {
        assert_eq!(
            decide1(
                &Key::Named(NamedKey::ArrowDown),
                false,
                false,
                None,
                3,
                RECORD,
                PICKER
            ),
            NavAction::Open(Some(0))
        );
        assert_eq!(
            decide1(
                &Key::Named(NamedKey::ArrowUp),
                false,
                false,
                None,
                3,
                RECORD,
                PICKER
            ),
            NavAction::Open(Some(0))
        );
    }

    #[test]
    fn enter_commits_the_highlighted_row() {
        for enter_takes_first in [RECORD, FREE_TEXT] {
            assert_eq!(
                decide1(
                    &Key::Named(NamedKey::Enter),
                    false,
                    true,
                    Some(1),
                    3,
                    enter_takes_first,
                    PICKER
                ),
                NavAction::Commit {
                    index: 1,
                    prevent_default: true,
                    trigger: NavTrigger::Enter,
                }
            );
            // A closed list, or an empty one: Enter belongs to the form.
            assert_eq!(
                decide1(
                    &Key::Named(NamedKey::Enter),
                    false,
                    false,
                    Some(1),
                    3,
                    enter_takes_first,
                    PICKER
                ),
                NavAction::Ignore
            );
            assert_eq!(
                decide1(
                    &Key::Named(NamedKey::Enter),
                    false,
                    true,
                    None,
                    0,
                    enter_takes_first,
                    PICKER
                ),
                NavAction::Ignore
            );
        }
    }

    /// The reported symptom. Typing a company name and pressing
    /// Enter left the field empty, because nothing was highlighted and Enter
    /// fell through to the form.
    #[test]
    fn enter_takes_the_first_row_in_a_record_picker_with_no_highlight() {
        assert_eq!(
            decide1(
                &Key::Named(NamedKey::Enter),
                false,
                true,
                None,
                3,
                RECORD,
                PICKER
            ),
            NavAction::Commit {
                index: 0,
                prevent_default: true,
                trigger: NavTrigger::Enter,
            }
        );
        // A stale index past the end of a shrunken list falls back to the
        // first row rather than committing nothing.
        assert_eq!(
            decide1(
                &Key::Named(NamedKey::Enter),
                false,
                true,
                Some(9),
                3,
                RECORD,
                PICKER
            ),
            NavAction::Commit {
                index: 0,
                prevent_default: true,
                trigger: NavTrigger::Enter,
            }
        );
    }

    /// A free-text field's value is what the user typed. Enter there must not
    /// replace it with a suggestion they never highlighted.
    #[test]
    fn enter_takes_nothing_unhighlighted_in_a_free_text_field() {
        assert_eq!(
            decide1(
                &Key::Named(NamedKey::Enter),
                false,
                true,
                None,
                3,
                FREE_TEXT,
                PICKER
            ),
            NavAction::Ignore
        );
    }

    /// The no-match path: nothing matches the typed text, so the inline create
    /// action is the only navigable row, and Enter starts a new record with it.
    #[test]
    fn enter_on_a_no_match_query_commits_the_inline_create_row() {
        let list = NavRows::new(0, true);
        assert_eq!(list.len, 1);
        assert_eq!(list.create_index, Some(0));
        assert_eq!(
            decide1(
                &Key::Named(NamedKey::Enter),
                false,
                true,
                None,
                list.len,
                RECORD,
                PICKER
            ),
            NavAction::Commit {
                index: list.create_index.expect("the create action is navigable"),
                prevent_default: true,
                trigger: NavTrigger::Enter,
            }
        );
    }

    /// With matches, the create action is still reachable but never what Enter
    /// takes by default: the first match is.
    #[test]
    fn the_create_action_is_the_last_row_behind_the_matches() {
        let list = NavRows::new(2, true);
        assert_eq!(list.len, 3);
        assert_eq!(list.create_index, Some(2));
        assert_eq!(
            decide1(
                &Key::Named(NamedKey::Enter),
                false,
                true,
                None,
                list.len,
                RECORD,
                PICKER
            ),
            NavAction::Commit {
                index: 0,
                prevent_default: true,
                trigger: NavTrigger::Enter,
            }
        );
        // Down from the last match reaches it.
        assert_eq!(step_index(Some(1), list.len, true), list.create_index);
    }

    /// A picker without the affordance has result rows only, so no index can
    /// mean "create".
    #[test]
    fn a_picker_with_no_create_action_has_only_its_results() {
        let list = NavRows::new(2, false);
        assert_eq!(list.len, 2);
        assert_eq!(list.create_index, None);
        // And no matches means nothing at all to commit.
        let empty = NavRows::new(0, false);
        assert_eq!(empty.len, 0);
        assert_eq!(
            decide1(
                &Key::Named(NamedKey::Enter),
                false,
                true,
                None,
                empty.len,
                RECORD,
                PICKER
            ),
            NavAction::Ignore
        );
    }

    /// Tab in v2 only commits a row the user actually highlighted, unless
    /// the picker opts into `tab_takes_first`. Nothing to commit closes
    /// the panel (rather than Ignore, which left the fixed-inset backdrop
    /// mounted and swallowed the next click). Shift+Tab always closes.
    #[test]
    fn tab_commits_the_highlighted_row_without_preventing_default() {
        assert_eq!(
            decide(
                &Key::Named(NamedKey::Tab),
                false,
                true,
                Some(1),
                3,
                None,
                RECORD,
                false,
                false,
                PICKER,
            ),
            NavAction::Commit {
                index: 1,
                prevent_default: false,
                trigger: NavTrigger::Tab,
            }
        );
    }

    /// With `tab_takes_first` on, Tab with nothing highlighted takes the
    /// first row (v1's unconditional behavior, now opt-in).
    #[test]
    fn tab_takes_the_first_row_only_when_the_picker_opts_in() {
        assert_eq!(
            decide(
                &Key::Named(NamedKey::Tab),
                false,
                true,
                None,
                3,
                None,
                RECORD,
                true,
                false,
                PICKER,
            ),
            NavAction::Commit {
                index: 0,
                prevent_default: false,
                trigger: NavTrigger::Tab,
            }
        );
        // Default (opt-out) closes without committing, so Tab past an
        // empty optional picker leaves the field empty.
        assert_eq!(
            decide1(
                &Key::Named(NamedKey::Tab),
                false,
                true,
                None,
                3,
                RECORD,
                PICKER
            ),
            NavAction::Close
        );
    }

    /// Tab past an empty row set closes the panel instead of leaving the
    /// backdrop up to swallow the next click (live P1-12).
    #[test]
    fn tab_closes_when_there_is_nothing_to_commit() {
        assert_eq!(
            decide1(
                &Key::Named(NamedKey::Tab),
                false,
                true,
                None,
                0,
                RECORD,
                PICKER
            ),
            NavAction::Close
        );
    }

    /// Shift+Tab closes an open combobox unconditionally. Before v2 it
    /// fell through to Ignore, leaving the panel open after focus moved
    /// to the next field (live P1-12 / static P0).
    #[test]
    fn shift_tab_closes_an_open_combobox() {
        assert_eq!(
            decide(
                &Key::Named(NamedKey::Tab),
                true,
                true,
                Some(1),
                3,
                None,
                RECORD,
                false,
                false,
                PICKER,
            ),
            NavAction::Close
        );
        assert_eq!(
            decide(
                &Key::Named(NamedKey::Tab),
                true,
                true,
                None,
                3,
                None,
                RECORD,
                false,
                false,
                PICKER,
            ),
            NavAction::Close
        );
    }

    /// Tab onto the inline-create pseudo-row refuses to commit. Before v2
    /// Tab-into-create opened the inline-create modal mid-blur, which
    /// tripped the Dioxus mount panic (live P0-2).
    #[test]
    fn tab_on_the_create_row_closes_rather_than_committing() {
        let list = NavRows::new(0, true);
        // The only row is the create action. With tab_takes_first on it
        // would be the fallback target, but the create index refuses.
        assert_eq!(
            decide(
                &Key::Named(NamedKey::Tab),
                false,
                true,
                None,
                list.len,
                list.create_index,
                RECORD,
                true,
                false,
                PICKER,
            ),
            NavAction::Close
        );
        // Highlighted create row, no opt-in: same answer.
        let with_matches = NavRows::new(2, true);
        assert_eq!(
            decide(
                &Key::Named(NamedKey::Tab),
                false,
                true,
                with_matches.create_index,
                with_matches.len,
                with_matches.create_index,
                RECORD,
                false,
                false,
                PICKER,
            ),
            NavAction::Close
        );
    }

    /// A stale row set (the typed query has not debounced yet) must not
    /// commit a row the user is about to see change (live P0-3).
    #[test]
    fn stale_queries_do_not_commit_on_enter_or_tab() {
        assert_eq!(
            decide(
                &Key::Named(NamedKey::Enter),
                false,
                true,
                None,
                3,
                None,
                RECORD,
                false,
                true,
                PICKER,
            ),
            NavAction::Ignore
        );
        assert_eq!(
            decide(
                &Key::Named(NamedKey::Tab),
                false,
                true,
                Some(1),
                3,
                None,
                RECORD,
                false,
                true,
                PICKER,
            ),
            NavAction::Ignore
        );
    }

    /// Tab in a closed combobox is the browser's own key.
    #[test]
    fn tab_in_a_closed_combobox_is_ignored() {
        assert_eq!(
            decide1(
                &Key::Named(NamedKey::Tab),
                false,
                false,
                Some(1),
                3,
                RECORD,
                PICKER
            ),
            NavAction::Ignore
        );
    }

    #[test]
    fn escape_closes_and_other_keys_are_left_alone() {
        assert_eq!(
            decide1(
                &Key::Named(NamedKey::Escape),
                false,
                true,
                Some(1),
                3,
                RECORD,
                PICKER
            ),
            NavAction::Close
        );
        assert_eq!(
            decide1(
                &Key::Character("a".into()),
                false,
                true,
                Some(1),
                3,
                RECORD,
                PICKER
            ),
            NavAction::Ignore
        );
    }

    // ---- menu mode ------------------------------------------------------

    /// Escape and arrows keep working in menu mode - they are the two
    /// keys the ticket asks the six panels to gain.
    #[test]
    fn menu_mode_still_arrows_and_escapes() {
        assert_eq!(
            decide1(
                &Key::Named(NamedKey::ArrowDown),
                false,
                true,
                None,
                3,
                FREE_TEXT,
                MENU
            ),
            NavAction::Open(Some(0))
        );
        assert_eq!(
            decide1(
                &Key::Named(NamedKey::ArrowUp),
                false,
                true,
                Some(2),
                3,
                FREE_TEXT,
                MENU
            ),
            NavAction::Open(Some(1))
        );
        assert_eq!(
            decide1(
                &Key::Named(NamedKey::Escape),
                false,
                true,
                Some(1),
                3,
                FREE_TEXT,
                MENU
            ),
            NavAction::Close
        );
    }

    /// Enter in menu mode falls through to the browser: the focused
    /// menu button's own onclick fires it. The hook does not commit.
    #[test]
    fn menu_mode_leaves_enter_to_the_focused_row() {
        assert_eq!(
            decide1(
                &Key::Named(NamedKey::Enter),
                false,
                true,
                Some(1),
                3,
                RECORD,
                MENU
            ),
            NavAction::Ignore
        );
        assert_eq!(
            decide1(
                &Key::Named(NamedKey::Enter),
                false,
                true,
                None,
                3,
                RECORD,
                MENU
            ),
            NavAction::Ignore
        );
    }

    /// Tab in menu mode is also the browser's key: the ticket keeps rows
    /// in the tab order so Tab walks them, and there is no field to move
    /// on to.
    #[test]
    fn menu_mode_does_not_commit_on_tab() {
        assert_eq!(
            decide1(
                &Key::Named(NamedKey::Tab),
                false,
                true,
                Some(1),
                3,
                RECORD,
                MENU
            ),
            NavAction::Ignore
        );
        assert_eq!(
            decide1(
                &Key::Named(NamedKey::Tab),
                false,
                true,
                None,
                3,
                RECORD,
                MENU
            ),
            NavAction::Ignore
        );
    }

    // ---- effects read the open state untracked --------------------------

    /// `src` with comments and string / char literals blanked (newlines kept),
    /// so the scan sees code only and its line numbers still line up.
    fn code_only(src: &str) -> String {
        let bytes = src.as_bytes();
        let ident = |b: u8| b.is_ascii_alphanumeric() || b == b'_';
        let mut out = bytes.to_vec();
        let mut i = 0;
        while i < bytes.len() {
            let rest = &src[i..];
            let token_start = i == 0 || !ident(bytes[i - 1]);
            let skip = if rest.starts_with("//") {
                rest.find('\n').unwrap_or(rest.len())
            } else if rest.starts_with("/*") {
                rest.find("*/").map_or(rest.len(), |n| n + 2)
            } else if let Some(n) = raw_string_len(rest).filter(|_| token_start) {
                n
            } else if rest.starts_with('"') {
                quoted_len(rest)
            } else if rest.starts_with('\'') {
                // No closing quote means a lifetime, which is code.
                char_literal_len(rest).unwrap_or(0)
            } else {
                0
            };
            if skip == 0 {
                i += rest.chars().next().map_or(1, char::len_utf8);
                continue;
            }
            for b in &mut out[i..i + skip] {
                if *b != b'\n' {
                    *b = b' ';
                }
            }
            i += skip;
        }
        String::from_utf8(out).expect("blanking whole chars keeps UTF-8 valid")
    }

    /// Length of the `r"..."` / `r#"..."#` literal `rest` starts with, if any.
    fn raw_string_len(rest: &str) -> Option<usize> {
        let after_r = rest.strip_prefix('r')?;
        let hashes = after_r.len() - after_r.trim_start_matches('#').len();
        let body = after_r[hashes..].strip_prefix('"')?;
        let close = format!("\"{}", "#".repeat(hashes));
        let end = body.find(&close).map_or(body.len(), |n| n + close.len());
        Some(1 + hashes + 1 + end)
    }

    /// Length of the `"..."` literal `rest` starts with, escapes included.
    fn quoted_len(rest: &str) -> usize {
        let b = rest.as_bytes();
        let mut j = 1;
        while j < b.len() && b[j] != b'"' {
            j += if b[j] == b'\\' { 2 } else { 1 };
        }
        (j + 1).min(b.len())
    }

    /// Length of the char literal `rest` starts with; `None` for a lifetime.
    fn char_literal_len(rest: &str) -> Option<usize> {
        let inner = &rest[1..];
        if let Some(esc) = inner.strip_prefix('\\') {
            // Step over the escaped char so '\'' closes on its last quote.
            let first = esc.chars().next()?.len_utf8();
            esc[first..].find('\'').map(|n| 2 + first + n + 1)
        } else {
            let c = inner.chars().next()?.len_utf8();
            inner[c..].starts_with('\'').then_some(c + 2)
        }
    }

    /// Every `use_effect(` call in `src` as (line, call text), literals and
    /// comments blanked. A call ends at its matching `)`, so a handler later
    /// in the same component is not part of it.
    fn effect_calls(src: &str) -> Vec<(usize, String)> {
        let code = code_only(src);
        let mut out = Vec::new();
        let mut from = 0;
        while let Some(rel) = code[from..].find("use_effect(") {
            let start = from + rel + "use_effect".len();
            let mut depth = 0usize;
            let mut end = code.len();
            for (i, b) in code.bytes().enumerate().skip(start) {
                match b {
                    b'(' => depth += 1,
                    b')' => {
                        depth -= 1;
                        if depth == 0 {
                            end = i + 1;
                            break;
                        }
                    }
                    _ => {}
                }
            }
            let line = code[..start].matches('\n').count() + 1;
            out.push((line, code[start..end].to_string()));
            from = start;
        }
        out
    }

    /// Lines of the effect calls that make a tracked `.is_open()` read.
    fn tracked_open_reads(calls: &[(usize, String)]) -> Vec<usize> {
        calls
            .iter()
            .filter(|(_, call)| call.contains(".is_open()"))
            .map(|(line, _)| *line)
            .collect()
    }

    /// The guard's own proof: it catches the tracked-read shape, and passes the
    /// fixed one even beside a comment, an unbalanced `"("` and a later handler.
    #[test]
    fn the_effect_scan_catches_a_tracked_open_read_and_nothing_else() {
        const VIOLATING: &str = r#"
            use_effect(use_reactive!(|route| {
                let _ = &route;
                if nav.is_open() {
                    nav.close();
                }
            }));
        "#;
        const COMPLIANT: &str = r#"
            use_effect(use_reactive!(|route| {
                // Naming nav.is_open() in a comment is not a read.
                let _ = (&route, "(");
                if nav.is_open_untracked() {
                    nav.close();
                }
            }));
            rsx! { Popover { ontoggle: move |_| if nav.is_open() { nav.close() } } }
        "#;
        assert_eq!(tracked_open_reads(&effect_calls(VIOLATING)), vec![2]);
        assert_eq!(effect_calls(COMPLIANT).len(), 1);
        assert!(tracked_open_reads(&effect_calls(COMPLIANT)).is_empty());
    }

    /// `is_open()` inside an effect subscribes it to the dropdown's
    /// own open state, so the user menu's close-on-navigation effect re-ran
    /// on every open and shut the menu in the same frame.
    #[test]
    // SPEC-4.19.1: workspace-wide scan enforcing the untracked-read rule.
    fn no_effect_reads_a_dropdowns_open_state_tracked() {
        let mut offenders = Vec::new();
        let mut effects = 0usize;
        let mut stack = vec![std::path::PathBuf::from("src")];
        while let Some(dir) = stack.pop() {
            for entry in std::fs::read_dir(&dir).expect("read src") {
                let path = entry.expect("entry").path();
                if path.is_dir() {
                    stack.push(path);
                    continue;
                }
                if path.extension().and_then(|e| e.to_str()) != Some("rs") {
                    continue;
                }
                let src = std::fs::read_to_string(&path).expect("read file");
                let calls = effect_calls(&src);
                effects += calls.len();
                for line in tracked_open_reads(&calls) {
                    offenders.push(format!("{}:{line}", path.display()));
                }
            }
        }

        assert!(
            offenders.is_empty(),
            "a `use_effect` reads `.is_open()`, which subscribes it to the dropdown's own \
             open state, so opening the dropdown re-runs the effect (the user \
             menu closed the instant it opened). Read it with `is_open_untracked()` \
             instead: {offenders:?}"
        );
        assert!(
            effects >= 40,
            "the scan found only {effects} use_effect calls, so it has probably stopped \
             matching them rather than proving anything"
        );
    }

    /// Lines of the effect calls that write `EFFECTIVE_BRANDING` and also read it
    /// tracked. A read-only effect (`use_apply_brand`) must track it to repaint.
    fn tracked_branding_reads(calls: &[(usize, String)]) -> Vec<usize> {
        const TRACKED: [&str; 3] = [
            "EFFECTIVE_BRANDING.read()",
            "EFFECTIVE_BRANDING()",
            "EFFECTIVE_BRANDING.with(",
        ];
        const WRITES: [&str; 3] = [
            "set_effective_branding(",
            "clear_effective_branding(",
            "EFFECTIVE_BRANDING.write()",
        ];
        calls
            .iter()
            .filter(|(_, call)| {
                let flat: String = call.split_whitespace().collect();
                TRACKED.iter().any(|shape| flat.contains(shape))
                    && WRITES.iter().any(|shape| flat.contains(shape))
            })
            .map(|(line, _)| *line)
            .collect()
    }

    /// The guard's own proof: it catches the self-retriggering effect shape, split across
    /// lines as rustfmt writes it, and passes the `peek()` form and a
    /// read-only repaint effect.
    #[test]
    fn the_effect_scan_catches_a_tracked_branding_read_and_nothing_else() {
        const VIOLATING: &str = r#"
            use_effect(|| {
                if crate::hooks::branding::EFFECTIVE_BRANDING
                    .read()
                    .display_name
                    .is_some()
                {
                    return;
                }
                spawn(async move {
                    crate::hooks::branding::set_effective_branding(t.branding);
                });
            });
        "#;
        const COMPLIANT: &str = r#"
            use_effect(|| {
                // EFFECTIVE_BRANDING.read() in a comment is not a read.
                if crate::hooks::branding::EFFECTIVE_BRANDING
                    .peek()
                    .display_name
                    .is_some()
                {
                    return;
                }
                spawn(async move {
                    crate::hooks::branding::set_effective_branding(t.branding);
                });
            });
            use_effect(move || {
                let brand = EFFECTIVE_BRANDING.read().clone();
                apply_brand_css_vars(&brand);
            });
        "#;
        assert_eq!(tracked_branding_reads(&effect_calls(VIOLATING)), vec![2]);
        assert_eq!(effect_calls(COMPLIANT).len(), 2);
        assert!(tracked_branding_reads(&effect_calls(COMPLIANT)).is_empty());
    }

    /// The shell's branding effect read `EFFECTIVE_BRANDING` tracked
    /// and wrote it, so a tenant with no display name refetched `/tenants/current`
    /// about 15 times a second for as long as a staff tab stayed open.
    #[test]
    // SPEC-4.19.2: workspace-wide scan enforcing the peek-when-writing rule.
    fn no_effect_reads_the_effective_branding_tracked() {
        let mut offenders = Vec::new();
        let mut stack = vec![std::path::PathBuf::from("src")];
        while let Some(dir) = stack.pop() {
            for entry in std::fs::read_dir(&dir).expect("read src") {
                let path = entry.expect("entry").path();
                if path.is_dir() {
                    stack.push(path);
                    continue;
                }
                if path.extension().and_then(|e| e.to_str()) != Some("rs") {
                    continue;
                }
                let src = std::fs::read_to_string(&path).expect("read file");
                for line in tracked_branding_reads(&effect_calls(&src)) {
                    offenders.push(format!("{}:{line}", path.display()));
                }
            }
        }

        assert!(
            offenders.is_empty(),
            "a `use_effect` that writes `EFFECTIVE_BRANDING` also reads it tracked, so \
             its own write re-runs it (an endless `/tenants/current` \
             refetch). Read it with `.peek()` instead: {offenders:?}"
        );
    }
}

#[cfg(test)]
mod find_match_in_rows_tests {
    use super::find_match_in_rows;

    #[test]
    fn whitespace_variants_match() {
        let rows = vec!["John  Smith".to_string()];
        assert_eq!(
            find_match_in_rows("  john smith ", &rows, |s| s.as_str()),
            Some(0)
        );
    }

    #[test]
    fn case_variants_match() {
        let rows = vec!["John Smith".to_string()];
        assert_eq!(
            find_match_in_rows("JOHN SMITH", &rows, |s| s.as_str()),
            Some(0)
        );
    }

    #[test]
    fn hyphen_variants_match() {
        let rows = vec!["Smith-Jones".to_string()];
        assert_eq!(
            find_match_in_rows("Smith Jones", &rows, |s| s.as_str()),
            Some(0)
        );
    }

    #[test]
    fn underscore_variants_match() {
        let rows = vec!["Smith_Jones".to_string()];
        assert_eq!(
            find_match_in_rows("Smith Jones", &rows, |s| s.as_str()),
            Some(0)
        );
    }

    #[test]
    fn period_variants_match() {
        let rows = vec!["Smith.Jones".to_string()];
        assert_eq!(
            find_match_in_rows("Smith Jones", &rows, |s| s.as_str()),
            Some(0)
        );
    }

    #[test]
    fn a_substring_is_not_a_match() {
        let rows = vec!["John Smithson".to_string()];
        assert_eq!(
            find_match_in_rows("John Smith", &rows, |s| s.as_str()),
            None
        );
    }

    #[test]
    fn an_empty_query_never_matches_an_empty_named_row() {
        let rows = vec![String::new()];
        assert_eq!(find_match_in_rows("   ", &rows, |s| s.as_str()), None);
    }

    #[test]
    fn the_first_exact_match_wins_its_own_index() {
        let rows = vec!["Acme Corp".to_string(), "Acme Corp.".to_string()];
        assert_eq!(
            find_match_in_rows("acme corp", &rows, |s| s.as_str()),
            Some(0)
        );
    }

    #[test]
    fn no_match_is_none() {
        let rows = vec!["Acme Corp".to_string()];
        assert_eq!(find_match_in_rows("Widget Co", &rows, |s| s.as_str()), None);
    }
}
