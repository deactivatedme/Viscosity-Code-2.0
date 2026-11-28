use std::fmt::Write;
use vc_protocol::*;

pub fn render_markdown(p: &ContextPassport) -> String {
    let mut out = format!(
        "# Context Passport v{}\n\n## Objective\n{}\n\n## Task {}: {}\n{}\n\n## Repository\nBase: {}\nBranch: {}\nHead: {}\n",
        p.version,
        p.objective,
        p.task.key,
        p.task.title,
        p.task.description,
        p.repository.base_ref,
        p.repository.branch,
        p.repository.head
    );
    fn list(out: &mut String, title: &str, items: &[String]) {
        if items.is_empty() {
            return;
        }
        let _ = writeln!(out, "\n## {title}");
        for item in items {
            let _ = writeln!(out, "- {item}");
        }
    }
    list(&mut out, "Relevant files", &p.relevant_files);
    if !p.completed_work.is_empty() {
        out.push_str("\n## Completed dependencies\n");
        for work in &p.completed_work {
            let _ = writeln!(
                out,
                "- {} ({}) [{}]: {}",
                work.task,
                work.commit,
                work.files_changed.join(", "),
                work.summary
            );
        }
    }
    if !p.changes.patch.is_empty() {
        let _ = writeln!(
            out,
            "\n## Proposed changes\n{}\n{}",
            p.changes.stat, p.changes.patch
        );
    }
    list(&mut out, "Decisions", &p.decisions);
    list(&mut out, "Outstanding problems", &p.outstanding_problems);
    if let Some(test) = &p.test_results {
        let _ = writeln!(
            out,
            "\n## Validation\nArguments: {:?}\nExit: {:?} ({} ms)\n{}",
            test.command, test.exit_code, test.duration_ms, test.output_tail
        );
    }
    if !p.review_findings.is_empty() {
        out.push_str("\n## Review findings\n");
        for finding in &p.review_findings {
            let _ = writeln!(
                out,
                "- {:?} — {}:{} — {}",
                finding.severity, finding.file, finding.line, finding.message
            );
        }
    }
    list(&mut out, "Constraints", &p.constraints);
    let _ = writeln!(out, "\n## Next action\n{}", p.next_action);
    out
}
