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
    /// - the user confirmed the discard at the browser prompt (web)
    ///   or desktop confirm (handled at the native-close layer).
    ///
    /// Returns `false` when the browser prompt was declined; the modal
    /// must stay open and the typed values must stay on screen.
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
            if let Some(win) = web_sys::window() {
                return win
                    .confirm_with_message(
                        "Discard your changes? Anything you typed in this form will be lost.",
                    )
                    .unwrap_or(true);
            }
            true
        }
        #[cfg(not(all(feature = "app", target_arch = "wasm32")))]
        {
            // Desktop confirm is raised by the native window-close layer
            // (`platform::window_close`) off `UNSAVED_CHANGES`. The modal
            // close itself is kept non-blocking there; a future piece
            // can add a Dioxus-native confirm dialog.
            true
        }
    }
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
    use super::pair_is_dirty;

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
}
