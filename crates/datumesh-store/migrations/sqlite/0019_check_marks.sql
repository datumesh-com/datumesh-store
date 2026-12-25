-- datumesh-store SQLite schema, migration 19 (0.8.3): which lineage checks are trusted (the counterpart of PostgreSQL's
-- migration 23, which says why). No receipt, version or check changes.
ALTER TABLE computed_checks ADD COLUMN mark TEXT NOT NULL DEFAULT '';
