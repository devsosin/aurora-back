-- Lets two rows that are really one place show as one, found under every name either had.
-- Every statement can run twice, for the same reason as in 010.

-- One spelling per name: no spaces or punctuation, lower case. "타이베이 101" = "타이베이101".
-- The characters are listed because [[:punct:]] depends on the locale of the database.
CREATE OR REPLACE FUNCTION place_name_norm(name TEXT) RETURNS TEXT
    LANGUAGE sql IMMUTABLE STRICT PARALLEL SAFE
AS $$
    SELECT lower(regexp_replace(
        normalize(name, NFKC),
        '[\s!-/:-@\[-`{-~\u00b7\u2010-\u2027\u2030-\u205e\u3000-\u3004\u3008-\u3020\u3030\u30fb]+',
        '', 'g'))
$$;

-- What a name can be found by: all of it, and for "쓰텐카쿠(통천각)" also each of the two names.
CREATE OR REPLACE FUNCTION place_name_keys(name TEXT) RETURNS TEXT[]
    LANGUAGE sql IMMUTABLE STRICT PARALLEL SAFE
AS $$
    SELECT array_remove(
        ARRAY[
            public.place_name_norm(name),
            public.place_name_norm(regexp_replace(name, '[(（\[][^)）\]]*[)）\]]', '', 'g'))
        ] || ARRAY(
            SELECT public.place_name_norm(part[1])
            FROM regexp_matches(name, '[(（\[]([^)）\]]*)', 'g') AS part
        ), '')
$$;

CREATE INDEX IF NOT EXISTS idx_place_name_keys ON tb_place USING GIN (place_name_keys(name));

-- Other names of a place: former, merged, local, English.
CREATE TABLE IF NOT EXISTS tb_place_alias (
    place_id  INT  NOT NULL REFERENCES tb_place(id),
    name      TEXT NOT NULL,
    name_norm TEXT NOT NULL GENERATED ALWAYS AS (place_name_norm(name)) STORED
        CHECK (name_norm <> ''),
    -- blog | overture | operator | user
    source    TEXT NOT NULL,
    PRIMARY KEY (place_id, name_norm)
);

CREATE INDEX IF NOT EXISTS idx_place_alias_keys ON tb_place_alias USING GIN (place_name_keys(name));

-- The old place shows as the new one. Always one step: a new place is never an old one too.
-- Links and bookmarks keep the old ID, so removing the row brings the earlier state back.
CREATE TABLE IF NOT EXISTS tb_place_redirect (
    old_place_id INT PRIMARY KEY REFERENCES tb_place(id),
    new_place_id INT NOT NULL REFERENCES tb_place(id),
    CHECK (old_place_id <> new_place_id)
);

CREATE INDEX IF NOT EXISTS idx_place_redirect_new ON tb_place_redirect(new_place_id);

-- 'alias' = a name was added; it is in detail.
ALTER TABLE tb_place_change_log DROP CONSTRAINT IF EXISTS tb_place_change_log_kind_check;
ALTER TABLE tb_place_change_log ADD CONSTRAINT tb_place_change_log_kind_check
    CHECK (kind IN ('merge', 'split', 'geo', 'rename', 'alias', 'relink', 'unlink', 'undo'));
