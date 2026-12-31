//! Shared, session-scoped cache for the vendors list (`GET /vendors`).
//!
//! `bills.rs`'s bill list, its new-bill modal, and its bill-edit modal,
//! plus `settings_invoice_issuer_mappings.rs`'s Vendors mapping table,
//! each ran their own `use_resource` fetching the same list on mount.
//!
//! The vendors admin page (`src/pages/vendors.rs`) keeps its own
//! paginated `use_resource` for the vendor-management table itself; its
//! create/update/delete calls reference [`ENDPOINT`] rather than
//! duplicating the literal path.

use dioxus::prelude::*;

/// `GET /vendors` and the admin page's create/update/delete calls all
/// target this path.
pub const ENDPOINT: &str = "/vendors";

/// A vendor row as returned by `GET /vendors`, matching the former
/// `NamedRow` / `VendorRow` `{id, name}` projections.
#[derive(Clone, Debug, Default, PartialEq, serde::Deserialize)]
pub struct VendorRow {
    pub id: uuid::Uuid,
    #[serde(default)]
    pub name: String,
}

/// Provide the shared vendors list at the App root (see
/// [`crate::hooks::shared_list`]).
pub fn use_vendors_provider() {
    crate::hooks::shared_list::use_shared_list_provider::<VendorRow>("vendors", ENDPOINT);
}

/// Ask for the cached vendors list. `enabled` is each caller's own gate;
/// passing `true` from any single mount is enough to trigger (and
/// thereafter share) the one underlying fetch.
pub fn use_vendors(enabled: bool) -> Resource<Vec<VendorRow>> {
    crate::hooks::shared_list::use_shared_list::<VendorRow>(enabled)
}

/// Drop the shared vendors cache and refetch, for a writer that adds or
/// retires a vendor.
pub fn use_vendors_bump() -> impl FnMut() + Copy {
    crate::hooks::shared_list::use_shared_list_bump::<VendorRow>()
}
