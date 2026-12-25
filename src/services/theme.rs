//! Themes of places. Articles carry the themes, so what a place is comes from its category and
//! from the share of its articles: DATA_PLAN.md 5 in aurora-collector.

use std::collections::HashMap;

use anyhow::Context;
use sqlx::{FromRow, PgPool};

use crate::{
    dto::place::PlaceTheme,
    error::{AppError, AppResult},
    services::place,
};

/// The themes that people can choose. The others in `tb_theme` have next to no articles.
const THEMES: [&str; 9] = [
    "관광/명소",
    "식도락",
    "휴양/호캉스",
    "쇼핑",
    "자연/풍경",
    "액티비티/테마파크",
    "야경/도시",
    "문화/역사",
    "카페투어",
];

/// Score from which a place is one of that theme.
pub const MIN_SCORE: i16 = 2;
const CATEGORY_SCORE: i16 = 3;
/// Two or more articles, at least half of them with the theme.
const MOST_ARTICLES_SCORE: i16 = 2;
/// The same for a theme that some category stands for. Most articles about a city are about food,
/// so the articles alone would make every temple there a place to eat.
const MOST_ARTICLES_OTHER_CATEGORY_SCORE: i16 = 1;
const ONLY_ARTICLE_SCORE: i16 = 1;

/// The themes that no category stands for: only articles can tell.
const THEMES_WITHOUT_CATEGORY: [&str; 3] = ["자연/풍경", "야경/도시", "문화/역사"];

fn of_category(category: &str) -> Option<&'static str> {
    match category {
        "식당" => Some("식도락"),
        "카페" => Some("카페투어"),
        "숙소" => Some("휴양/호캉스"),
        "쇼핑몰" => Some("쇼핑"),
        "관광명소" => Some("관광/명소"),
        "액티비티/테마파크" | "액티비티" => Some("액티비티/테마파크"),
        _ => None,
    }
}

/// A comma-separated list of theme names.
pub fn parse(names: Option<&str>) -> AppResult<Vec<String>> {
    let names = names.unwrap_or_default().split(',').map(str::trim);
    let mut themes = Vec::new();
    for name in names.filter(|name| !name.is_empty()) {
        if !THEMES.contains(&name) {
            return Err(AppError::Validation(format!(
                "알 수 없는 테마입니다: {name}"
            )));
        }
        if !themes.iter().any(|theme| theme == name) {
            themes.push(name.to_owned());
        }
    }
    Ok(themes)
}

#[derive(Debug, FromRow)]
struct ArticleThemeRow {
    place_id: i32,
    theme: String,
    /// Articles of the place with this theme, of all its articles
    themed: i64,
    articles: i64,
}

/// Every theme with a score, the highest first, for kept places given with their category.
pub async fn of_places(
    db: &PgPool,
    places: &[(i32, &str)],
) -> AppResult<HashMap<i32, Vec<PlaceTheme>>> {
    let ids: Vec<i32> = places.iter().map(|(id, _)| *id).collect();
    let rows: Vec<ArticleThemeRow> = sqlx::query_as(
        r#"
        WITH visit AS MATERIALIZED (
            SELECT DISTINCT COALESCE(r.new_place_id, mp.place_id) AS place_id, mp.article_id
            FROM tb_mentioned_place mp
            LEFT JOIN tb_place_redirect r ON r.old_place_id = mp.place_id
            WHERE mp.place_id = ANY($1)
        ), total AS (
            SELECT place_id, count(*) AS articles FROM visit GROUP BY place_id
        )
        SELECT v.place_id, t.name AS theme, count(*) AS themed, total.articles
        FROM visit v
        JOIN total ON total.place_id = v.place_id
        JOIN tb_theme_meta tm ON tm.article_id = v.article_id
        JOIN tb_theme t ON t.id = tm.theme_id
        WHERE t.name = ANY($2)
        GROUP BY v.place_id, t.name, total.articles
        "#,
    )
    .bind(place::with_merged(db, &ids).await?)
    .bind(&THEMES[..])
    .fetch_all(db)
    .await
    .context("장소 테마 조회 중 오류가 발생했습니다.")?;

    let mut scores: HashMap<i32, HashMap<&str, i16>> = HashMap::new();
    for (id, category) in places {
        let of_place = scores.entry(*id).or_default();
        if let Some(theme) = of_category(category) {
            of_place.insert(theme, CATEGORY_SCORE);
        }
    }
    for row in &rows {
        let score = match row.articles {
            1 => ONLY_ARTICLE_SCORE,
            _ if row.themed * 2 < row.articles => continue,
            _ if THEMES_WITHOUT_CATEGORY.contains(&row.theme.as_str()) => MOST_ARTICLES_SCORE,
            _ => MOST_ARTICLES_OTHER_CATEGORY_SCORE,
        };
        if let Some(of_place) = scores.get_mut(&row.place_id) {
            *of_place.entry(&row.theme).or_default() += score;
        }
    }
    Ok(scores
        .into_iter()
        .map(|(id, scores)| {
            let mut themes: Vec<_> = scores
                .into_iter()
                .map(|(name, score)| PlaceTheme {
                    name: name.to_owned(),
                    score,
                })
                .collect();
            themes.sort_by(|a, b| b.score.cmp(&a.score).then(a.name.cmp(&b.name)));
            (id, themes)
        })
        .collect())
}
