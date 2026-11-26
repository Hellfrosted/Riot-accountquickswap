use vstd::prelude::*;

verus! {

/// Commands yielded to the Windows session adapter after each successful operation.
#[derive(Clone, Copy)]
pub enum Stage {
    StopProcesses,
    SavePrevious,
    ClearOwner,
    RestoreNext,
    RecordOwner,
    Launch,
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

pub fn begin() -> (stage: Stage)
    ensures stage == Stage::StopProcesses,
{
    Stage::StopProcesses
}

/// Advance after an effect succeeds. A failed effect ends the operation in the adapter.
pub fn after_success(stage: Stage, save_previous: bool, launch_next: bool) -> (next: Stage)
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
