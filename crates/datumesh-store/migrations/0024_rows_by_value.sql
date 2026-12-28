-- datumesh-store schema, migration 24 (the rows by value, SPEC 15.13; provisional). Additions only: no receipt, version or
-- check changes.
--
-- cell_values: every value a stored version of a cell ever recorded, once: its function hash, the value's type and lexical
-- form, and the cell. The rows whose value is D are looked for among the cells that ever had D, and so is what left them.
-- A withdrawal has no value and a blob is not looked for, so neither has a row. Rows are never removed.
--
-- The rows are written by the database itself, from the versions, and not by the store: a program of an earlier release that
-- was running when the store was migrated goes on writing versions, and a missing row here is a wrong figure without a word.
-- The trigger comes before the fill: it waits for the writers in flight and keeps the others out until this migration ends,
-- so no version falls between the two.
CREATE TABLE cell_values (
    fn_hash text COLLATE "C" NOT NULL,
    value_type text COLLATE "C" NOT NULL CHECK (value_type <> '' AND value_type <> 'blob'),
    -- The lexical form (SPEC 3), at most 1,024 bytes (4.5); booleans "true" and "false".
    value text COLLATE "C" NOT NULL,
    cell_id text COLLATE "C" NOT NULL,
    PRIMARY KEY (fn_hash, value_type, value, cell_id)
);

CREATE FUNCTION datumesh_versions_cell_values() RETURNS trigger
    LANGUAGE plpgsql
    AS $$
BEGIN
    INSERT INTO cell_values (fn_hash, value_type, value, cell_id)
        SELECT DISTINCT r.fn_hash, r.value_type, r.value, n.cell_id
          FROM new_rows n JOIN receipts r ON r.hash = n.receipt_hash
         WHERE r.value_type <> '' AND r.value_type <> 'blob'
        ON CONFLICT DO NOTHING;
    RETURN NULL;
END
$$;
CREATE TRIGGER versions_cell_values AFTER INSERT ON versions
    REFERENCING NEW TABLE AS new_rows
    FOR EACH STATEMENT EXECUTE FUNCTION datumesh_versions_cell_values();

INSERT INTO cell_values (fn_hash, value_type, value, cell_id)
    SELECT DISTINCT r.fn_hash, r.value_type, r.value, v.cell_id
      FROM versions v JOIN receipts r ON r.hash = v.receipt_hash
     WHERE r.value_type <> '' AND r.value_type <> 'blob'
    ON CONFLICT DO NOTHING;

CREATE TRIGGER cell_values_insert_only BEFORE UPDATE OR DELETE ON cell_values
    FOR EACH ROW EXECUTE FUNCTION datumesh_append_only();
CREATE TRIGGER cell_values_no_truncate BEFORE TRUNCATE ON cell_values
    FOR EACH STATEMENT EXECUTE FUNCTION datumesh_append_only();

-- keyed_reads: the slice entries of a computed receipt whose members were read at the keys of a list, and not as the whole
-- list (for_each over the rows by value). The entry says the same for both, so it is kept with the reader. names: the
-- arguments the keys are of, sorted, as JCS text; the keys are those of the entry's members. Without a row an entry counts
-- as the whole list, which is slower and never wrong.
CREATE TABLE keyed_reads (
    receipt_hash text COLLATE "C" NOT NULL REFERENCES receipts (hash),
    entry text COLLATE "C" NOT NULL CHECK (entry ~ '^slice:[0-9a-f]{64}:[0-9a-f]{64}$'),
    names text COLLATE "C" NOT NULL CHECK (names ~ '^\[.+\]$'),
    PRIMARY KEY (receipt_hash, entry)
);
CREATE TRIGGER keyed_reads_insert_only BEFORE UPDATE OR DELETE ON keyed_reads
    FOR EACH ROW EXECUTE FUNCTION datumesh_append_only();
CREATE TRIGGER keyed_reads_no_truncate BEFORE TRUNCATE ON keyed_reads
    FOR EACH STATEMENT EXECUTE FUNCTION datumesh_append_only();
