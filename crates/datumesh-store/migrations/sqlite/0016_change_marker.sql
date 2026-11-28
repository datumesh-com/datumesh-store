-- datumesh-store SQLite schema, migration 16 (0.7.3, CONTRACT-patch-0.6.1 item 6; the counterpart of
-- PostgreSQL's migration 20). One row of two counters, moved by triggers in the database, so any
-- connection or process that writes moves them. catalogue: the catalogue tables and the bindings and
-- dictionary values. writes: receipts, cells, versions and computed_versions. Additive. The key_values update trigger
-- names the columns a dictionary is made of: a refresh of the derived n_cells moves nothing (decided 28 Nov).
CREATE TABLE change_marker (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    catalogue INTEGER NOT NULL DEFAULT 0 CHECK (catalogue >= 0),
    writes INTEGER NOT NULL DEFAULT 0 CHECK (writes >= 0)
);
INSERT INTO change_marker (id) VALUES (1);

CREATE TRIGGER catalog_entries_change_marker_insert AFTER INSERT ON catalog_entries
    BEGIN UPDATE change_marker SET catalogue = catalogue + 1 WHERE id = 1; END;
CREATE TRIGGER catalog_entries_change_marker_update AFTER UPDATE ON catalog_entries
    BEGIN UPDATE change_marker SET catalogue = catalogue + 1 WHERE id = 1; END;
CREATE TRIGGER catalog_entries_change_marker_delete AFTER DELETE ON catalog_entries
    BEGIN UPDATE change_marker SET catalogue = catalogue + 1 WHERE id = 1; END;
CREATE TRIGGER descriptors_change_marker_insert AFTER INSERT ON descriptors
    BEGIN UPDATE change_marker SET catalogue = catalogue + 1 WHERE id = 1; END;
CREATE TRIGGER descriptors_change_marker_update AFTER UPDATE ON descriptors
    BEGIN UPDATE change_marker SET catalogue = catalogue + 1 WHERE id = 1; END;
CREATE TRIGGER descriptors_change_marker_delete AFTER DELETE ON descriptors
    BEGIN UPDATE change_marker SET catalogue = catalogue + 1 WHERE id = 1; END;
CREATE TRIGGER listings_change_marker_insert AFTER INSERT ON listings
    BEGIN UPDATE change_marker SET catalogue = catalogue + 1 WHERE id = 1; END;
CREATE TRIGGER listings_change_marker_update AFTER UPDATE ON listings
    BEGIN UPDATE change_marker SET catalogue = catalogue + 1 WHERE id = 1; END;
CREATE TRIGGER listings_change_marker_delete AFTER DELETE ON listings
    BEGIN UPDATE change_marker SET catalogue = catalogue + 1 WHERE id = 1; END;
CREATE TRIGGER listed_hosts_change_marker_insert AFTER INSERT ON listed_hosts
    BEGIN UPDATE change_marker SET catalogue = catalogue + 1 WHERE id = 1; END;
CREATE TRIGGER listed_hosts_change_marker_update AFTER UPDATE ON listed_hosts
    BEGIN UPDATE change_marker SET catalogue = catalogue + 1 WHERE id = 1; END;
CREATE TRIGGER listed_hosts_change_marker_delete AFTER DELETE ON listed_hosts
    BEGIN UPDATE change_marker SET catalogue = catalogue + 1 WHERE id = 1; END;
CREATE TRIGGER name_bindings_change_marker_insert AFTER INSERT ON name_bindings
    BEGIN UPDATE change_marker SET catalogue = catalogue + 1 WHERE id = 1; END;
CREATE TRIGGER name_bindings_change_marker_update AFTER UPDATE ON name_bindings
    BEGIN UPDATE change_marker SET catalogue = catalogue + 1 WHERE id = 1; END;
CREATE TRIGGER name_bindings_change_marker_delete AFTER DELETE ON name_bindings
    BEGIN UPDATE change_marker SET catalogue = catalogue + 1 WHERE id = 1; END;
CREATE TRIGGER class_bindings_change_marker_insert AFTER INSERT ON class_bindings
    BEGIN UPDATE change_marker SET catalogue = catalogue + 1 WHERE id = 1; END;
CREATE TRIGGER class_bindings_change_marker_update AFTER UPDATE ON class_bindings
    BEGIN UPDATE change_marker SET catalogue = catalogue + 1 WHERE id = 1; END;
CREATE TRIGGER class_bindings_change_marker_delete AFTER DELETE ON class_bindings
    BEGIN UPDATE change_marker SET catalogue = catalogue + 1 WHERE id = 1; END;
CREATE TRIGGER key_values_change_marker_insert AFTER INSERT ON key_values
    BEGIN UPDATE change_marker SET catalogue = catalogue + 1 WHERE id = 1; END;
CREATE TRIGGER key_values_change_marker_update AFTER UPDATE OF owner, key, value, label, aliases ON key_values
    BEGIN UPDATE change_marker SET catalogue = catalogue + 1 WHERE id = 1; END;
CREATE TRIGGER key_values_change_marker_delete AFTER DELETE ON key_values
    BEGIN UPDATE change_marker SET catalogue = catalogue + 1 WHERE id = 1; END;

CREATE TRIGGER receipts_change_marker AFTER INSERT ON receipts
    BEGIN UPDATE change_marker SET writes = writes + 1 WHERE id = 1; END;
CREATE TRIGGER cells_change_marker AFTER INSERT ON cells
    BEGIN UPDATE change_marker SET writes = writes + 1 WHERE id = 1; END;
CREATE TRIGGER versions_change_marker AFTER INSERT ON versions
    BEGIN UPDATE change_marker SET writes = writes + 1 WHERE id = 1; END;
CREATE TRIGGER computed_versions_change_marker AFTER INSERT ON computed_versions
    BEGIN UPDATE change_marker SET writes = writes + 1 WHERE id = 1; END;
