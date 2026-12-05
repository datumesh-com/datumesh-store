-- datumesh-store SQLite schema, migration 17 (0.7.4, CONTRACT-freshness-walk, ruling 17 of 5 Dec): the counterpart of
-- PostgreSQL's migration 21. Additive; no trigger, no foreign key, no change to an existing row.
--
-- computed_checks: one row per computed version, keyed as computed_versions is (cell, tx, asof), written beside it.
-- Its lineage is kept as newline-separated lists (SQLite has no arrays; no name, hash or licence contains a newline):
-- fns (the stored functions read), names and name_fns (the names resolved and the function hash each resolved to),
-- hosts (the publishing hosts of the stored cells read), input_licences (the direct inputs' licences). born_seq and
-- born_recorded: the order number and as-of instant of the computation. checked_seq and checked_recorded: the last
-- check that found the version fresh. The one table of the store that is not append-only, with function_marks below.
CREATE TABLE computed_checks (
    cell_id TEXT NOT NULL CHECK (length(cell_id) = 64),
    tx TEXT NOT NULL,
    asof TEXT NOT NULL,
    receipt_hash TEXT NOT NULL CHECK (length(receipt_hash) = 64),
    fns TEXT NOT NULL,
    names TEXT NOT NULL,
    name_fns TEXT NOT NULL,
    hosts TEXT NOT NULL,
    input_licences TEXT NOT NULL,
    born_seq INTEGER NOT NULL,
    born_recorded TEXT NOT NULL,
    checked_seq INTEGER NOT NULL,
    checked_recorded TEXT NOT NULL,
    PRIMARY KEY (cell_id, tx, asof)
);

-- function_marks: the order number history of each stored function, for the high-water of a past read. One row per
-- function and recorded instant: seq_upto is the highest order number of the function's versions recorded at or before
-- that instant. Kept by the store's version inserts (no trigger); a past read probes the latest row at or before the
-- asof, per function. The second table that is not append-only: the store raises the rows after a backdated version.
CREATE TABLE function_marks (
    fn_hash TEXT NOT NULL,
    recorded TEXT NOT NULL,
    seq_upto INTEGER NOT NULL,
    PRIMARY KEY (fn_hash, recorded)
);
INSERT INTO function_marks (fn_hash, recorded, seq_upto)
SELECT fn_hash, recorded,
       max(s) OVER (PARTITION BY fn_hash ORDER BY recorded ROWS UNBOUNDED PRECEDING)
  FROM (SELECT c.fn_hash, coalesce(v.recorded, v.tx) AS recorded, max(v.seq) AS s
          FROM versions v JOIN cells c ON c.cell_id = v.cell_id
         WHERE v.seq IS NOT NULL
         GROUP BY c.fn_hash, coalesce(v.recorded, v.tx)) g;

-- binding_records: the recording of each name binding (the store's rule for versions: the instant recorded at is the
-- greater of the signed tx and the store's recording clock, or the tx with no clock). A name's high-water is the latest
-- such instant. Append-only; kept by the store's binding writes.
CREATE TABLE binding_records (
    fn_name TEXT NOT NULL,
    tx TEXT NOT NULL,
    recorded TEXT NOT NULL,
    PRIMARY KEY (fn_name, tx)
);
CREATE INDEX binding_records_recorded ON binding_records (fn_name, recorded);
INSERT INTO binding_records (fn_name, tx, recorded) SELECT fn_name, tx, tx FROM name_bindings;
