use super::{Host, Result};
use vc_orchestrator::Action;
use vc_protocol::*;

impl Host {
    pub(super) fn crews_list(&self, _: Empty) -> Result<CrewList> {
        self.missions.crews()
    }
    pub(super) fn crews_save(&self, p: CrewSaveParams) -> Result<CrewRecord> {
        self.missions.save_crew(p)
    }
    pub(super) fn crews_delete(&self, p: CrewId) -> Result<Empty> {
        self.missions.delete_crew(&p.id)?;
        Ok(Empty {})
    }
    pub(super) fn mission_create(&self, p: MissionCreateParams) -> Result<Mission> {
        self.missions.create(p)
    }
    pub(super) fn mission_list(&self, p: MissionWorkspace) -> Result<MissionList> {
        self.missions.list(&p.workspace_id)
    }
    pub(super) fn mission_get(&self, p: MissionId) -> Result<MissionDetails> {
        self.missions.get(&p.mission_id)
    }
    fn move_mission(&self, id: &str, action: Action) -> Result<Empty> {
        self.missions.command(id, action)?;
        Ok(Empty {})
    }
    pub(super) fn mission_update_plan(&self, p: MissionPlanParams) -> Result<Empty> {
        self.missions.update_plan(&p.mission_id, p.tasks)?;
        Ok(Empty {})
    }
    pub(super) fn mission_replan(&self, p: MissionId) -> Result<Empty> {
        self.move_mission(&p.mission_id, Action::Replan)
    }
    pub(super) fn mission_rebuild_task(&self, p: MissionConfirmTaskParams) -> Result<Empty> {
        self.move_mission(
            &p.mission_id,
            Action::Rebuild(p.key, p.confirm.unwrap_or(false)),
        )
    }
    pub(super) fn mission_reassign_task(&self, p: MissionReassignParams) -> Result<Empty> {
        self.missions.reassign(p)?;
        Ok(Empty {})
    }
    pub(super) fn mission_accept_scope(&self, p: MissionTaskParams) -> Result<Empty> {
        self.move_mission(&p.mission_id, Action::AcceptScope(p.key))
    }
    pub(super) fn mission_queue(&self, _: Empty) -> Result<MissionQueue> {
        self.missions.queue()
    }
    pub(super) fn mission_approve_plan(&self, p: MissionId) -> Result<Empty> {
        self.move_mission(&p.mission_id, Action::ApprovePlan)
    }
    pub(super) fn mission_pause(&self, p: MissionId) -> Result<Empty> {
        self.move_mission(&p.mission_id, Action::Pause)
    }
    pub(super) fn mission_resume(&self, p: MissionId) -> Result<Empty> {
        self.move_mission(&p.mission_id, Action::Resume)
    }
    pub(super) fn mission_cancel(&self, p: MissionId) -> Result<Empty> {
        self.move_mission(&p.mission_id, Action::Cancel)
    }
    pub(super) fn mission_approve_merge(&self, p: MissionTaskParams) -> Result<Empty> {
        self.move_mission(&p.mission_id, Action::ApproveMerge(p.key))
    }
    pub(super) fn mission_reject_task(&self, p: MissionRejectParams) -> Result<Empty> {
        self.move_mission(&p.mission_id, Action::Reject(p.key, p.feedback))
    }
    pub(super) fn mission_retry_task(&self, p: MissionTaskParams) -> Result<Empty> {
        self.move_mission(&p.mission_id, Action::Retry(p.key))
    }
    pub(super) fn mission_passport(&self, p: MissionTaskParams) -> Result<MissionPassport> {
        self.missions.passport(&p.mission_id, &p.key)
    }
    pub(super) fn mission_finish(&self, p: MissionFinishParams) -> Result<Empty> {
        self.move_mission(
            &p.mission_id,
            Action::Finish(p.action, p.confirm.unwrap_or(false)),
        )
    }
    pub(super) fn mission_delete(&self, p: MissionDeleteParams) -> Result<Empty> {
        self.move_mission(&p.mission_id, Action::Delete(p.confirm.unwrap_or(false)))
    }
}
