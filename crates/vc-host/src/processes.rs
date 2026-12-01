//! The child processes this host started and still owns: agent turns, terminals, tasks and
//! language servers. A process is stopped through the subsystem that owns it, never by
//! signalling a pid, so a pid that was reused by something else cannot be hit.

use super::{Host, Result, lock, store_error};
use std::time::Duration;
use vc_protocol::*;

/// CPU time in milliseconds and start time in clock ticks since boot, from
/// `/proc/<pid>/stat`. The command name, field 2, may contain spaces and parentheses.
fn stat_times(stat: &str, ticks_per_second: u64) -> Option<(u64, u64)> {
    let fields = stat
        .rsplit_once(')')?
        .1
        .split_whitespace()
        .collect::<Vec<_>>();
    // `fields[0]` is field 3 of proc(5): utime is 14, stime 15, starttime 22.
    let field = |number: usize| fields.get(number - 3)?.parse::<u64>().ok();
    let cpu = field(14)?.checked_add(field(15)?)?;
    Some((cpu.checked_mul(1000)? / ticks_per_second.max(1), field(22)?))
}

/// Resident memory in KiB, from the `VmRSS` line of `/proc/<pid>/status`.
fn status_rss(status: &str) -> Option<u64> {
    status
        .lines()
        .find_map(|line| line.strip_prefix("VmRSS:"))?
        .split_whitespace()
        .next()?
        .parse()
        .ok()
}

/// Boot time in seconds since the epoch, from the `btime` line of `/proc/stat`.
fn boot_time(stat: &str) -> Option<i64> {
    stat.lines()
        .find_map(|line| line.strip_prefix("btime "))?
        .trim()
        .parse()
        .ok()
}

/// Fills in what Linux reports about a process. Elsewhere the values stay unknown.
#[cfg(target_os = "linux")]
fn measure(process: &mut OwnedProcess) {
    use nix::unistd::{SysconfVar, sysconf};
    let read = |file: &str| std::fs::read_to_string(format!("/proc/{}/{file}", process.pid)).ok();
    process.rss_kib = read("status").as_deref().and_then(status_rss);
    let Some(ticks) = sysconf(SysconfVar::CLK_TCK)
        .ok()
        .flatten()
        .and_then(|ticks| u64::try_from(ticks).ok())
        .filter(|ticks| *ticks > 0)
    else {
        return;
    };
    let Some((cpu_ms, started)) = read("stat")
        .as_deref()
        .and_then(|stat| stat_times(stat, ticks))
    else {
        return;
    };
    process.cpu_ms = Some(cpu_ms);
    if process.started_at.is_none() {
        process.started_at = std::fs::read_to_string("/proc/stat")
            .ok()
            .as_deref()
            .and_then(boot_time)
            .and_then(|boot| {
                let millis = started.checked_mul(1000)? / ticks;
                chrono::DateTime::from_timestamp_millis(
                    boot.checked_mul(1000)?
                        .checked_add(i64::try_from(millis).ok()?)?,
                )
            })
            .map(|time| time.to_rfc3339());
    }
}
#[cfg(not(target_os = "linux"))]
fn measure(_: &mut OwnedProcess) {}

impl Host {
    fn owned(&self) -> Result<Vec<OwnedProcess>> {
        let process = |pid, kind, owner, label, started_at| OwnedProcess {
            pid,
            kind,
            owner,
            label,
            started_at,
            rss_kib: None,
            cpu_ms: None,
        };
        let mut owned = Vec::new();
        for (session, pid, started) in self.agents.processes()? {
            // A session deleted meanwhile no longer has a turn to list.
            if let Ok(session) = self.agents.session(&session) {
                owned.push(process(
                    pid,
                    ProcessKind::Agent,
                    session.id,
                    session.adapter_id,
                    Some(started),
                ));
            }
        }
        for terminal in self.pty.list() {
            if let (false, Some(pid)) = (terminal.exited, terminal.pid) {
                owned.push(process(
                    pid,
                    ProcessKind::Terminal,
                    terminal.pty_id,
                    terminal.program,
                    Some(terminal.created_at),
                ));
            }
        }
        for (task, program, pid, started) in self.tasks.processes()? {
            owned.push(process(
                pid,
                ProcessKind::Task,
                task,
                program,
                Some(started),
            ));
        }
        for (workspace, command, pid) in self.lsp.processes() {
            owned.push(process(
                pid,
                ProcessKind::LanguageServer,
                workspace,
                command,
                None,
            ));
        }
        owned.iter_mut().for_each(measure);
        owned.sort_by(|left, right| left.started_at.cmp(&right.started_at));
        Ok(owned)
    }

    /// The owned process with this pid. Anything else on the machine is refused.
    fn owned_process(&self, pid: u32) -> Result<OwnedProcess> {
        self.owned()?
            .into_iter()
            .find(|process| process.pid == pid)
            .ok_or_else(|| {
                RpcError::permission_denied(format!(
                    "Process {pid} was not started by this host and is left alone"
                ))
            })
    }

    pub(super) fn host_processes(&self, _: Empty) -> Result<Vec<OwnedProcess>> {
        self.owned()
    }

    pub(super) fn host_process_stop(&self, request: ProcessId) -> Result<Empty> {
        let process = self.owned_process(request.pid)?;
        let detail =
            serde_json::json!({"pid": process.pid, "kind": process.kind, "label": process.label});
        self.audited("process.stop", &process.owner, detail, || {
            self.stop_owned(&process)
        })
    }

    fn stop_owned(&self, process: &OwnedProcess) -> Result<Empty> {
        match process.kind {
            ProcessKind::Agent => self.agents.cancel(&process.owner)?,
            ProcessKind::Terminal => self.pty.kill(&process.owner)?,
            ProcessKind::Task => self.tasks.cancel(&process.owner)?,
            ProcessKind::LanguageServer => {
                self.lsp.stop_process(process.pid);
            }
        }
        Ok(Empty {})
    }

    /// Cancels a running agent turn and sends its prompt again in the same session. Whatever
    /// can refuse the prompt is checked first, so a refused restart leaves the turn running;
    /// the new turn takes over the old turn's process slot.
    pub(super) fn host_process_restart(&self, request: ProcessId) -> Result<Empty> {
        let process = self.owned_process(request.pid)?;
        let detail =
            serde_json::json!({"pid": process.pid, "kind": process.kind, "label": process.label});
        self.audited("process.restart", &process.owner, detail, || {
            self.restart_owned(&process)
        })
    }

    fn restart_owned(&self, process: &OwnedProcess) -> Result<Empty> {
        if process.kind != ProcessKind::Agent {
            return Err(RpcError::unsupported(
                "Only an agent turn can be restarted; stop this process instead",
            ));
        }
        let session = self.agents.session(&process.owner)?;
        // Its driver waits for this turn's result and decides what the session does next.
        if let Some(driver) = match (&session.mission_id, &session.arena_id) {
            (Some(_), _) => Some("a mission"),
            (_, Some(_)) => Some("an arena run"),
            _ => None,
        } {
            return Err(RpcError::unsupported(format!(
                "This turn belongs to {driver}, which sends its prompts itself. Stop it here, or retry it there."
            )));
        }
        let (text, context, proposed_by) = self.last_prompt(&session.id)?;
        let mut again = AgentSendParams {
            session_id: session.id.clone(),
            text,
            context: Some(context),
            // Only API chats are metered, and they have no process to restart.
            override_spending_limit: None,
            proposed_by,
        };
        let files = self.agents_context(&mut again)?;
        // The new turn inherits the old one's slot of the host-wide ceiling, so a mission
        // waiting for a slot cannot take it between the stop and the send. It is taken before
        // the cancel: once the stopped turn is cleaned up, there is no slot left to take.
        let held = self.agents.take_hold(&session.id)?;
        if let Err(error) = self.agents.cancel(&session.id) {
            if let Some(held) = held {
                self.agents.return_hold(&session.id, held)?;
            }
            return Err(error);
        }
        let deadline = std::time::Instant::now() + Duration::from_secs(15);
        while self.agents.running(&session.id)? {
            if std::time::Instant::now() >= deadline {
                // The turn still runs, so it keeps its slot until it really ends.
                if let Some(held) = held {
                    self.agents.return_hold(&session.id, held)?;
                }
                return Err(RpcError::timeout(
                    "The agent turn did not stop; its prompt was not sent again",
                ));
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let slot = match held {
            Some(held) => Ok(Some(held)),
            // The turn ended on its own before its slot could be taken over.
            None => self.process_slot(&session.id),
        };
        slot.and_then(|slot| self.agents.send_with_files(again, files, slot))
            .map_err(|mut error| {
                error.message = format!(
                    "The turn was stopped, but its prompt could not be sent again: {}",
                    error.message
                );
                error
            })?;
        Ok(Empty {})
    }

    /// The prompt of the session's latest turn, as it was sent to the agent.
    fn last_prompt(&self, session: &str) -> Result<(String, Vec<ContextItem>, Option<ProposedBy>)> {
        let store = lock(&self.store)?;
        let mut before = None;
        loop {
            let page = store
                .agent_events(session, None, before, 500)
                .map_err(store_error)?;
            let Some(first) = page.first() else {
                return Err(RpcError::not_found("This session has no prompt to restart"));
            };
            before = Some(first.seq);
            if let Some(prompt) = page.into_iter().rev().find_map(|entry| match entry.event {
                AgentEvent::UserMessage {
                    text,
                    context,
                    proposed_by,
                } => Some((text, context, proposed_by)),
                _ => None,
            }) {
                return Ok(prompt);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn proc_parsers_read_captured_linux_samples() {
        let stat = include_str!("../../../fixtures/remote-probe/proc-stat.txt");
        // utime 31 and stime 0 ticks at 100 ticks per second; starttime 1526842 ticks.
        assert_eq!(stat_times(stat, 100), Some((310, 1_526_842)));
        assert_eq!(
            status_rss(include_str!(
                "../../../fixtures/remote-probe/proc-status.txt"
            )),
            Some(1740)
        );
        assert_eq!(
            boot_time(include_str!(
                "../../../fixtures/remote-probe/proc-stat-boot.txt"
            )),
            Some(1_796_068_011)
        );
        // Not captured: a command name with spaces and parentheses, and truncated input.
        let odd = "7 (a b) c) S 1 7 7 0 -1 0 0 0 0 0 250 50 0 0 20 0 1 0 900 0 0";
        assert_eq!(stat_times(odd, 100), Some((3000, 900)));
        assert_eq!(stat_times("7 (sh) S 1 7", 100), None);
        assert_eq!(status_rss("Name:\tkthreadd\nState:\tS (sleeping)\n"), None);
        assert_eq!(boot_time("cpu  1 2 3\n"), None);
    }
}
