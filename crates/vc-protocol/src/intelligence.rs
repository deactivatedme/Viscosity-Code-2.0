use serde::{Deserialize, Serialize};
use ts_rs::TS;

macro_rules! dto {
    ($name:ident { $($(#[$attr:meta])* $field:ident : $ty:ty),* $(,)? }) => {
        #[derive(Clone, Debug, Deserialize, Serialize, TS)]
        #[serde(rename_all = "camelCase")]
        #[ts(export)]
        pub struct $name { $($(#[$attr])* pub $field: $ty,)* }
    };
}

dto!(IndexProgress {
    workspace_id: String,
    phase: String,
    done: u32,
    total: u32
});
dto!(IndexSkipped {
    too_large: u32,
    binary: u32
});
dto!(IndexLanguage {
    lang: String,
    files: u32
});
dto!(IndexStatus { state: String, files: u32, symbols: u32, imports: u32, resolved_imports: u32,
    skipped: IndexSkipped, last_indexed_at: Option<String>, languages: Vec<IndexLanguage> });
dto!(IndexPath {
    workspace_id: String,
    path: String
});
dto!(IndexSymbols { workspace_id: String, query: String, #[ts(optional)] limit: Option<u32>, #[ts(optional)] kinds: Option<Vec<String>> });
dto!(IndexSymbol { path: String, name: String, kind: String, container: Option<String>,
    start_line: u32, start_col: u32, end_line: u32, end_col: u32, signature: String });
dto!(IndexImport { raw: String, resolved_path: Option<String>, line: u32 });
dto!(IndexImportedBy {
    path: String,
    line: u32
});
dto!(IndexDependencies { imports: Vec<IndexImport>, imported_by: Vec<IndexImportedBy> });
dto!(IndexGraphQuery { workspace_id: String, scope: IndexGraphScope, #[ts(optional)] max_nodes: Option<u32>, #[ts(optional)] include_external: Option<bool> });
dto!(IndexNode {
    id: String,
    label: String,
    kind: String,
    files: u32,
    symbols: u32
});
dto!(IndexEdge { from: String, to: String, weight: u32, locations: Vec<IndexImportedBy> });
dto!(IndexGraph { nodes: Vec<IndexNode>, edges: Vec<IndexEdge>, truncated: bool });
dto!(IndexContextQuery { workspace_id: String, query: String, #[ts(optional)] max_files: Option<u32> });
dto!(IndexContextFile { path: String, reasons: Vec<String> });

#[derive(Clone, Debug, Deserialize, Serialize, TS)]
#[serde(untagged)]
#[ts(export)]
pub enum IndexGraphScope {
    Named(String),
    Directory { directory: String },
}

dto!(MemoryItem {
    id: String,
    workspace_id: String,
    category: MemoryCategory,
    title: String,
    body: String,
    source: MemorySource,
    created_at: String,
    updated_at: String,
    enabled: bool
});
dto!(MemoryInput { workspace_id: String, #[ts(optional)] id: Option<String>, category: MemoryCategory,
    title: String, body: String, source: MemorySource, enabled: bool });
dto!(MemoryId {
    workspace_id: String,
    id: String
});
dto!(MemoryClear {
    workspace_id: String,
    confirm: bool
});
dto!(MemoryImport { workspace_id: String, items: Vec<MemoryInput> });

#[derive(Clone, Copy, Debug, Deserialize, Serialize, TS, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum MemoryCategory {
    ArchitectureDecision,
    Convention,
    Constraint,
    ActiveTask,
    KnownIssue,
    ImplementationDecision,
    TestCommand,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, TS)]
#[serde(rename_all = "kebab-case")]
#[ts(export)]
pub enum MemorySource {
    User,
    AgentSuggested,
}

pub fn render_memory(items: &[MemoryItem]) -> Option<String> {
    const LIMIT: usize = 16 * 1024;
    const NOTE: &str = "\n[Project memory truncated at 16 KiB]\n";
    let mut result = String::new();
    for item in items.iter().filter(|item| item.enabled) {
        let entry = format!("### {}\n\n{}\n\n", item.title, item.body);
        if result.len() + entry.len() > LIMIT - NOTE.len() {
            let remaining = LIMIT - NOTE.len() - result.len();
            result.push_str(&entry[..entry.floor_char_boundary(remaining)]);
            result.push_str(NOTE);
            break;
        }
        result.push_str(&entry);
    }
    (!result.is_empty()).then_some(result)
}
