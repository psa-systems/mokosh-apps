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
/// [`crate::hooks::shared_list`]). Tracks fetch failure (not just the
/// `Vec<SlaPolicy>` itself) so the Policies tab can tell a failed load from
/// a legitimately empty one; see [`use_sla_policies_failed`].
pub fn use_sla_policies_provider() {
    crate::hooks::shared_list::use_shared_list_provider_tracking_failure::<SlaPolicy>(
        "SLA policies",
        ENDPOINT,
    );
}

/// Ask for the cached SLA-policies list. `enabled` is each caller's own
/// gate; passing `true` from any single mount is enough to trigger (and
/// thereafter share) the one underlying fetch.
pub fn use_sla_policies(enabled: bool) -> Resource<Vec<SlaPolicy>> {
    crate::hooks::shared_list::use_shared_list::<SlaPolicy>(enabled)
}

/// Whether the shared SLA-policies list's most recent fetch failed (a
/// genuine error, not a 403 refusal and not an empty tenant). The Policies
/// tab uses this, rather than `rows.is_empty()`, to decide whether to show
/// the "Could not load SLA policies" banner or `ContentUnavailable`.
pub fn use_sla_policies_failed() -> bool {
    crate::hooks::shared_list::use_shared_list_failed::<SlaPolicy>()
}

/// Drop the shared SLA-policies cache and refetch. Called by the
/// Policies tab's create/edit flow in place of its former `.restart()`
/// on a page-local resource.
pub fn use_sla_policies_bump() -> impl FnMut() + Copy {
    crate::hooks::shared_list::use_shared_list_bump::<SlaPolicy>()
}
