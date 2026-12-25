-- Lets the collector correct the name and location of a place and undo a repair batch.
-- Every statement can run twice, for the same reason as in 010.

-- NULL = no known Google place, e.g. after a pin moved away from the wrong one.
ALTER TABLE tb_place ALTER COLUMN google_place_id DROP NOT NULL;

-- 'geo' = the location changed, and maybe the name; 'rename' = only the name changed.
-- Both keep the name, location and Google ID before and after in detail, because an undo needs
-- them. Google names, addresses and ratings still never go there.
ALTER TABLE tb_place_change_log DROP CONSTRAINT IF EXISTS tb_place_change_log_kind_check;
ALTER TABLE tb_place_change_log ADD CONSTRAINT tb_place_change_log_kind_check
    CHECK (kind IN ('merge', 'split', 'geo', 'rename', 'relink', 'unlink', 'undo'));
