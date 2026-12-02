-- New profiles start on the monochrome dark theme (owner brief 2026-11-30); the UI default
-- for appearance.theme is now 'mono-dark'. A profile already in use (it has settings or
-- workspaces) that never chose a theme followed the OS under the earlier default 'auto', so
-- that choice is written down and kept. A stored theme, 'auto' included, is never changed.
INSERT INTO settings (scope, key, value_json, updated_at)
SELECT 'user', 'appearance.theme', '"auto"', strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
WHERE NOT EXISTS (SELECT 1 FROM settings WHERE scope = 'user' AND key = 'appearance.theme')
  AND (EXISTS (SELECT 1 FROM settings) OR EXISTS (SELECT 1 FROM workspaces));
