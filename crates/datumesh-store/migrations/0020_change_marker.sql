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
-- Each counter is a SEQUENCE (decided 28 Nov, after the first implementation): bumped by AFTER statement-level
-- triggers with nextval (after the statement, so a statement that wrote nothing moves nothing; decided 28 Nov,
-- after the second implementation). key_values.n_cells is derived, not catalogue content: the trigger on
-- key_values names the columns a dictionary is made of, so a refresh of the value counts moves neither counter., which take no row lock, so no writer waits on another (an open transaction blocks
-- no other writer). The reader reads last_value, O(1). A rolled-back write may move a counter: one rebuild
-- too many, which is harmless. A write by any connection moves it, including raw SQL from another process.
-- The sequences keep CACHE 1 (the default), so every session reads the same last_value.
CREATE SEQUENCE change_catalogue_seq AS bigint;
CREATE SEQUENCE change_writes_seq AS bigint;

CREATE FUNCTION datumesh_change_marker_catalogue() RETURNS trigger
    LANGUAGE plpgsql
    AS $$
BEGIN
    PERFORM nextval('change_catalogue_seq');
    RETURN NULL;
END
$$;

CREATE FUNCTION datumesh_change_marker_writes() RETURNS trigger
    LANGUAGE plpgsql
    AS $$
BEGIN
    PERFORM nextval('change_writes_seq');
    RETURN NULL;
END
$$;

CREATE TRIGGER catalog_entries_change_marker AFTER INSERT OR UPDATE OR DELETE OR TRUNCATE ON catalog_entries
    FOR EACH STATEMENT EXECUTE FUNCTION datumesh_change_marker_catalogue();
CREATE TRIGGER descriptors_change_marker AFTER INSERT OR UPDATE OR DELETE OR TRUNCATE ON descriptors
    FOR EACH STATEMENT EXECUTE FUNCTION datumesh_change_marker_catalogue();
CREATE TRIGGER listings_change_marker AFTER INSERT OR UPDATE OR DELETE OR TRUNCATE ON listings
    FOR EACH STATEMENT EXECUTE FUNCTION datumesh_change_marker_catalogue();
CREATE TRIGGER listed_hosts_change_marker AFTER INSERT OR UPDATE OR DELETE OR TRUNCATE ON listed_hosts
    FOR EACH STATEMENT EXECUTE FUNCTION datumesh_change_marker_catalogue();
CREATE TRIGGER name_bindings_change_marker AFTER INSERT OR UPDATE OR DELETE OR TRUNCATE ON name_bindings
    FOR EACH STATEMENT EXECUTE FUNCTION datumesh_change_marker_catalogue();
CREATE TRIGGER class_bindings_change_marker AFTER INSERT OR UPDATE OR DELETE OR TRUNCATE ON class_bindings
    FOR EACH STATEMENT EXECUTE FUNCTION datumesh_change_marker_catalogue();
CREATE TRIGGER key_values_change_marker AFTER INSERT OR UPDATE OF owner, key, value, label, aliases OR DELETE OR TRUNCATE ON key_values
    FOR EACH STATEMENT EXECUTE FUNCTION datumesh_change_marker_catalogue();

CREATE TRIGGER receipts_change_marker AFTER INSERT ON receipts
    FOR EACH STATEMENT EXECUTE FUNCTION datumesh_change_marker_writes();
CREATE TRIGGER cells_change_marker AFTER INSERT ON cells
    FOR EACH STATEMENT EXECUTE FUNCTION datumesh_change_marker_writes();
CREATE TRIGGER versions_change_marker AFTER INSERT ON versions
    FOR EACH STATEMENT EXECUTE FUNCTION datumesh_change_marker_writes();
CREATE TRIGGER computed_versions_change_marker AFTER INSERT ON computed_versions
    FOR EACH STATEMENT EXECUTE FUNCTION datumesh_change_marker_writes();
