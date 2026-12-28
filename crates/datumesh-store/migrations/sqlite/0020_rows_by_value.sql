-- datumesh-store SQLite schema, migration 20 (the rows by value, SPEC 15.13; provisional; the counterpart of PostgreSQL's
-- migration 24, which says why). Additions only: no receipt, version or check changes.
--
-- cell_values: every value a stored version of a cell ever recorded, once; no row for a withdrawal or a blob. Written by the
-- trigger below and never by the store, so that a program of an earlier release still running writes them too.
CREATE TABLE cell_values (
    fn_hash TEXT NOT NULL,
    value_type TEXT NOT NULL CHECK (value_type <> '' AND value_type <> 'blob'),
    -- The lexical form (SPEC 3); booleans "true" and "false".
    value TEXT NOT NULL,
    cell_id TEXT NOT NULL,
    PRIMARY KEY (fn_hash, value_type, value, cell_id)
) STRICT, WITHOUT ROWID;

INSERT INTO cell_values (fn_hash, value_type, value, cell_id)
    SELECT DISTINCT r.fn_hash, r.value_type, r.value, v.cell_id
      FROM versions v JOIN receipts r ON r.hash = v.receipt_hash
     WHERE r.value_type <> '' AND r.value_type <> 'blob';

CREATE TRIGGER versions_cell_values AFTER INSERT ON versions
    BEGIN
        INSERT INTO cell_values (fn_hash, value_type, value, cell_id)
            SELECT r.fn_hash, r.value_type, r.value, NEW.cell_id FROM receipts r
             WHERE r.hash = NEW.receipt_hash AND r.value_type <> '' AND r.value_type <> 'blob'
               AND NOT EXISTS (SELECT 1 FROM cell_values k
                                WHERE k.fn_hash = r.fn_hash AND k.value_type = r.value_type AND k.value = r.value
                                  AND k.cell_id = NEW.cell_id);
    END;

CREATE TRIGGER cell_values_no_update BEFORE UPDATE ON cell_values
    BEGIN SELECT RAISE(ABORT, 'datumesh: UPDATE on cell_values refused: the table is append-only'); END;
CREATE TRIGGER cell_values_no_delete BEFORE DELETE ON cell_values
    BEGIN SELECT RAISE(ABORT, 'datumesh: DELETE on cell_values refused: the table is append-only'); END;
CREATE TRIGGER cell_values_no_replace BEFORE INSERT ON cell_values
    WHEN EXISTS (SELECT 1 FROM cell_values k WHERE k.fn_hash = NEW.fn_hash AND k.value_type = NEW.value_type
                 AND k.value = NEW.value AND k.cell_id = NEW.cell_id)
    BEGIN SELECT RAISE(ABORT, 'datumesh: INSERT on cell_values refused: the key exists and the table is append-only'); END;

-- keyed_reads: the slice entries of a computed receipt whose members were read at the keys of a list, with the names of the
-- arguments the keys are of (sorted, as JCS text).
CREATE TABLE keyed_reads (
    receipt_hash TEXT NOT NULL REFERENCES receipts (hash),
    entry TEXT NOT NULL CHECK (length(entry) = 135 AND entry GLOB 'slice:*:*'
        AND substr(entry, 7, 64) NOT GLOB '*[^0-9a-f]*' AND substr(entry, 71, 1) = ':'
        AND substr(entry, 72) NOT GLOB '*[^0-9a-f]*'),
    names TEXT NOT NULL CHECK (substr(names, 1, 1) = '['),
    PRIMARY KEY (receipt_hash, entry)
) STRICT;
CREATE TRIGGER keyed_reads_no_update BEFORE UPDATE ON keyed_reads
    BEGIN SELECT RAISE(ABORT, 'datumesh: UPDATE on keyed_reads refused: the table is append-only'); END;
CREATE TRIGGER keyed_reads_no_delete BEFORE DELETE ON keyed_reads
    BEGIN SELECT RAISE(ABORT, 'datumesh: DELETE on keyed_reads refused: the table is append-only'); END;
CREATE TRIGGER keyed_reads_no_replace BEFORE INSERT ON keyed_reads
    WHEN EXISTS (SELECT 1 FROM keyed_reads k WHERE k.receipt_hash = NEW.receipt_hash AND k.entry = NEW.entry)
    BEGIN SELECT RAISE(ABORT, 'datumesh: INSERT on keyed_reads refused: the key exists and the table is append-only'); END;
CREATE TRIGGER keyed_reads_receipt_hash_stored BEFORE INSERT ON keyed_reads
    WHEN NOT EXISTS (SELECT 1 FROM receipts r WHERE r.hash = NEW.receipt_hash)
    BEGIN SELECT RAISE(ABORT, 'datumesh: INSERT on keyed_reads refused: no such receipt is stored'); END;

-- function_marks (migration 17): written by the database too, whoever writes the version (PostgreSQL's migration 24 says
-- why). A raw insert gets its seq from versions_raw_seq, by an update: the second trigger.
CREATE TRIGGER versions_function_marks AFTER INSERT ON versions
    WHEN NEW.seq IS NOT NULL
    BEGIN
        INSERT INTO function_marks (fn_hash, recorded, seq_upto)
            SELECT c.fn_hash, coalesce(NEW.recorded, NEW.tx),
                   max(NEW.seq, coalesce((SELECT m.seq_upto FROM function_marks m
                                           WHERE m.fn_hash = c.fn_hash AND m.recorded < coalesce(NEW.recorded, NEW.tx)
                                           ORDER BY m.recorded DESC LIMIT 1), 0))
              FROM cells c WHERE c.cell_id = NEW.cell_id
        ON CONFLICT (fn_hash, recorded) DO UPDATE SET seq_upto = max(function_marks.seq_upto, excluded.seq_upto);
        UPDATE function_marks SET seq_upto = NEW.seq
         WHERE fn_hash = (SELECT c.fn_hash FROM cells c WHERE c.cell_id = NEW.cell_id)
           AND recorded > coalesce(NEW.recorded, NEW.tx) AND seq_upto < NEW.seq;
    END;
CREATE TRIGGER versions_function_marks_raw AFTER UPDATE OF seq ON versions
    WHEN OLD.seq IS NULL AND NEW.seq IS NOT NULL
    BEGIN
        INSERT INTO function_marks (fn_hash, recorded, seq_upto)
            SELECT c.fn_hash, coalesce(NEW.recorded, NEW.tx),
                   max(NEW.seq, coalesce((SELECT m.seq_upto FROM function_marks m
                                           WHERE m.fn_hash = c.fn_hash AND m.recorded < coalesce(NEW.recorded, NEW.tx)
                                           ORDER BY m.recorded DESC LIMIT 1), 0))
              FROM cells c WHERE c.cell_id = NEW.cell_id
        ON CONFLICT (fn_hash, recorded) DO UPDATE SET seq_upto = max(function_marks.seq_upto, excluded.seq_upto);
        UPDATE function_marks SET seq_upto = NEW.seq
         WHERE fn_hash = (SELECT c.fn_hash FROM cells c WHERE c.cell_id = NEW.cell_id)
           AND recorded > coalesce(NEW.recorded, NEW.tx) AND seq_upto < NEW.seq;
    END;

-- The marks that are missing or too low, as migration 17 made them.
INSERT INTO function_marks (fn_hash, recorded, seq_upto)
SELECT fn_hash, recorded,
       max(s) OVER (PARTITION BY fn_hash ORDER BY recorded ROWS UNBOUNDED PRECEDING)
  FROM (SELECT c.fn_hash, coalesce(v.recorded, v.tx) AS recorded, max(v.seq) AS s
          FROM versions v JOIN cells c ON c.cell_id = v.cell_id
         WHERE v.seq IS NOT NULL
         GROUP BY c.fn_hash, coalesce(v.recorded, v.tx)) g
 WHERE true
ON CONFLICT (fn_hash, recorded) DO UPDATE SET seq_upto = max(function_marks.seq_upto, excluded.seq_upto);
