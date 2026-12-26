//! Labels that say at which time of the year a place is best, with the posts that say so.
//! aurora-collector loads them from a list that the owner approved (LOAD_SEASONS.md there).

use std::collections::{HashMap, HashSet};

use anyhow::Context;
use sqlx::{FromRow, PgPool};

use crate::{
    dto::{
        city::{PlaceReason, PlaceSeason},
        place::PlaceSeasonDetail,
    },
    error::AppResult,
    services::city::{AUTHOR_SQL, COMPANIONS_SQL},
};

/// In the order in which they are shown.
pub const SEASONS: [&str; 4] = ["봄", "여름", "가을", "겨울"];
/// People who must say so before a label is shown.
const MIN_AUTHORS: usize = 2;

/// A label that enough people stand for.
#[derive(Debug)]
pub struct Season {
    pub when: &'static str,
    pub what: String,
    line: String,
    pub author_count: i64,
    reasons: Vec<PlaceReason>,
}

impl Season {
    pub fn to_card(&self) -> PlaceSeason {
        PlaceSeason {
            when: self.when,
            what: self.what.clone(),
            line: self.line.clone(),
            author_count: self.author_count,
        }
    }

    pub fn into_detail(self) -> PlaceSeasonDetail {
        PlaceSeasonDetail {
            season: self.to_card(),
            reasons: self.reasons,
        }
    }
}

/// One piece of evidence with its label.
#[derive(Debug, FromRow)]
struct EvidenceRow {
    place_id: i32,
    season: String,
    what: String,
    line: String,
    author: String,
    text: String,
    article_id: i64,
    source_url: String,
    companions: Vec<String>,
}

/// The labels of these kept places, by place: in the order of the year, then the most people first.
/// Their reasons start with those of posts with `companion`. A place without labels is left out.
pub async fn of_places(
    db: &PgPool,
    ids: &[i32],
    companion: Option<&str>,
) -> AppResult<HashMap<i32, Vec<Season>>> {
    // Two merged places can have the same label: the line of the older one is shown.
    let rows: Vec<EvidenceRow> = sqlx::query_as(&format!(
        r#"
        WITH label AS (
            SELECT l.id, COALESCE(r.new_place_id, l.place_id) AS place_id, l.season, l.what, l.line
            FROM tb_season_label l
            LEFT JOIN tb_place_redirect r ON r.old_place_id = l.place_id
            WHERE l.undone_at IS NULL
        ), evidence AS (
            SELECT label.*, e.article_id, e.mention_id, COALESCE(e.line, said.text) AS text
            FROM label
            JOIN tb_season_evidence e ON e.label_id = label.id
            LEFT JOIN LATERAL (
                SELECT btrim(mp.review_context) AS text
                FROM tb_mentioned_place mp
                LEFT JOIN tb_place_redirect r ON r.old_place_id = mp.place_id
                WHERE mp.id = e.mention_id AND mp.article_id = e.article_id
                  AND COALESCE(r.new_place_id, mp.place_id) = label.place_id
            ) AS said ON TRUE
            WHERE label.place_id = ANY($1)
        )
        SELECT e.place_id, e.season, e.what,
            first_value(e.line) OVER (
                PARTITION BY e.place_id, e.season, e.what ORDER BY e.id
            ) AS line,
            {AUTHOR_SQL} AS author, e.text, a.id AS article_id, a.link AS source_url,
            {COMPANIONS_SQL} AS companions
        FROM evidence e
        JOIN tb_article_metadata a ON a.id = e.article_id
        WHERE e.text <> ''
        ORDER BY ($2::text IS NOT NULL AND $2 = ANY({COMPANIONS_SQL})) DESC,
            a.quality DESC NULLS LAST, a.id, e.mention_id
        "#
    ))
    .bind(ids)
    .bind(companion)
    .fetch_all(db)
    .await
    .context("장소의 계절 라벨 조회 중 오류가 발생했습니다.")?;
    Ok(group(rows))
}

fn group(rows: Vec<EvidenceRow>) -> HashMap<i32, Vec<Season>> {
    let mut labels: HashMap<(i32, String, String), Vec<EvidenceRow>> = HashMap::new();
    for row in rows {
        let label = (row.place_id, row.season.clone(), row.what.clone());
        labels.entry(label).or_default().push(row);
    }
    let mut seasons: HashMap<i32, Vec<Season>> = HashMap::new();
    for ((place_id, season, what), rows) in labels {
        let authors: HashSet<&str> = rows.iter().map(|row| row.author.as_str()).collect();
        let Some(when) = SEASONS.into_iter().find(|when| *when == season) else {
            continue;
        };
        if authors.len() < MIN_AUTHORS {
            continue;
        }
        let author_count = authors.len() as i64;
        let line = rows[0].line.clone();
        let mut seen = HashSet::new();
        let reasons = rows
            .into_iter()
            .filter(|row| seen.insert((row.article_id, row.text.clone())))
            .map(|row| PlaceReason {
                text: row.text,
                article_id: row.article_id,
                source_url: row.source_url,
                companions: row.companions,
            })
            .collect();
        seasons.entry(place_id).or_default().push(Season {
            when,
            what,
            line,
            author_count,
            reasons,
        });
    }
    for of_place in seasons.values_mut() {
        of_place.sort_by(|a, b| {
            order(a.when)
                .cmp(&order(b.when))
                .then(b.author_count.cmp(&a.author_count))
                .then(a.what.cmp(&b.what))
        });
    }
    seasons
}

/// The place of a season in the year.
pub fn order(when: &str) -> Option<usize> {
    SEASONS.iter().position(|season| *season == when)
}
