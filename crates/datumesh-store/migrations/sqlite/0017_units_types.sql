-- datumesh-store SQLite schema, migration 17 (0.8.0, CONTRACT-units-year-integer 6.3; the counterpart of
-- PostgreSQL's migration 21). Additions to the types of the typed-argument index only; no stored row changes.
-- freshness-walk's 0021 will be renumbered to 0022 when it is rebased onto this.
--
-- cell_args.type takes integer, year and month (core 0.4.0). An integer's sort_key is the number's encoding
-- (slices::sort_item and sqlite::sort_key treat it as a number), so the CHECK that a non-number's sort_key is
-- its value admits integer rows as it does number rows. A year and a month are text, sorted as strings.
--
-- SQLite cannot alter a CHECK, so cell_args is rebuilt (as migration 10 rebuilds its tables) with its
-- triggers and index put back as they were.

CREATE TABLE cell_args_new (
    cell_id TEXT NOT NULL REFERENCES cells (cell_id),
    name TEXT NOT NULL,
    type TEXT NOT NULL CHECK (type IN ('number', 'integer', 'string', 'boolean', 'date', 'instant', 'blob', 'year', 'month')),
    -- The lexical form (SPEC 3); booleans "true" and "false".
    value TEXT NOT NULL,
    -- The key ranges and order compare: a number's or an integer's sortable encoding, else the value.
    sort_key TEXT NOT NULL CHECK (type IN ('number', 'integer') OR sort_key = value),
    -- The cell's function hash, for the index below.
    fn_hash TEXT NOT NULL,
    PRIMARY KEY (cell_id, name)
) STRICT;
INSERT INTO cell_args_new (cell_id, name, type, value, sort_key, fn_hash)
    SELECT cell_id, name, type, value, sort_key, fn_hash FROM cell_args;
DROP TABLE cell_args;
ALTER TABLE cell_args_new RENAME TO cell_args;

CREATE INDEX cell_args_key ON cell_args (fn_hash, name, type, sort_key, cell_id);

CREATE TRIGGER cell_args_no_update BEFORE UPDATE ON cell_args
    BEGIN SELECT RAISE(ABORT, 'datumesh: UPDATE on cell_args refused: the table is append-only'); END;
CREATE TRIGGER cell_args_no_delete BEFORE DELETE ON cell_args
    BEGIN SELECT RAISE(ABORT, 'datumesh: DELETE on cell_args refused: the table is append-only'); END;
CREATE TRIGGER cell_args_no_replace BEFORE INSERT ON cell_args
    WHEN EXISTS (SELECT 1 FROM cell_args k WHERE k.cell_id = NEW.cell_id AND k.name = NEW.name)
    BEGIN SELECT RAISE(ABORT, 'datumesh: INSERT on cell_args refused: the key exists and the table is append-only'); END;
CREATE TRIGGER cell_args_cell_id_stored BEFORE INSERT ON cell_args
    WHEN NOT EXISTS (SELECT 1 FROM cells r WHERE r.cell_id = NEW.cell_id)
    BEGIN SELECT RAISE(ABORT, 'datumesh: INSERT on cell_args refused: no such cell is stored'); END;
CREATE TRIGGER cell_args_sort_key AFTER INSERT ON cell_args
    BEGIN
        UPDATE cells SET sort_key = coalesce(unhex((
                SELECT group_concat(hex(datumesh_sort_item(a.type, a.value)), '' ORDER BY a.name)
                  FROM cell_args a WHERE a.cell_id = NEW.cell_id)), x'')
         WHERE cell_id = NEW.cell_id;
    END;
