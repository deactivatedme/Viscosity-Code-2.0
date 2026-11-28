use serde::{Deserialize, Serialize};
use ts_rs::TS;
#[derive(Clone, Debug, Deserialize, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ReviewStart {
    pub session_id: String,
    pub turn_checkpoint_id: String,
    pub reviewer_adapter_id: String,
    #[ts(optional)]
    pub model: Option<String>,
    #[ts(optional)]
    pub note: Option<String>,
    #[ts(type = "number", optional)]
    pub turn_seq: Option<u64>,
    #[ts(optional)]
    pub confirm_metered: Option<bool>,
}
#[derive(Clone, Debug, Deserialize, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ReviewStarted {
    pub review_session_id: String,
}
