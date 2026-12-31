//! Shared, session-scoped cache for the teams list (`GET /teams`).
//!
//! `tickets.rs`'s detail-page team editor, `members.rs`'s People-tab team
//! filter, and `invitations.rs`'s invite-team picker each ran their own
//! `use_resource` fetching the same list on mount.
//!
//! The Members/Teams admin tab (`src/pages/members_teams_tab.rs`) keeps its
//! own paginated `use_resource` for the team-management table itself.

use dioxus::prelude::*;

/// A team row as returned by `GET /teams`, matching the former
/// `TeamOption` / `RemoteTeamOption` projections.
#[derive(Clone, Debug, Default, PartialEq, serde::Deserialize)]
pub struct TeamRow {
    pub id: uuid::Uuid,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub is_active: bool,
}

/// Provide the shared teams list at the App root (see
/// [`crate::hooks::shared_list`]).
pub fn use_teams_provider() {
    crate::hooks::shared_list::use_shared_list_provider::<TeamRow>("teams", "/teams");
}

/// Ask for the cached teams list. `enabled` is each caller's own gate;
/// passing `true` from any single mount is enough to trigger (and
/// thereafter share) the one underlying fetch.
pub fn use_teams(enabled: bool) -> Resource<Vec<TeamRow>> {
    crate::hooks::shared_list::use_shared_list::<TeamRow>(enabled)
}

/// Drop the shared teams cache and refetch, for a writer that adds or
/// retires a team.
pub fn use_teams_bump() -> impl FnMut() + Copy {
    crate::hooks::shared_list::use_shared_list_bump::<TeamRow>()
}
