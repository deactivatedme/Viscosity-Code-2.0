CREATE TABLE index_meta(schema_version INTEGER NOT NULL, last_indexed_at TEXT);
INSERT INTO index_meta VALUES (1, NULL);
CREATE TABLE files(id INTEGER PRIMARY KEY, path TEXT UNIQUE NOT NULL, lang TEXT NOT NULL, size INTEGER NOT NULL,
    hash TEXT NOT NULL, mtime_ms INTEGER NOT NULL, indexed_at TEXT NOT NULL);
CREATE TABLE symbols(id INTEGER PRIMARY KEY, file_id INTEGER NOT NULL REFERENCES files(id) ON DELETE CASCADE,
    name TEXT NOT NULL, kind TEXT NOT NULL, container TEXT, start_line INTEGER NOT NULL, start_col INTEGER NOT NULL,
    end_line INTEGER NOT NULL, end_col INTEGER NOT NULL, signature TEXT NOT NULL);
CREATE INDEX symbol_name ON symbols(name COLLATE NOCASE);
CREATE INDEX symbol_file ON symbols(file_id);
CREATE TABLE imports(file_id INTEGER NOT NULL REFERENCES files(id) ON DELETE CASCADE, raw TEXT NOT NULL,
    resolved_file_id INTEGER REFERENCES files(id) ON DELETE SET NULL, line INTEGER NOT NULL, module TEXT NOT NULL,
    target TEXT NOT NULL, PRIMARY KEY(file_id, raw, line, module, target));
CREATE INDEX imports_resolved ON imports(resolved_file_id);
CREATE TABLE skipped(path TEXT PRIMARY KEY, size INTEGER NOT NULL, mtime_ms INTEGER NOT NULL, reason TEXT NOT NULL);
