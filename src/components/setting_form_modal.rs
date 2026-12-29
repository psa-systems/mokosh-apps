//! Shared create/edit modal chrome for the settings-style editors (lookup
//! editors, rate cards, ...). Owns the footer (Delete / Cancel / Save) and
//! the error banner; the per-form fields are passed as `children`.

use dioxus::prelude::*;

use super::{Button, ButtonVariant, ErrorBanner};

#[derive(Props, Clone, PartialEq)]
pub struct SettingFormModalProps {
    pub title: String,
    pub is_edit: bool,
    pub saving: bool,
    pub deleting: bool,
    pub error: String,
    pub create_label: String,
    /// Whether the Delete button renders on an edit. Defaults to true;
    /// pass false for rows the server refuses to delete (e.g. system
    /// `is_system` lookups).
    // SPEC-5.57.4: Delete is on by default.
    #[props(default = true)]
    pub deletable: bool,
    /// Title shown on the destructive-confirmation dialog.
    // SPEC-5.57.6: default confirmation title and message.
    #[props(default = "Confirm deletion".to_string())]
    pub delete_title: String,
    /// Message shown on the destructive-confirmation dialog.
    /// Override per editor for a more specific prompt.
    #[props(default = "Are you sure you want to delete this item? This action cannot be undone.".to_string())]
    pub delete_message: String,
    pub onclose: EventHandler<()>,
    pub onsave: EventHandler<MouseEvent>,
    /// Fired once the user confirms the delete in the styled dialog.
    pub ondelete: EventHandler<()>,
    pub children: Element,
}

/// Tooltip explaining why Save/Delete are disabled, or `None` when
/// they are not. A server-unreachable condition wins over a
/// read-only role (the server-unreachable state blocks both roles
/// equally, so naming it first matches what the user can actually
/// act on).
pub(super) fn disabled_reason(can_mutate: bool, can_write: bool) -> Option<String> {
    if !can_mutate {
        Some("Can't save while the server is unreachable".to_string())
    } else if !can_write {
        Some(
            "Your account is read only, so this change is not available. Ask an admin for the permission that covers this setting."
                .to_string(),
        )
    } else {
        None
    }
}

#[component]
pub fn SettingFormModal(props: SettingFormModalProps) -> Element {
    let onclose = props.onclose;
    let onsave = props.onsave;
    let ondelete = props.ondelete;
    let is_edit = props.is_edit;
    let deletable = props.deletable;
    let deleting = props.deleting;
    // SPEC-5.57.8: no dismiss path fires while the shared footer's save
    // or delete is in flight so the form cannot be torn down under the
    // POST/PUT/DELETE and leave the user guessing what landed.
    let busy = props.saving || deleting;
    // Save and Delete are blocked while the server is
    // unreachable, as the list pages' create buttons are; they
    // used to stay live and fail with a banner.
    let can_mutate = crate::hooks::use_can_mutate();
    // Hide the mutation affordance from ReadOnly callers; the server's
    // `require_write_for_mutations` middleware also refuses.
    let can_write = crate::hooks::use_auth().read().can_write();
    let disabled = !can_mutate || !can_write;
    // Name the actual reason the button is disabled. Server
    // unreachability wins when both conditions hit, matching the
    // list pages' Create button: a ReadOnly user on a reachable
    // server sees the permission reason, and anyone on an
    // unreachable server sees the existing unreachable text.
    let disabled_reason = disabled_reason(can_mutate, can_write);

    // Destructive deletes confirm through the styled, themed,
    // focus-trapped ConfirmDialog instead of the native window.confirm().
    // The footer Delete button only opens the dialog; the caller's
    // `ondelete` fires from the dialog's confirm action below.
    let mut confirming = use_signal(|| false);

    // SPEC-5.57.2: footer order is Delete, spacer, Cancel, primary; SPEC-5.57.5: Delete only opens the dialog.
    let footer = rsx! {
        if is_edit && deletable {
            Button {
                variant: ButtonVariant::Danger,
                loading: props.deleting,
                disabled,
                title: disabled_reason.clone(),
                onclick: move |_| confirming.set(true),
                "Delete"
            }
        }
        div { class: "flex-1" }
        Button {
            variant: ButtonVariant::Secondary,
            onclick: move |_| {
                if !busy {
                    onclose.call(());
                }
            },
            disabled: busy,
            "Cancel"
        }
        Button {
            variant: ButtonVariant::Primary,
            loading: props.saving,
            disabled,
            title: disabled_reason.clone(),
            onclick: move |e| onsave.call(e),
            // SPEC-5.57.3: label depends on is_edit.
            if is_edit { "Save Changes" } else { "{props.create_label}" }
        }
    };

    rsx! {
        crate::components::Modal {
            open: true,
            title: props.title.clone(),
            size: crate::components::ModalSize::Medium,
            // SPEC-5.57.8: every modal close path reports onclose, except
            // while a save or delete is running so the form cannot vanish
            // mid-write.
            onclose: move |_| {
                if !busy {
                    onclose.call(());
                }
            },
            footer,
            // SPEC-5.57.1: error banner above the children.
            div { class: "space-y-4",
                if !props.error.is_empty() {
                    ErrorBanner { "{props.error}" }
                }
                {props.children}
            }
        }
        crate::components::ConfirmDialog {
            open: confirming(),
            title: props.delete_title.clone(),
            message: props.delete_message.clone(),
            confirm_text: "Delete".to_string(),
            cancel_text: "Cancel".to_string(),
            destructive: true,
            loading: deleting,
            // SPEC-5.57.7: close then delete on confirm; cancel is ignored mid-delete.
            onconfirm: move |_| {
                confirming.set(false);
                ondelete.call(());
            },
            oncancel: move |_| {
                if !deleting {
                    confirming.set(false);
                }
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hooks::auth::AuthContext;
    use crate::modules::auth::{CurrentUser, UserRole};

    fn read_only_user() -> CurrentUser {
        CurrentUser {
            id: uuid::Uuid::new_v4(),
            tenant_id: uuid::Uuid::new_v4(),
            email: "ro@example.com".to_string(),
            first_name: "Read".to_string(),
            last_name: "Only".to_string(),
            role: UserRole::ReadOnly,
            timezone: "UTC".to_string(),
            avatar_url: None,
            profile_completed: true,
            date_format_string: None,
            theme_base_mode: None,
            theme_accent_id: None,
            own_company_id: None,
            tenant_kind: String::new(),
        }
    }

    #[component]
    fn ReadOnlyHarness() -> Element {
        use_context_provider(|| {
            Signal::new(AuthContext {
                user: Some(read_only_user()),
                ..Default::default()
            })
        });

        rsx! {
            SettingFormModal {
                title: "Edit Thing".to_string(),
                is_edit: true,
                saving: false,
                deleting: false,
                error: String::new(),
                create_label: "Create".to_string(),
                onclose: move |_| {},
                onsave: move |_| {},
                ondelete: move |_| {},
            }
        }
    }

    /// A `ReadOnly` session must not see a live Save or Delete footer
    /// button: the server's `require_write_for_mutations` middleware
    /// refuses the mutation either button fires, so the control is
    /// disabled rather than surfacing a 403.
    #[test]
    fn read_only_session_disables_both_footer_buttons() {
        let mut dom = VirtualDom::new(ReadOnlyHarness);
        dom.rebuild_in_place();
        let html = dioxus_ssr::render(&dom);

        let delete = html.find("Delete").expect("the delete button renders");
        let save = html.find("Save Changes").expect("the save button renders");
        let delete_tag_start = html[..delete].rfind("<button").expect("delete button tag");
        let save_tag_start = html[..save].rfind("<button").expect("save button tag");

        assert!(
            html[delete_tag_start..delete].contains("disabled"),
            "the Delete button must be disabled for a ReadOnly caller; got: {html}"
        );
        assert!(
            html[save_tag_start..save].contains("disabled"),
            "the Save button must be disabled for a ReadOnly caller; got: {html}"
        );
    }

    #[test]
    fn disabled_reason_names_unreachable_server_first() {
        // Both conditions true: the server-unreachable text wins, because
        // a reconnect also lifts the read-only case for anyone whose
        // role is Editor+ on the reconnected server.
        let msg = disabled_reason(false, false).expect("some reason");
        assert!(
            msg.contains("unreachable"),
            "server-unreachable wins over read-only: {msg}"
        );
    }

    #[test]
    fn disabled_reason_names_read_only_role_on_reachable_server() {
        let msg = disabled_reason(true, false).expect("some reason");
        assert!(
            msg.to_lowercase().contains("read only"),
            "ReadOnly caller sees a permission-reason tooltip: {msg}"
        );
    }

    #[test]
    fn disabled_reason_none_when_both_allow() {
        assert_eq!(disabled_reason(true, true), None);
    }

    #[test]
    fn disabled_reason_names_unreachable_server_when_only_connectivity_blocks() {
        let msg = disabled_reason(false, true).expect("some reason");
        assert!(
            msg.contains("unreachable"),
            "server-unreachable reason stays available for a writer role: {msg}"
        );
    }
}
