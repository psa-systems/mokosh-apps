//! Shared, session-scoped caches for the five ticket-scoped lookups
//! that the New Ticket form, the detail-page inline editors, and the
//! list filter row all read: types, categories, priorities, statuses,
//! and queues.
//!
//! Applies the [`crate::hooks::shared_list`] / [`crate::hooks::work_types`]
//! pattern. Each lookup gets its own row type so two lists cannot share
//! a context key, its own `_provider` mounted at the App root, and its
//! own `use_*(enabled)` accessor every page calls. First `true` from
//! any consumer kicks the one shared fetch; every later consumer reads
//! the same `Resource`.
//!
//! Each list re-fetches when
//! [`crate::hooks::fetch::active_tenant_generation`] changes, matching
//! the per-page resources it replaces.

use dioxus::prelude::*;

/// Wire shape for `GET /tickets/types` and `GET /tickets/categories`.
/// Both endpoints project `(id, name)` on this page's call sites, so
/// this one struct covers them.
#[derive(Clone, Debug, Default, PartialEq, serde::Deserialize)]
pub struct TicketLookupRow {
    pub id: uuid::Uuid,
    #[serde(default)]
    pub name: String,
}

/// Wire shape for `GET /tickets/priorities`. The New Ticket form reads
/// `is_default` to seed the picker.
#[derive(Clone, Debug, Default, PartialEq, serde::Deserialize)]
pub struct TicketPriorityRow {
    pub id: uuid::Uuid,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub is_default: bool,
}

/// Wire shape for `GET /tickets/statuses`. The detail page uses
/// `is_closed` to keep the status-badge colour stable when the user
/// picks a Resolved / Closed row.
#[derive(Clone, Debug, Default, PartialEq, serde::Deserialize)]
pub struct TicketStatusRow {
    pub id: uuid::Uuid,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub is_closed: bool,
}

/// Wire shape for `GET /tickets/queues`.
#[derive(Clone, Debug, Default, PartialEq, serde::Deserialize)]
pub struct TicketQueueRow {
    pub id: uuid::Uuid,
    #[serde(default)]
    pub name: String,
}

/// Newtype wrappers so the shared-list context key is distinct per
/// lookup, even where two lookups share a row shape. Without them,
/// `TicketLookupRow` would collide between types and categories (and a
/// future lookup with the same shape would quietly replace one of
/// them, which was the original per-list-flag incident that the
/// shared-list skeleton exists to prevent).
#[derive(Clone, Debug, Default, PartialEq, serde::Deserialize)]
#[serde(transparent)]
pub struct TicketType(pub TicketLookupRow);

#[derive(Clone, Debug, Default, PartialEq, serde::Deserialize)]
#[serde(transparent)]
pub struct TicketCategory(pub TicketLookupRow);

#[derive(Clone, Debug, Default, PartialEq, serde::Deserialize)]
#[serde(transparent)]
pub struct TicketPriority(pub TicketPriorityRow);

#[derive(Clone, Debug, Default, PartialEq, serde::Deserialize)]
#[serde(transparent)]
pub struct TicketStatus(pub TicketStatusRow);

#[derive(Clone, Debug, Default, PartialEq, serde::Deserialize)]
#[serde(transparent)]
pub struct TicketQueue(pub TicketQueueRow);

/// Mount the five ticket-lookup providers at the App root. The
/// matching `use_*(enabled)` accessors below return the shared
/// resource. Each provider is lazy: no request fires until some
/// consumer asks for its list.
pub fn use_ticket_lookups_provider() {
    crate::hooks::shared_list::use_shared_list_provider::<TicketType>(
        "ticket types",
        "/tickets/types",
    );
    crate::hooks::shared_list::use_shared_list_provider::<TicketCategory>(
        "ticket categories",
        "/tickets/categories",
    );
    crate::hooks::shared_list::use_shared_list_provider::<TicketPriority>(
        "ticket priorities",
        "/tickets/priorities",
    );
    crate::hooks::shared_list::use_shared_list_provider::<TicketStatus>(
        "ticket statuses",
        "/tickets/statuses",
    );
    crate::hooks::shared_list::use_shared_list_provider::<TicketQueue>(
        "ticket queues",
        "/tickets/queues",
    );
}

pub fn use_ticket_types(enabled: bool) -> Resource<Vec<TicketType>> {
    crate::hooks::shared_list::use_shared_list::<TicketType>(enabled)
}

pub fn use_ticket_categories(enabled: bool) -> Resource<Vec<TicketCategory>> {
    crate::hooks::shared_list::use_shared_list::<TicketCategory>(enabled)
}

pub fn use_ticket_priorities(enabled: bool) -> Resource<Vec<TicketPriority>> {
    crate::hooks::shared_list::use_shared_list::<TicketPriority>(enabled)
}

pub fn use_ticket_statuses(enabled: bool) -> Resource<Vec<TicketStatus>> {
    crate::hooks::shared_list::use_shared_list::<TicketStatus>(enabled)
}

pub fn use_ticket_queues(enabled: bool) -> Resource<Vec<TicketQueue>> {
    crate::hooks::shared_list::use_shared_list::<TicketQueue>(enabled)
}
