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
-- on a read: a held read stores nothing).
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
