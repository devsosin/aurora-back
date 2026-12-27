-- What visitors answer when a place page asks whether its information is still right. Only counts:
-- never add who answered, an address, a device or a text. A report changes nothing that visitors
-- see; the weekly check reads the counts.
-- Every statement can run twice, for the same reason as in 010.

CREATE TABLE IF NOT EXISTS tb_place_report (
    -- As asked for. A merged place keeps its own reports, so undoing the merge brings them back.
    place_id    INT  NOT NULL REFERENCES tb_place(id) ON DELETE CASCADE,
    answer      TEXT NOT NULL CHECK (answer IN ('same', 'closed', 'open', 'differs')),
    -- The day in Korea
    reported_on DATE NOT NULL,
    count       INT  NOT NULL DEFAULT 1 CHECK (count > 0),
    PRIMARY KEY (place_id, answer, reported_on)
);
