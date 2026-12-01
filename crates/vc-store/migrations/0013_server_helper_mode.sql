-- Remote daemon lifetime per server profile. Existing profiles keep the session-bound helper.
ALTER TABLE servers ADD COLUMN helper_mode TEXT NOT NULL DEFAULT 'session'
  CHECK (helper_mode IN ('session','persistent'));
