//! Per-form dirty-tracking convenience wrapper over
//! [`crate::hooks::use_unsaved_guard`].
//!
//! Every long form in the app wires the same shape: it carries a short
//! list of `Signal<String>` fields, derives "is any of them dirty" from
//! those signals, feeds the derived memo into `use_unsaved_guard` so
//! the OS-level beforeunload / window-close guard trips on a tab-close
//! with unsaved edits, and wants a `fn() -> bool` to hand a modal's
//! backdrop and Escape handler: `true` closes, `false` keeps the modal
//! open (because the user clicked Cancel on the browser confirm).
//!
//! The dirty derivation was open-coded on every form before. Collapsing
//! it into one call keeps the shape uniform and the grep guard (planned
//! for a later piece in this stage) can look for a single hook call.

use dioxus::prelude::*;

/// A handle returned by [`use_form_dirty_guard`].
///
/// Two surfaces: a `Memo<bool>` the form can read to disable Save when
/// nothing is dirty yet, and a `prompt_discard` function the modal's
/// `onclose` handler calls before actually closing.
#[derive(Clone, Copy)]
pub struct FormDirty {
    dirty: Memo<bool>,
}

impl FormDirty {
    /// Read the derived "any field dirty" flag. Same semantics as
    /// reading the `Memo` directly; wraps it so a caller that only
    /// wants the flag does not need to know this is a memo.
    pub fn is_dirty(self) -> bool {
        *self.dirty.read()
    }

    /// Modal backdrop / Escape handler contract.
    ///
    /// Returns `true` when the modal is free to close:
    /// - the form is not dirty, or
    /// - the user confirmed the discard at the browser prompt (web).
    ///
    /// Returns `false` when the browser prompt was declined, could
    /// not be shown (no `window`, the dialog errored, a blocked or
    /// sandboxed context), or when no confirm UI is available on
    /// this build (desktop today). The modal stays open and the
    /// typed values stay on screen: a failure to show the prompt
    /// must not silently discard unsaved work.
    ///
    /// Call this ONLY from a `MouseEvent` or `KeyboardEvent` handler:
    /// `window.confirm` is user-gesture-gated, and firing it outside a
    /// gesture hangs the renderer on some browsers.
    pub fn prompt_discard(self) -> bool {
        if !*self.dirty.read() {
            return true;
        }
        #[cfg(all(feature = "app", target_arch = "wasm32"))]
        {
            let Some(win) = web_sys::window() else {
                // No `window` object: the prompt cannot be shown, so
                // fail closed rather than silently discard typed input.
                return prompt_discard_outcome(PromptConfirmResult::NoWindow);
            };
            let outcome = match win.confirm_with_message(
                "Discard your changes? Anything you typed in this form will be lost.",
            ) {
                Ok(confirmed) => PromptConfirmResult::Shown(confirmed),
                Err(_) => PromptConfirmResult::DialogError,
            };
            prompt_discard_outcome(outcome)
        }
        #[cfg(not(all(feature = "app", target_arch = "wasm32")))]
        {
            // Desktop confirm is raised by the native window-close
            // layer (`platform::window_close`) off `UNSAVED_CHANGES`;
            // the modal-level confirm UI has not landed yet. Until it
            // does, fail closed: an unsaved form keeps the modal open
            // rather than closing it without asking.
            prompt_discard_outcome(PromptConfirmResult::NotAvailable)
        }
    }
}

/// Outcome of the one point in `prompt_discard` that actually tried
/// to show the discard-confirmation UI. `Shown` carries the user's
/// answer; every other variant is a reason the prompt could not be
/// shown at all.
// Each build target constructs only its own subset of the variants.
#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PromptConfirmResult {
    /// The browser confirm dialog returned a user answer.
    Shown(bool),
    /// `web_sys::window()` returned `None` (sandboxed, SSR, worker).
    NoWindow,
    /// `confirm_with_message` returned `Err` (blocked, sandboxed,
    /// a JS exception).
    DialogError,
    /// No confirm UI is wired yet on this build (desktop today).
    NotAvailable,
}

/// Decide whether a backdrop or Escape close may proceed, given the
/// outcome of trying to show the discard-confirmation UI. Only an
/// explicit user confirmation allows the close; every "could not
/// ask" path fails closed, so an unsaved form is never discarded
/// without the user saying so.
pub(crate) fn prompt_discard_outcome(outcome: PromptConfirmResult) -> bool {
    matches!(outcome, PromptConfirmResult::Shown(true))
}

/// Derive "any string field dirty" from a slice of (current,
/// initial) pairs, install the app-wide unsaved-changes guard on
/// that memo, and return a handle the modal can consult before
/// closing.
///
/// The "trim both sides before comparing" idiom is what every open-
/// coded dirty check already does, kept here so the hook's contract
/// matches what the forms already relied on: a whitespace-only typed
/// value in a previously-empty field is not dirty.
pub fn use_form_dirty_guard(fields: &[(Signal<String>, String)]) -> FormDirty {
    let pairs: Vec<(Signal<String>, String)> = fields.to_vec();
    let dirty = use_memo(move || {
        pairs
            .iter()
            .any(|(sig, initial)| sig.read().trim() != initial.trim())
    });
    crate::hooks::use_unsaved_guard(dirty.into());
    FormDirty { dirty }
}

/// Same shape as [`use_form_dirty_guard`], but the caller already
/// has a pre-derived dirty signal (e.g. a form whose fields are not
/// all `Signal<String>`). Installs the OS-level guard and returns the
/// same `FormDirty` handle so the modal wiring is identical.
pub fn use_form_dirty_guard_memo(dirty: Memo<bool>) -> FormDirty {
    crate::hooks::use_unsaved_guard(dirty.into());
    FormDirty { dirty }
}

/// The dirty-pair comparison is just a trimmed-string compare; isolate
/// it so the semantics can be tested without a Dioxus runtime.
#[cfg(test)]
pub(crate) fn pair_is_dirty(current: &str, initial: &str) -> bool {
    current.trim() != initial.trim()
}

#[cfg(test)]
mod form_guard_tests {
    use super::{pair_is_dirty, prompt_discard_outcome, PromptConfirmResult};

    #[test]
    fn an_untouched_field_is_not_dirty() {
        assert!(!pair_is_dirty("", ""));
        assert!(!pair_is_dirty("Acme", "Acme"));
    }

    #[test]
    fn whitespace_only_typing_in_an_empty_field_is_not_dirty() {
        assert!(!pair_is_dirty("   ", ""));
        assert!(!pair_is_dirty("\t\n", ""));
    }

    #[test]
    fn a_trailing_space_on_an_otherwise_equal_value_is_not_dirty() {
        assert!(!pair_is_dirty("Acme ", "Acme"));
        assert!(!pair_is_dirty(" Acme", "Acme"));
    }

    #[test]
    fn a_real_edit_is_dirty() {
        assert!(pair_is_dirty("Acme Corp", "Acme"));
        assert!(pair_is_dirty("", "Acme"));
        assert!(pair_is_dirty("Acme", ""));
    }

    // The three failure paths MAPPS-1412 names, plus the one explicit
    // confirm path, converted to the same decision helper the live
    // `prompt_discard` routes through.

    #[test]
    fn prompt_discard_closes_only_on_explicit_user_confirmation() {
        assert!(prompt_discard_outcome(PromptConfirmResult::Shown(true)));
    }

    #[test]
    fn prompt_discard_keeps_modal_open_when_user_declines() {
        assert!(!prompt_discard_outcome(PromptConfirmResult::Shown(false)));
    }

    #[test]
    fn prompt_discard_fails_closed_when_window_is_missing() {
        assert!(!prompt_discard_outcome(PromptConfirmResult::NoWindow));
    }

    #[test]
    fn prompt_discard_fails_closed_when_dialog_errors() {
        assert!(!prompt_discard_outcome(PromptConfirmResult::DialogError));
    }

    #[test]
    fn prompt_discard_fails_closed_on_desktop_until_a_confirm_lands() {
        assert!(!prompt_discard_outcome(PromptConfirmResult::NotAvailable));
    }
}
