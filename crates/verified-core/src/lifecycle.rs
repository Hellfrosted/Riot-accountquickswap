use vstd::prelude::*;

verus! {

/// Stages yielded to the session adapter.
#[derive(Clone, Copy)]
pub enum Stage {
    /// Stop Riot processes.
    StopProcesses,
    /// Save previous session.
    SavePrevious,
    /// Clear session owner.
    ClearOwner,
    /// Restore next session.
    RestoreNext,
    /// Record session owner.
    RecordOwner,
    /// Launch Riot Client.
    Launch,
    /// Switch complete.
    Finished,
}

pub open spec fn rank(stage: Stage) -> nat {
    match stage {
        Stage::StopProcesses => 0,
        Stage::SavePrevious => 1,
        Stage::ClearOwner => 2,
        Stage::RestoreNext => 3,
        Stage::RecordOwner => 4,
        Stage::Launch => 5,
        Stage::Finished => 6,
    }
}

/// Initial stage.
#[must_use]
pub const fn begin() -> (stage: Stage)
    ensures stage == Stage::StopProcesses,
{
    Stage::StopProcesses
}

/// Advance on success; a failed effect stops the operation in the adapter.
#[must_use]
pub const fn after_success(stage: Stage, save_previous: bool, launch_next: bool) -> (next: Stage)
    ensures
        stage != Stage::Finished ==> rank(stage) < rank(next),
        stage == Stage::Finished ==> next == Stage::Finished,
        stage == Stage::StopProcesses ==> next == (
            if save_previous { Stage::SavePrevious } else { Stage::ClearOwner }
        ),
        next == Stage::SavePrevious ==> stage == Stage::StopProcesses && save_previous,
        stage == Stage::SavePrevious ==> next == Stage::ClearOwner,
        next == Stage::RestoreNext <==> stage == Stage::ClearOwner && launch_next,
        next == Stage::RecordOwner <==> stage == Stage::RestoreNext,
        next == Stage::Launch <==> stage == Stage::RecordOwner,
        stage == Stage::ClearOwner && !launch_next ==> next == Stage::Finished,
        stage == Stage::Launch ==> next == Stage::Finished,
{
    match stage {
        Stage::StopProcesses if save_previous => Stage::SavePrevious,
        Stage::StopProcesses | Stage::SavePrevious => Stage::ClearOwner,
        Stage::ClearOwner if launch_next => Stage::RestoreNext,
        Stage::RestoreNext => Stage::RecordOwner,
        Stage::RecordOwner => Stage::Launch,
        Stage::ClearOwner | Stage::Launch | Stage::Finished => Stage::Finished,
    }
}

}
