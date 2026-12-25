-- datumesh-store schema, migration 23 (0.8.3): which lineage checks are trusted. No receipt, version or check changes.
--
-- computed_checks.mark names the rules a check was made and moved by, and the point it was last moved to:
-- '1 <checked_seq> <checked_recorded>'. The store hands a check out only while its mark says what the row says. The
-- checks of earlier releases have the default, '' (they could be born after a version they had not read, or cover a
-- version that answers only later), and so has one an earlier release writes after this migration; a check of this
-- release that an earlier one moves keeps a mark that no longer fits. A version whose check is not handed out is judged by
-- the walk, as one without a check, and the walk's new check takes the row.
ALTER TABLE computed_checks ADD COLUMN mark text COLLATE "C" NOT NULL DEFAULT '';
