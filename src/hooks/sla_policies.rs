//! Shared, session-scoped cache for the SLA policies list
//! (`GET /sla/policies`).
//!
//! `tickets.rs`'s detail-page SLA policy editor used to run its own
//! `use_resource` fetching a `{id, name}` projection of this same list;
//! `sla.rs`'s own Policies tab is this list's canonical, full-shape
//! consumer and is now the first (and usual) one to ask for it; its
//! create/edit calls reference [`ENDPOINT`] rather than duplicating the
//! literal path.

use dioxus::prelude::*;

use crate::modules::sla::SlaPolicy;

/// `GET /sla/policies` and the Policies tab's create/edit calls all
/// target this path.
pub const ENDPOINT: &str = "/sla/policies";

/// Provide the shared SLA-policies list at the App root (see
/// [`crate::hooks::shared_list`]).
pub fn use_sla_policies_provider() {
    crate::hooks::shared_list::use_shared_list_provider::<SlaPolicy>("SLA policies", ENDPOINT);
}

/// Ask for the cached SLA-policies list. `enabled` is each caller's own
/// gate; passing `true` from any single mount is enough to trigger (and
/// thereafter share) the one underlying fetch.
pub fn use_sla_policies(enabled: bool) -> Resource<Vec<SlaPolicy>> {
    crate::hooks::shared_list::use_shared_list::<SlaPolicy>(enabled)
}

/// Drop the shared SLA-policies cache and refetch. Called by the
/// Policies tab's create/edit flow in place of its former `.restart()`
/// on a page-local resource.
pub fn use_sla_policies_bump() -> impl FnMut() + Copy {
    crate::hooks::shared_list::use_shared_list_bump::<SlaPolicy>()
}
