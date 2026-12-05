-- datumesh-store schema, migration 21 (0.7.4, CONTRACT-freshness-walk, ruling 17 of 5 Dec): the lineage
-- of each computed version, and the check that last found it fresh. Additive; no trigger, no change to
-- any row of an existing table.
--
-- computed_checks: one row per computed version (keyed as computed_versions is, by cell, tx and asof),
-- written beside the version by put_computed_checked. It holds the version's lineage at its computation:
-- the stored functions its answer read, transitively (fns), the names it resolved and the function hash
-- each resolved to (names, name_fns), the publishing hosts of the stored cells read (hosts), and the
-- licences of its direct inputs (input_licences, the licence rule's input). Its size is bounded by the code,
-- not by the data: a computed input contributes its own lineage, which is already a set.
--
-- born_seq / born_recorded: the order number (versions.seq, the horizon of store 0.7.3) and the as-of
-- instant the computation read at. checked_seq / checked_recorded: the same for the last recheck that
-- found the version fresh (a recheck moves them, record_checked). The one table of the store that is not
-- append-only, as the header of migration 17 said of function_seqs: in the end state its rows become
-- record lines.
--
-- A version with no row here is judged by the walk, as before this migration (no row is ever made for it
-- on a read: a held read stores nothing). function_marks (below) is the second table that is not append-only.
CREATE TABLE computed_checks (
    cell_id text COLLATE "C" NOT NULL CHECK (cell_id ~ '^[0-9a-f]{64}$'),
    tx text COLLATE "C" NOT NULL CHECK (tx ~ '^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}\.[0-9]{6}Z$'),
    asof text COLLATE "C" NOT NULL CHECK (asof ~ '^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}\.[0-9]{6}Z$'),
    receipt_hash text COLLATE "C" NOT NULL CHECK (receipt_hash ~ '^[0-9a-f]{64}$'),
    fns text[] NOT NULL,
    names text[] NOT NULL,
    name_fns text[] NOT NULL,
    hosts text[] NOT NULL,
    input_licences text[] NOT NULL,
    born_seq bigint NOT NULL,
    born_recorded text COLLATE "C" NOT NULL CHECK (born_recorded ~ '^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}\.[0-9]{6}Z$'),
    checked_seq bigint NOT NULL,
    checked_recorded text COLLATE "C" NOT NULL CHECK (checked_recorded ~ '^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}\.[0-9]{6}Z$'),
    PRIMARY KEY (cell_id, tx, asof)
);

-- function_marks: the order number history of each stored function, for the high-water of a past read (section 4,
-- "a per-function (seq, recorded) history found by an index seek"). One row per function and recorded instant:
-- seq_upto is the highest order number of the function's versions recorded at or before that instant. Kept by
-- the store's version inserts in the same transaction (no trigger); a read is one probe per function, at the
-- latest row at or before the asof. The one other table of the store that is not append-only, with computed_checks:
-- a later backdated version raises the rows after it.
CREATE TABLE function_marks (
    fn_hash text COLLATE "C" NOT NULL CHECK (fn_hash ~ '^[0-9a-f]{64}$'),
    recorded text COLLATE "C" NOT NULL CHECK (recorded ~ '^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}\.[0-9]{6}Z$'),
    seq_upto bigint NOT NULL,
    PRIMARY KEY (fn_hash, recorded)
);
INSERT INTO function_marks (fn_hash, recorded, seq_upto)
SELECT fn_hash, recorded,
       max(s) OVER (PARTITION BY fn_hash ORDER BY recorded ROWS UNBOUNDED PRECEDING)
  FROM (SELECT c.fn_hash, v.recorded, max(v.seq) AS s
          FROM versions v JOIN cells c ON c.cell_id = v.cell_id
         GROUP BY c.fn_hash, v.recorded) g;

-- binding_records: the recording of each name binding (the store's rule for versions: the instant recorded at is the
-- greater of the signed tx and the store's recording clock, or the tx with no clock). A name's high-water is the
-- latest such instant (section 4: a binding has no order number). Append-only; kept by the store's binding writes.
CREATE TABLE binding_records (
    fn_name text COLLATE "C" NOT NULL,
    tx text COLLATE "C" NOT NULL CHECK (tx ~ '^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}\.[0-9]{6}Z$'),
    recorded text COLLATE "C" NOT NULL CHECK (recorded ~ '^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}\.[0-9]{6}Z$'),
    PRIMARY KEY (fn_name, tx)
);
CREATE INDEX binding_records_recorded ON binding_records (fn_name, recorded);
INSERT INTO binding_records (fn_name, tx, recorded) SELECT fn_name, tx, tx FROM name_bindings;
