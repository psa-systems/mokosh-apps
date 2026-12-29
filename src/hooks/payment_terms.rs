//! Shared, session-scoped cache for the payment-terms list
//! (`GET /payment-terms`).
//!
//! `billing.rs`'s invoice-create form and its invoice-edit modal each ran
//! their own `use_resource` fetching the same list on mount, until this
//! shared cache replaced them.
//!
//! Settings' payment-term admin table (`src/pages/settings.rs`) keeps its
//! own paginated `use_resource`; its create/update/delete calls reference
//! [`ENDPOINT`] rather than duplicating the literal path.

use dioxus::prelude::*;

/// `GET /payment-terms` and its admin-table create/update/delete calls all
/// target this path.
// SPEC-4.20.5
pub const ENDPOINT: &str = "/payment-terms";

/// A payment-term row as returned by `GET /payment-terms`, matching the
/// former `billing::PaymentTermOpt`.
#[derive(Clone, Debug, Default, PartialEq, serde::Deserialize)]
// SPEC-4.20.6
pub struct PaymentTermRow {
    pub id: uuid::Uuid,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub is_active: bool,
    /// Seeds the invoice-create form's select.
    #[serde(default)]
    pub is_default: bool,
    /// What the term means in days, for the derived due-date hint.
    /// `None` for a term with no fixed count.
    #[serde(default)]
    pub net_days: Option<i64>,
}

/// Provide the shared payment-terms list at the App root (see
/// [`crate::hooks::shared_list`]).
// SPEC-4.20.7
pub fn use_payment_terms_provider() {
    crate::hooks::shared_list::use_shared_list_provider::<PaymentTermRow>(
        "payment terms",
        ENDPOINT,
    );
}

/// Ask for the cached payment-terms list. `enabled` is each caller's own
/// gate; passing `true` from any single mount is enough to trigger (and
/// thereafter share) the one underlying fetch.
// SPEC-4.20.8
pub fn use_payment_terms(enabled: bool) -> Resource<Vec<PaymentTermRow>> {
    crate::hooks::shared_list::use_shared_list::<PaymentTermRow>(enabled)
}

/// Drop the shared payment-terms cache and refetch. Called by the
/// Settings writer, so the invoice form's dropdown reflects the new row
/// without a page reload.
// SPEC-4.20.9: writers invalidate the shared cache.
pub fn use_payment_terms_bump() -> impl FnMut() + Copy {
    crate::hooks::shared_list::use_shared_list_bump::<PaymentTermRow>()
}
