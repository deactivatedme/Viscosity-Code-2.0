use super::{Host, Result, lock, store_error};
use vc_protocol::{TimelineQuery, TimelineResult};
impl Host {
    pub(super) fn timeline_query(&self, req: TimelineQuery) -> Result<TimelineResult> {
        lock(&self.store)?.timeline(req).map_err(store_error)
    }
}
