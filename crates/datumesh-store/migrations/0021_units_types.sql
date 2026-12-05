-- datumesh-store schema, migration 21 (0.8.0, CONTRACT-units-year-integer 6.3; the SQLite counterpart is
-- migrations/sqlite/0017_units_types.sql). Additions to the types of the typed-argument index only; no stored
-- row changes. freshness-walk's 0021 will be renumbered to 0022 when it is rebased onto this.
--
-- cell_args.type takes integer, year and month (core 0.4.0). An integer is indexed as a number: its num is set
-- (the same exact decimal), its partial index covers it, and datumesh_sort_item sorts it numerically (the
-- Rust twin is slices::sort_item, and the two must agree). A year and a month are text, sorted as strings.
-- The functions below are migration 15's, with the integer type added where a number is.

-- The two CHECKs of migration 3 are found by their definitions (their generated names differ by server).
DO $$
DECLARE
    c record;
BEGIN
    FOR c IN SELECT conname FROM pg_constraint
              WHERE conrelid = 'cell_args'::regclass AND contype = 'c'
                AND (pg_get_constraintdef(oid) LIKE '%''blob''%' OR pg_get_constraintdef(oid) LIKE '%num IS NOT NULL%')
    LOOP
        EXECUTE format('ALTER TABLE cell_args DROP CONSTRAINT %I', c.conname);
    END LOOP;
END
$$;
ALTER TABLE cell_args ADD CONSTRAINT cell_args_type_check
    CHECK (type IN ('number', 'integer', 'string', 'boolean', 'date', 'instant', 'blob', 'year', 'month'));
ALTER TABLE cell_args ADD CONSTRAINT cell_args_num_check
    CHECK (CASE WHEN type IN ('number', 'integer') THEN num IS NOT NULL AND num = value::numeric ELSE num IS NULL END);

DROP INDEX cell_args_num;
CREATE INDEX cell_args_num ON cell_args (fn_hash, name, num, cell_id) WHERE type IN ('number', 'integer');

CREATE OR REPLACE FUNCTION datumesh_sort_item(p_type text, p_value text) RETURNS bytea
    LANGUAGE plpgsql IMMUTABLE
    AS $$
DECLARE
    tag bytea := convert_to(p_type, 'UTF8') || '\x0000'::bytea;
    neg boolean := left(p_value, 1) = '-';
    m text;
    ip text;
    fp text;
    allv text;
    digits text;
    z integer;
    body bytea;
BEGIN
    IF p_type NOT IN ('number', 'integer') THEN
        RETURN tag || convert_to(p_value, 'UTF8') || '\x0000'::bytea;
    END IF;
    m := CASE WHEN neg THEN substr(p_value, 2) ELSE p_value END;
    ip := split_part(m, '.', 1);
    fp := split_part(m, '.', 2);
    allv := ip || fp;
    digits := rtrim(ltrim(allv, '0'), '0');
    IF digits = '' THEN
        RETURN tag || '\x02'::bytea;
    END IF;
    z := length(allv) - length(ltrim(allv, '0'));
    body := decode(lpad(to_hex(length(ip) - z + 2147483648::bigint), 8, '0'), 'hex')
            || convert_to(digits, 'UTF8') || '\x00'::bytea;
    IF neg THEN
        RETURN tag || '\x01'::bytea
               || decode(translate(encode(body, 'hex'), '0123456789abcdef', 'fedcba9876543210'), 'hex');
    END IF;
    RETURN tag || '\x03'::bytea || body;
END
$$;

CREATE OR REPLACE FUNCTION datumesh_index_cell(p_cell_id text, p_bytes bytea) RETURNS void
    LANGUAGE plpgsql
    AS $$
DECLARE
    c json := (convert_from(p_bytes, 'UTF8')::json) -> 'cell';
BEGIN
    INSERT INTO cells (cell_id, fn_hash, ns, fn, nargs, sort_key)
        VALUES (p_cell_id, c ->> 'fn_hash', c ->> 'ns', c ->> 'fn',
                (SELECT count(*) FROM json_object_keys(c -> 'args')),
                (SELECT coalesce(string_agg(datumesh_sort_item(a.value ->> 'type', a.value ->> 'value'),
                                            ''::bytea ORDER BY a.key COLLATE "C"), ''::bytea)
                   FROM json_each(c -> 'args') AS a))
        ON CONFLICT DO NOTHING;
    IF FOUND THEN
        INSERT INTO cell_args (cell_id, name, type, value, num, fn_hash)
            SELECT p_cell_id, a.key, a.value ->> 'type', a.value ->> 'value',
                   CASE WHEN a.value ->> 'type' IN ('number', 'integer') THEN (a.value ->> 'value')::numeric END,
                   c ->> 'fn_hash'
              FROM json_each(c -> 'args') AS a;
    END IF;
END
$$;

CREATE OR REPLACE FUNCTION datumesh_receipts_index_cells() RETURNS trigger
    LANGUAGE plpgsql
    AS $$
BEGIN
    WITH n AS (
        SELECT r.cell_id, (convert_from(r.bytes, 'UTF8')::json) -> 'cell' AS c FROM new_rows r
    ),
    d AS (
        SELECT DISTINCT ON (cell_id) cell_id, c FROM n ORDER BY cell_id
    ),
    ins AS (
        INSERT INTO cells (cell_id, fn_hash, ns, fn, nargs, sort_key)
            SELECT cell_id, c ->> 'fn_hash', c ->> 'ns', c ->> 'fn',
                   (SELECT count(*) FROM json_object_keys(c -> 'args')),
                   (SELECT coalesce(string_agg(datumesh_sort_item(a.value ->> 'type', a.value ->> 'value'),
                                               ''::bytea ORDER BY a.key COLLATE "C"), ''::bytea)
                      FROM json_each(c -> 'args') AS a)
              FROM d
            ON CONFLICT DO NOTHING
            RETURNING cell_id
    ),
    bump AS (
        INSERT INTO cell_counts (fn_hash, ns, fn, n)
            SELECT d.c ->> 'fn_hash', d.c ->> 'ns', d.c ->> 'fn', count(*)
              FROM d JOIN ins USING (cell_id)
             GROUP BY 1, 2, 3
        ON CONFLICT (fn_hash, ns, fn) DO UPDATE SET n = cell_counts.n + excluded.n
        RETURNING 1
    )
    INSERT INTO cell_args (cell_id, name, type, value, num, fn_hash)
        SELECT d.cell_id, a.key, a.value ->> 'type', a.value ->> 'value',
               CASE WHEN a.value ->> 'type' IN ('number', 'integer') THEN (a.value ->> 'value')::numeric END,
               d.c ->> 'fn_hash'
          FROM d JOIN ins USING (cell_id), json_each(d.c -> 'args') AS a;
    RETURN NULL;
END
$$;
