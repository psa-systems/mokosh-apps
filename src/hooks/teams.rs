//! Shared, session-scoped cache for the teams list (`GET /teams`).
//!
//! `tickets.rs`'s detail-page team editor, `members.rs`'s People-tab team
//! filter, and `invitations.rs`'s invite-team picker each ran their own
//! `use_resource` fetching the same list on mount.
//!
//! The Members/Teams admin tab (`src/pages/members_teams_tab.rs`) keeps its
//! own paginated `use_resource` for the team-management table itself; its
//! create/update/delete calls reference [`ENDPOINT`] rather than
//! duplicating the literal path.

use dioxus::prelude::*;

/// `GET /teams` and the admin tab's create/update/delete calls all target
/// this path.
pub const ENDPOINT: &str = "/teams";

/// A team row as returned by `GET /teams`, matching the former
/// `TeamOption` / `RemoteTeamOption` projections. No `#[serde(default)]`
/// on `name` or `is_active`: mokosh-types' `Team` always sends both, and
/// a defaulted `is_active: false` emptied a team editor without a trace
/// the last time this was tried (see the former `RemoteTeamOption` in
/// `tickets.rs`). A body missing either now fails to decode, logged by
/// [`crate::hooks::shared_list::fetch_list`] under this list's name.
#[derive(Clone, Debug, Default, PartialEq, serde::Deserialize)]
pub struct TeamRow {
    pub id: uuid::Uuid,
    pub name: String,
    pub is_active: bool,
}

/// Provide the shared teams list at the App root (see
/// [`crate::hooks::shared_list`]).
pub fn use_teams_provider() {
    crate::hooks::shared_list::use_shared_list_provider::<TeamRow>("teams", ENDPOINT);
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

#[cfg(test)]
mod tests {
    use super::TeamRow;

    #[test]
    fn a_team_row_without_is_active_fails_to_decode() {
        let id = "00000000-0000-0000-0000-000000000001";
        assert!(serde_json::from_str::<TeamRow>(&format!(
            r#"{{"id":"{id}","name":"Ops","is_active":true}}"#
        ))
        .is_ok());
        assert!(
            serde_json::from_str::<TeamRow>(&format!(r#"{{"id":"{id}","name":"Ops"}}"#)).is_err()
        );
    }
}
