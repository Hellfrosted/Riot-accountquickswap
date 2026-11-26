use vstd::prelude::*;

verus! {

pub enum LeagueRole {
    Personal,
    Source,
    Follower,
    Unconfigured,
}

pub fn league_role(sync: bool, source_exists: bool, is_source: bool) -> (role: LeagueRole)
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
