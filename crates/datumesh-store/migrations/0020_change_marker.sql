-- datumesh-store schema, migration 20 (0.7.3, CONTRACT-patch-0.6.1 item 6, decided 28 Nov): the change
-- marker. One row of two counters, moved by the database's own triggers, so that a periodic job of the
-- mesh asks "did anything change?" by reading one row. Additive: a new table and new triggers only.
--
-- catalogue: moved by any write to catalog_entries, descriptors, listings, listed_hosts, name_bindings,
--            class_bindings and key_values (the bindings and dictionary values too: they change what the
--            catalogue view and the find summary show).
-- writes:    moved by any write to receipts, cells, versions and computed_versions (a cell write leaves
--            catalogue as it is).
--
-- The triggers are BEFORE ... FOR EACH STATEMENT. PostgreSQL fires every statement-level BEFORE trigger
-- before any row-level trigger of the statement, so the marker's row lock is always taken before the
-- version sequence's advisory lock (versions_assign_seq) and before any row lock: one lock order for
-- every writer. A write by any connection moves it, including raw SQL from another process.
CREATE TABLE change_marker (
    id smallint PRIMARY KEY CHECK (id = 1),
    catalogue bigint NOT NULL DEFAULT 0 CHECK (catalogue >= 0),
    writes bigint NOT NULL DEFAULT 0 CHECK (writes >= 0)
);
INSERT INTO change_marker (id) VALUES (1);

CREATE FUNCTION datumesh_change_marker_catalogue() RETURNS trigger
    LANGUAGE plpgsql
    AS $$
BEGIN
    UPDATE change_marker SET catalogue = catalogue + 1 WHERE id = 1;
    RETURN NULL;
END
$$;

CREATE FUNCTION datumesh_change_marker_writes() RETURNS trigger
    LANGUAGE plpgsql
    AS $$
BEGIN
    UPDATE change_marker SET writes = writes + 1 WHERE id = 1;
    RETURN NULL;
END
$$;

CREATE TRIGGER catalog_entries_change_marker BEFORE INSERT OR UPDATE OR DELETE OR TRUNCATE ON catalog_entries
    FOR EACH STATEMENT EXECUTE FUNCTION datumesh_change_marker_catalogue();
CREATE TRIGGER descriptors_change_marker BEFORE INSERT OR UPDATE OR DELETE OR TRUNCATE ON descriptors
    FOR EACH STATEMENT EXECUTE FUNCTION datumesh_change_marker_catalogue();
CREATE TRIGGER listings_change_marker BEFORE INSERT OR UPDATE OR DELETE OR TRUNCATE ON listings
    FOR EACH STATEMENT EXECUTE FUNCTION datumesh_change_marker_catalogue();
CREATE TRIGGER listed_hosts_change_marker BEFORE INSERT OR UPDATE OR DELETE OR TRUNCATE ON listed_hosts
    FOR EACH STATEMENT EXECUTE FUNCTION datumesh_change_marker_catalogue();
CREATE TRIGGER name_bindings_change_marker BEFORE INSERT OR UPDATE OR DELETE OR TRUNCATE ON name_bindings
    FOR EACH STATEMENT EXECUTE FUNCTION datumesh_change_marker_catalogue();
CREATE TRIGGER class_bindings_change_marker BEFORE INSERT OR UPDATE OR DELETE OR TRUNCATE ON class_bindings
    FOR EACH STATEMENT EXECUTE FUNCTION datumesh_change_marker_catalogue();
CREATE TRIGGER key_values_change_marker BEFORE INSERT OR UPDATE OR DELETE OR TRUNCATE ON key_values
    FOR EACH STATEMENT EXECUTE FUNCTION datumesh_change_marker_catalogue();

CREATE TRIGGER receipts_change_marker BEFORE INSERT ON receipts
    FOR EACH STATEMENT EXECUTE FUNCTION datumesh_change_marker_writes();
CREATE TRIGGER cells_change_marker BEFORE INSERT ON cells
    FOR EACH STATEMENT EXECUTE FUNCTION datumesh_change_marker_writes();
CREATE TRIGGER versions_change_marker BEFORE INSERT ON versions
    FOR EACH STATEMENT EXECUTE FUNCTION datumesh_change_marker_writes();
CREATE TRIGGER computed_versions_change_marker BEFORE INSERT ON computed_versions
    FOR EACH STATEMENT EXECUTE FUNCTION datumesh_change_marker_writes();
