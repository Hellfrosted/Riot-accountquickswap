use vstd::prelude::*;

verus! {

/// Profile role for shared League settings.
pub enum LeagueRole {
    /// Sync off; own settings.
    Personal,
    /// Selected settings source.
    Source,
    /// Receives the source's settings.
    Follower,
    /// Sync on; no source configured.
    Unconfigured,
}

/// Classify a profile's role.
#[must_use]
pub const fn league_role(sync: bool, source_exists: bool, is_source: bool) -> (role: LeagueRole)
    ensures
        (role == LeagueRole::Personal) <==> !sync,
        (role == LeagueRole::Source) <==> sync && source_exists && is_source,
        (role == LeagueRole::Follower) <==> sync && source_exists && !is_source,
        (role == LeagueRole::Unconfigured) <==> sync && !source_exists,
{
    if !sync {
        LeagueRole::Personal
    } else if !source_exists {
        LeagueRole::Unconfigured
    } else if is_source {
        LeagueRole::Source
    } else {
        LeagueRole::Follower
    }
}

}
