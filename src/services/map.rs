//! The places worth seeing in a part of the map, whichever city they belong to, or none.
//! In a city the numbers and rules are those of its own lists (`services::city`).

use std::{
    cmp::{Ordering, Reverse},
    collections::{HashMap, HashSet},
    sync::{Arc, RwLock},
    time::Duration,
};

use anyhow::Context;
use sqlx::{FromRow, PgPool};
use tokio::sync::Mutex;

use crate::{
    dto::{
        city::{CityOverviewItem, PlaceSeason},
        map::{MapCenter, MapPicksQuery, MapPicksResponse, MapPlaceItem, PicksBounds},
    },
    error::{AppError, AppResult},
    services::{
        city::{
            choose, city_radius_m, listed_cities, match_of, overview, reasons, spellings, status,
            with_sql, Center, Match, PlaceRow, View, AUTHOR_SQL, CITY_RADIUS_M, COMPANIONS_SQL,
            COMPANION_KNOWN_SQL, DOMESTIC_COUNTRIES, SIGHT_CATEGORIES,
        },
        fact,
        place::PLACE_LINES_SQL,
        season::{self, Season},
        theme::{self, Theme},
    },
};

// ── Thresholds ────────────────────────────────────────────────────────────────

/// Age at which the places are read again, and how long a client may keep an answer.
pub const REFRESH_EVERY: Duration = Duration::from_secs(5 * 60);

/// Authors a place needs.
const MIN_AUTHORS: i64 = 2;
/// The same for a sight away from the rich cities: few people write about those regions.
const MIN_AUTHORS_REMOTE_SIGHT: i64 = 1;
/// An article counts for a sight this close to a city that it is about: farther than a day trip,
/// which can be 280 km (Mont-Saint-Michel).
const MAX_SIGHT_LINK_M: f64 = 300_000.0;
/// The same for other places. Nobody goes far for a shop: the link means another branch.
const MAX_LINK_M: f64 = 100_000.0;

/// Views up to this size are ranked like a city, larger ones are spread. A city with its
/// surroundings fits in.
const MAX_RANKED_KM: f64 = 120.0;
/// In a spread view the n-th place of a cell counts n to this power less. With 1 a wide view has
/// few areas; with 2 a view of one city and its surroundings loses the places of the city.
const SPREAD: f64 = 1.5;
/// Degrees. In smaller cells the outskirts would push the city out of a middle-sized view
const MIN_CELL: f64 = 0.5;
/// Views up to this size have a name.
const MAX_NAMED_KM: f64 = 200.0;
/// The middle of a city is no farther away from the middle of a map with its name.
const IN_CITY_KM: f64 = 20.0;
const IN_REGION_KM: f64 = 25.0;

/// Powers of two that a view has along its longer side: 16 to 32 steps to round to, and 8 to 16
/// cells to spread over, about one pin wide on a phone.
const STEPS_LOG2: i32 = 4;
const CELLS_LOG2: i32 = 3;
/// Degrees. Smaller views are rounded like one of this size
const MIN_SIDE: f64 = 1.0 / 128.0;
/// A map that repeats the world counts on past 180
const MAX_LNG: f64 = 540.0;

const DEFAULT_PAGE_SIZE: i64 = 20;
const MAX_PAGE_SIZE: i64 = 50;

const KM_PER_DEGREE: f64 = 111.2;

// ── Bounds ────────────────────────────────────────────────────────────────────

impl PicksBounds {
    /// The bounds of the query on a grid that depends on their size, never smaller than asked:
    /// moving the map a little gives the same bounds, and so the same answer.
    fn parse(query: &MapPicksQuery) -> AppResult<Self> {
        let error = |message: &str| Err(AppError::Validation(message.to_owned()));
        let &MapPicksQuery {
            north,
            south,
            east,
            west,
            ..
        } = query;
        let is_latitude = |lat: f64| (-90.0..=90.0).contains(&lat);
        let is_longitude = |lng: f64| (-MAX_LNG..=MAX_LNG).contains(&lng);
        // Also false for NaN.
        if ![north, south].into_iter().all(is_latitude)
            || ![east, west].into_iter().all(is_longitude)
        {
            return error("지도 범위의 좌표가 올바르지 않습니다.");
        }
        let width = if east < west {
            east - west + 360.0
        } else {
            east - west
        };
        if north <= south || width <= 0.0 {
            return error("지도 범위가 비어 있습니다.");
        }

        let step = power_of_two(width.max(north - south), STEPS_LOG2);
        let down = |degrees: f64| (degrees / step).floor() * step;
        let up = |degrees: f64| (degrees / step).ceil() * step;
        let rounded_west = down(west);
        let width = (up(west + width) - rounded_west).min(360.0);
        let west = (rounded_west + 180.0).rem_euclid(360.0) - 180.0;
        Ok(PicksBounds {
            north: up(north).min(90.0),
            south: down(south).max(-90.0),
            east: west + width,
            west,
        })
    }

    fn contains(&self, lat: f64, lng: f64) -> bool {
        (self.south..=self.north).contains(&lat)
            && (lng - self.west).rem_euclid(360.0) <= self.east - self.west
    }

    fn middle(&self) -> (f64, f64) {
        let lng = (self.west + self.east) / 2.0;
        (
            (self.south + self.north) / 2.0,
            (lng + 180.0).rem_euclid(360.0) - 180.0,
        )
    }

    /// The longer side
    fn side_km(&self) -> f64 {
        let height = self.north - self.south;
        let width = (self.east - self.west) * self.middle().0.to_radians().cos();
        height.max(width) * KM_PER_DEGREE
    }

    /// The square on the screen that a point is in. The squares stay where they are when the map
    /// moves, so the list does not change its order for nothing.
    fn cell(&self, lat: f64, lng: f64) -> (i32, i32) {
        let size = power_of_two(
            (self.east - self.west).max(self.north - self.south),
            CELLS_LOG2,
        )
        .max(MIN_CELL);
        // Mercator, as the map draws it
        let y = lat.to_radians().tan().asinh().to_degrees();
        ((y / size).floor() as i32, (lng / size).floor() as i32)
    }
}

/// The largest power of two that is at least `2^parts` times in `side`.
fn power_of_two(side: f64, parts: i32) -> f64 {
    2f64.powi(side.max(MIN_SIDE).log2().floor() as i32 - parts)
}

pub(super) fn distance_km(a: (f64, f64), b: (f64, f64)) -> f64 {
    let (a_lat, b_lat) = (a.0.to_radians(), b.0.to_radians());
    let lat = ((b_lat - a_lat) / 2.0).sin().powi(2);
    let lng = ((b.1 - a.1).to_radians() / 2.0).sin().powi(2);
    let part = (lat + a_lat.cos() * b_lat.cos() * lng).min(1.0);
    2.0 * part.sqrt().asin() * KM_PER_DEGREE.to_degrees()
}

// ── Places of the whole map ───────────────────────────────────────────────────

/// What articles call the area they are about, in the middle of the places they visit.
#[derive(Debug, FromRow)]
struct Region {
    name: String,
    lat: f64,
    lng: f64,
    authors: i64,
    /// Whether most of its places are near the middle: not so for an island, or for a wrong link
    is_compact: bool,
}

/// A city of the list of cities.
struct City {
    name: String,
    lat: f64,
    lng: f64,
    /// Whether only few articles are about it. Its places keep their name, but are ranked among
    /// `others`, with all people who wrote about them
    is_thin: bool,
    /// Places that a list may show, the most authors first. Without day trips: on the map they
    /// belong to the area that they are in
    places: Vec<PlaceRow>,
    open_views: Vec<View>,
}

/// Everything about the places that does not depend on the question.
struct MapIndex {
    cities: Vec<City>,
    /// `cities` as the list of cities shows them
    city_list: Vec<CityOverviewItem>,
    /// The city of a place, as a position in `cities`. Places within reach of two cities belong to
    /// the one whose articles name them most, but never to a thin one instead of a rich one
    city_of: HashMap<i32, usize>,
    /// Places without a rich city
    others: Vec<PlaceRow>,
    regions: Vec<Region>,
    themes: HashMap<i32, Vec<Theme>>,
    seasons: HashMap<i32, Vec<PlaceSeason>>,
}

/// The places as they were read last. Counting the people of all of them takes too long for each
/// move of the map, and they only change when aurora-collector runs.
#[derive(Default)]
pub struct MapCache {
    index: RwLock<Option<Arc<MapIndex>>>,
    /// Held while reading, so that requests that find nothing do not all read
    loading: Mutex<()>,
}

impl MapCache {
    fn current(&self) -> Option<Arc<MapIndex>> {
        self.index.read().expect("no holder panics").clone()
    }

    async fn get(&self, db: &PgPool) -> AppResult<Arc<MapIndex>> {
        if let Some(index) = self.current() {
            return Ok(index);
        }
        let _loading = self.loading.lock().await;
        if let Some(index) = self.current() {
            return Ok(index);
        }
        self.refresh(db).await
    }

    pub(super) async fn city_list(&self, db: &PgPool) -> AppResult<Vec<CityOverviewItem>> {
        Ok(self.get(db).await?.city_list.clone())
    }

    /// The middles of the listed cities.
    pub(super) async fn centers(&self, db: &PgPool) -> AppResult<Vec<Center>> {
        let index = self.get(db).await?;
        let centers = index.cities.iter().map(|city| Center {
            name: city.name.clone(),
            lat: city.lat,
            lng: city.lng,
        });
        Ok(centers.collect())
    }

    async fn refresh(&self, db: &PgPool) -> AppResult<Arc<MapIndex>> {
        let index = Arc::new(MapIndex::load(db).await?);
        *self.index.write().expect("no holder panics") = Some(index.clone());
        Ok(index)
    }
}

/// Reads the places again and again. After an error the last ones stay in use.
pub async fn keep_fresh(db: PgPool, cache: Arc<MapCache>) {
    loop {
        let loading = cache.loading.lock().await;
        if let Err(error) = cache.refresh(&db).await {
            tracing::error!("The places of the map were not read: {error:?}");
        }
        drop(loading);
        tokio::time::sleep(REFRESH_EVERY).await;
    }
}

impl MapIndex {
    async fn load(db: &PgPool) -> AppResult<Self> {
        let cities = listed_cities(db).await?;
        let city_list = cities.iter().map(|rows| overview(rows)).collect();
        let centers: Vec<Center> = cities.iter().map(|rows| Center::of(rows)).collect();
        // The map has no place that is only one of the cities, whichever city's list it is in.
        let is_a_city = |p: &PlaceRow| centers.iter().any(|city| city.is_only(p));
        let mut cities: Vec<City> = cities.into_iter().map(City::new).collect();
        for city in &mut cities {
            city.places.retain(|p| !is_a_city(p));
        }

        let mut city_of: HashMap<i32, (usize, i64)> = HashMap::new();
        for (position, city) in cities.iter().enumerate() {
            for place in city.places.iter().filter(|p| p.authors >= MIN_AUTHORS) {
                let best = city_of.entry(place.id).or_insert((position, place.authors));
                let is_same_kind = cities[best.0].is_thin == city.is_thin;
                if is_same_kind && place.authors > best.1 {
                    *best = (position, place.authors);
                }
            }
        }
        let city_of: HashMap<i32, usize> = city_of
            .into_iter()
            .map(|(id, (position, _))| (id, position))
            .collect();

        let regions = regions(db).await?;
        let mut others = all_places(db, &regions).await?;
        let is_of_rich = |p: &PlaceRow| {
            city_of
                .get(&p.id)
                .is_some_and(|city| !cities[*city].is_thin)
        };
        others.retain(|p| {
            let near_city = || {
                let mut rich = cities.iter().filter(|city| !city.is_thin);
                rich.any(|c| {
                    distance_km((c.lat, c.lng), (p.lat, p.lng)) * 1000.0 <= city_radius_m(&c.name)
                })
            };
            let is_sight = SIGHT_CATEGORIES.contains(&p.category.as_str());
            let min_authors = if p.authors < MIN_AUTHORS && is_sight && !near_city() {
                MIN_AUTHORS_REMOTE_SIGHT
            } else {
                MIN_AUTHORS
            };
            p.authors >= min_authors && is_shown(p) && !is_of_rich(p) && !is_a_city(p)
        });

        let of_cities = cities.iter().flat_map(|city| &city.places);
        let kept: HashMap<i32, &str> = of_cities
            .chain(&others)
            .map(|p| (p.id, p.category.as_str()))
            .collect();
        let kept: Vec<(i32, &str)> = kept.into_iter().collect();
        let ids: Vec<i32> = kept.iter().map(|(id, _)| *id).collect();
        let themes = theme::of_places(db, &kept).await?;
        let seasons = season::of_places(db, &ids, None).await?;
        let seasons = seasons
            .into_iter()
            .map(|(id, seasons)| (id, seasons.iter().map(Season::to_card).collect()))
            .collect();
        Ok(MapIndex {
            cities,
            city_list,
            city_of,
            others,
            regions,
            themes,
            seasons,
        })
    }

    /// The name of the area around a point, with its city if it is one of the list.
    fn name_at(&self, at: (f64, f64)) -> Option<(&str, Option<&City>)> {
        let city = self
            .cities
            .iter()
            .map(|city| (distance_km(at, (city.lat, city.lng)), city))
            .min_by(|a, b| a.0.total_cmp(&b.0));
        let region = |is_known: bool| {
            self.regions
                .iter()
                .filter(|r| r.is_compact && (r.authors >= MIN_AUTHORS) == is_known)
                .map(|r| (distance_km(at, (r.lat, r.lng)), r))
                .filter(|(km, _)| *km <= IN_REGION_KM)
                .min_by(|a, b| a.0.total_cmp(&b.0))
        };
        let known = region(true);
        if let Some((km, city)) = city {
            let is_nearest = known.as_ref().is_none_or(|(other, _)| km <= *other);
            // Also as far as the places of its lists are, when no other known area is closer.
            if km <= IN_CITY_KM || (km * 1000.0 <= city_radius_m(&city.name) && is_nearest) {
                return Some((&city.name, Some(city)));
            }
        }
        known
            .or_else(|| region(false))
            .map(|(_, r)| (r.name.as_str(), None))
    }
}

impl City {
    fn new(rows: Vec<PlaceRow>) -> Self {
        let listed: Vec<&PlaceRow> = rows.iter().filter(|p| p.is_listed()).collect();
        let open_views = View::ALL.into_iter();
        let open_views: Vec<View> = open_views
            .filter(|view| status(*view, &listed).open)
            .collect();
        let (name, lat, lng) = (rows[0].city.clone(), rows[0].city_lat, rows[0].city_lng);
        City {
            name,
            lat,
            lng,
            is_thin: rows[0].is_thin,
            places: rows
                .into_iter()
                .filter(|p| p.is_of_city() && is_shown(p))
                .collect(),
            open_views,
        }
    }
}

fn is_shown(place: &PlaceRow) -> bool {
    place.has_reason && place.is_listed() && !place.is_closed() && !place.is_facility()
}

/// Every area that is the only one of some article.
async fn regions(db: &PgPool) -> AppResult<Vec<Region>> {
    let (spelled, shown) = spellings();
    sqlx::query_as(&format!(
        r#"
        WITH visit AS MATERIALIZED (
            SELECT DISTINCT COALESCE(s.city, a.city[1]) AS name, {AUTHOR_SQL} AS author, p.id, p.geom
            FROM tb_article_metadata a
            LEFT JOIN unnest($1::text[], $2::text[]) AS s(spelled, city) ON s.spelled = a.city[1]
            JOIN tb_mentioned_place mp ON mp.article_id = a.id
            LEFT JOIN tb_place_redirect r ON r.old_place_id = mp.place_id
            JOIN tb_place p ON p.id = COALESCE(r.new_place_id, mp.place_id)
            WHERE cardinality(a.city) = 1 AND a.city[1] <> ''
        ), middle AS (
            SELECT name, count(DISTINCT author) AS authors,
                percentile_cont(0.5) WITHIN GROUP (ORDER BY ST_Y(geom)) AS lat,
                percentile_cont(0.5) WITHIN GROUP (ORDER BY ST_X(geom)) AS lng
            FROM visit GROUP BY name
        ), place AS (
            SELECT DISTINCT name, id, geom FROM visit
        )
        SELECT m.name, m.authors, m.lat, m.lng,
            count(*) > 1 AND m.name !~ '&| 및 ' AND 2 * count(*) FILTER (
                WHERE ST_DistanceSphere(p.geom, ST_SetSRID(ST_MakePoint(m.lng, m.lat), 4326)) <= $3
            ) > count(*) AS is_compact
        FROM middle m
        JOIN place p ON p.name = m.name
        GROUP BY m.name, m.authors, m.lat, m.lng
        ORDER BY m.name
        "#
    ))
    .bind(spelled)
    .bind(shown)
    .bind(CITY_RADIUS_M)
    .fetch_all(db)
    .await
    .context("지역 이름 집계 중 오류가 발생했습니다.")
    .map_err(Into::into)
}

/// Every place with all people who wrote about it, whichever cities their articles are about. An
/// article does not count for a place that is far from all of its cities, which is mostly a wrong
/// link. For a sight, one about several or no cities also counts when another of its places is near.
/// The columns of a city stay empty.
async fn all_places(db: &PgPool, regions: &[Region]) -> AppResult<Vec<PlaceRow>> {
    let (spelled, shown) = spellings();
    let names: Vec<&str> = regions.iter().map(|r| r.name.as_str()).collect();
    let lats: Vec<f64> = regions.iter().map(|r| r.lat).collect();
    let lngs: Vec<f64> = regions.iter().map(|r| r.lng).collect();
    let mut tx = db.begin().await?;
    // Postgres expects far too many rows and would compile the query, which takes most of the time.
    sqlx::query("SET LOCAL jit = off").execute(&mut *tx).await?;
    let rows = sqlx::query_as(&format!(
        r#"
        WITH article AS MATERIALIZED (
            SELECT a.id, ({AUTHOR_SQL}) COLLATE "C" AS author, {COMPANIONS_SQL} AS who,
                COALESCE(a.country[1] = ANY($9), FALSE) AS is_domestic,
                {COMPANION_KNOWN_SQL} AS known, COALESCE(cardinality(a.city), 0) AS cities
            FROM tb_article_metadata a
        ), visit AS MATERIALIZED (
            SELECT mp.article_id, p.id AS place_id, p.geom, p.category = ANY($8) AS is_sight,
                bool_or(btrim(mp.review_context) <> '') AS has_reason
            FROM tb_mentioned_place mp
            LEFT JOIN tb_place_redirect r ON r.old_place_id = mp.place_id
            JOIN tb_place p ON p.id = COALESCE(r.new_place_id, mp.place_id)
            GROUP BY mp.article_id, p.id
        ), region AS MATERIALIZED (
            SELECT name, ST_SetSRID(ST_MakePoint(lng, lat), 4326) AS geom
            FROM unnest($3::text[], $4::float8[], $5::float8[]) AS region(name, lat, lng)
        ), of_article AS MATERIALIZED (
            SELECT a.id AS article_id, region.geom
            FROM tb_article_metadata a
            CROSS JOIN LATERAL unnest(a.city) AS c(name)
            LEFT JOIN unnest($1::text[], $2::text[]) AS s(spelled, city) ON s.spelled = c.name
            JOIN region ON region.name = COALESCE(s.city, c.name)
        ), near AS (
            SELECT v.article_id, v.place_id
            FROM visit v JOIN of_article o ON o.article_id = v.article_id
            WHERE ST_DistanceSphere(v.geom, o.geom) <= CASE WHEN v.is_sight THEN $6 ELSE $7 END
            UNION
            SELECT v.article_id, v.place_id
            FROM visit v
            JOIN article a ON a.id = v.article_id AND a.cities <> 1
            JOIN visit o ON o.article_id = v.article_id AND o.place_id <> v.place_id
            WHERE v.is_sight AND ST_DistanceSphere(v.geom, o.geom) <= $6
        ), stat AS (
            SELECT v.place_id,
                count(DISTINCT v.author) AS authors,
                count(DISTINCT v.author) FILTER (WHERE v.known) AS known,
                {with_whom} AS with_whom,
                COALESCE(bool_or(v.has_reason), FALSE) AS has_reason,
                2 * count(*) FILTER (WHERE v.is_domestic) > count(*) AS is_domestic
            FROM (
                SELECT visit.place_id, visit.has_reason, a.author, a.who, a.known, a.is_domestic
                FROM near
                JOIN visit USING (article_id, place_id)
                JOIN article a ON a.id = near.article_id
            ) AS v
            GROUP BY v.place_id
        )
        SELECT '' AS city, NULL AS country, 0::float8 AS city_lat, 0::float8 AS city_lng,
            0::bigint AS article_count, 0::bigint AS city_authors, 0::bigint AS city_known,
            '{{}}'::bigint[] AS city_with,
            p.id, p.name, p.category, p.name_norm, ST_Y(p.geom) AS lat, ST_X(p.geom) AS lng,
            s.authors, s.known, s.with_whom AS "with", s.has_reason, line.line, today.status,
            FALSE AS is_thin, FALSE AS is_main_sight, NULL::float8 AS day_trip_km, s.is_domestic
        FROM stat s
        JOIN tb_place p ON p.id = s.place_id
        LEFT JOIN {PLACE_LINES_SQL} AS line ON line.place_id = p.id
        LEFT JOIN {statuses} AS today ON today.place_id = p.id
        ORDER BY p.id
        "#,
        with_whom = with_sql("v"),
        statuses = fact::statuses_sql(),
    ))
    .bind(spelled)
    .bind(shown)
    .bind(names)
    .bind(lats)
    .bind(lngs)
    .bind(MAX_SIGHT_LINK_M)
    .bind(MAX_LINK_M)
    .bind(&SIGHT_CATEGORIES[..])
    .bind(&DOMESTIC_COUNTRIES[..])
    .fetch_all(&mut *tx)
    .await
    .context("전체 장소 집계 중 오류가 발생했습니다.")?;
    tx.commit().await?;
    Ok(rows)
}

// ── Choosing ──────────────────────────────────────────────────────────────────

struct Candidate<'a> {
    place: &'a PlaceRow,
    city: Option<&'a City>,
    /// What it has of the asked themes
    themed: Match,
    /// How strongly the view speaks for it, as in the lists of a city
    score: f64,
}

impl Candidate<'_> {
    /// Best first, in the order of the lists of a city: equal ones stay as they are there.
    fn order(&self, other: &Self) -> Ordering {
        (other.themed.cmp(&self.themed)).then(other.score.total_cmp(&self.score))
    }

    /// The number that `order` compares first among places with as many of the themes.
    fn strength(&self) -> f64 {
        match self.themed {
            (0, _) => self.score,
            (_, authors) => authors as f64,
        }
    }
}

/// The places of a view that the whole map has, in no order.
fn candidates<'a>(
    index: &'a MapIndex,
    view: View,
    is_asked: impl Fn(&PlaceRow) -> bool,
    themed: &HashMap<i32, Match>,
) -> Vec<Candidate<'a>> {
    let candidate = |place: &'a PlaceRow, city: Option<&'a City>, score: f64| Candidate {
        place,
        city,
        themed: themed.get(&place.id).copied().unwrap_or_default(),
        score,
    };
    let mut found = Vec::new();
    let cities = index.cities.iter().enumerate();
    for (position, city) in cities.filter(|(_, city)| !city.is_thin) {
        let is_own = |p: &&PlaceRow| index.city_of.get(&p.id) == Some(&position);
        let asked = city.places.iter().filter(|p| is_asked(p));
        if view == View::Top {
            let own = asked.filter(is_own);
            found.extend(own.map(|p| candidate(p, Some(city), p.authors as f64)));
        } else if city.open_views.contains(&view) {
            // These views are a choice among all places of the city, not only of those on the map.
            let asked: Vec<&PlaceRow> = asked.collect();
            let own = choose(view, &asked, themed).into_iter().filter(is_own);
            found.extend(own.map(|p| {
                let score = match view {
                    View::With(who) => p.lift(who).unwrap_or_default(),
                    _ => p.authors as f64,
                };
                candidate(p, Some(city), score)
            }));
        }
    }
    // Away from the cities, too few people say who they went with to tell a companion's places.
    let is_in_view = |p: &PlaceRow| match view {
        View::Top => true,
        View::First => SIGHT_CATEGORIES.contains(&p.category.as_str()),
        _ => false,
    };
    let others = index.others.iter();
    let others = others.filter(|p| is_in_view(p) && is_asked(p));
    found.extend(others.map(|p| candidate(p, None, p.authors as f64)));
    found
}

/// The best first. A view that is larger than a city is spread: each further place of the same cell
/// counts less (`SPREAD`), so that the first places are the best of many areas and a strong
/// city still shows more than one. A city is in one cell as a whole. One place per chain and cell.
fn rank<'a>(mut found: Vec<Candidate<'a>>, bounds: &PicksBounds) -> Vec<Candidate<'a>> {
    found.sort_by(Candidate::order);
    let is_spread = bounds.side_km() > MAX_RANKED_KM;
    let mut chains = HashSet::new();
    let mut in_cell: HashMap<(i32, i32), i32> = HashMap::new();
    let mut ranked: Vec<(f64, Candidate)> = Vec::new();
    for candidate in found {
        let cell = if is_spread {
            let (lat, lng) = candidate
                .city
                .map_or((candidate.place.lat, candidate.place.lng), |c| {
                    (c.lat, c.lng)
                });
            bounds.cell(lat, lng)
        } else {
            (0, 0)
        };
        if let Some(chain) = candidate.place.chain() {
            if !chains.insert((cell, chain)) {
                continue;
            }
        }
        let position = in_cell.entry(cell).or_default();
        *position += 1;
        ranked.push((
            candidate.strength() / f64::from(*position).powf(SPREAD),
            candidate,
        ));
    }
    if is_spread {
        // Stable: equal places stay in the order from above.
        ranked.sort_by(|(a_share, a), (b_share, b)| {
            (Reverse(a.themed.0).cmp(&Reverse(b.themed.0))).then(b_share.total_cmp(a_share))
        });
    }
    ranked.into_iter().map(|(_, candidate)| candidate).collect()
}

// ── Endpoint ──────────────────────────────────────────────────────────────────

pub async fn get_map_picks(
    db: &PgPool,
    cache: &MapCache,
    query: MapPicksQuery,
) -> AppResult<MapPicksResponse> {
    let bounds = PicksBounds::parse(&query)?;
    let view = View::parse(query.view.as_deref().unwrap_or("top"))?;
    let themes = theme::parse(query.themes.as_deref())?;
    let season = query.season.as_deref().filter(|season| !season.is_empty());
    if let Some(season) = season.filter(|season| season::order(season).is_none()) {
        return Err(AppError::Validation(format!(
            "알 수 없는 계절입니다: {season}"
        )));
    }
    let page = usize::try_from(query.page.unwrap_or(0)).unwrap_or(0);
    let page_size = query
        .page_size
        .unwrap_or(DEFAULT_PAGE_SIZE)
        .clamp(1, MAX_PAGE_SIZE) as usize;

    let index = cache.get(db).await?;
    let mut themed: HashMap<i32, Match> = HashMap::new();
    if !themes.is_empty() {
        let asked = |name: &str| themes.iter().any(|theme| theme == name);
        let of_places = index.themes.iter();
        let of_places = of_places.map(|(id, of)| (*id, match_of(of, asked, theme::MIN_SCORE)));
        themed.extend(of_places.filter(|(_, (count, _))| *count > 0));
    }
    let is_asked = |p: &PlaceRow| {
        let mut seasons = index.seasons.get(&p.id).into_iter().flatten();
        (themes.is_empty() || themed.contains_key(&p.id))
            && season.is_none_or(|when| seasons.any(|s| s.when == when))
    };
    let mut found = candidates(&index, view, is_asked, &themed);
    found.retain(|c| bounds.contains(c.place.lat, c.place.lng));
    let ranked = rank(found, &bounds);

    let total = ranked.len();
    let skipped = page.saturating_mul(page_size);
    let shown = ranked.iter().skip(skipped).take(page_size);
    let shown: Vec<&Candidate> = shown.collect();
    let ids: Vec<i32> = shown.iter().map(|c| c.place.id).collect();
    let mut reasons = reasons(db, &ids, view.companion(), &themes).await?;
    let places = shown.into_iter().map(|Candidate { place, city, .. }| {
        let is_sure = |theme: &&Theme| theme.score >= theme::MIN_SCORE;
        let of_place = index.themes.get(&place.id).into_iter().flatten();
        let seasons = index.seasons.get(&place.id).cloned();
        let city = city.or_else(|| Some(&index.cities[*index.city_of.get(&place.id)?]));
        let region = match city {
            Some(_) => None,
            None => index.name_at((place.lat, place.lng)),
        };
        MapPlaceItem {
            place: place.to_card(reasons.remove(&place.id), seasons.unwrap_or_default()),
            city: city.map(|city| city.name.clone()),
            region: region.map(|(name, _)| name.to_owned()),
            themes: of_place
                .filter(is_sure)
                .map(|theme| theme.name.clone())
                .collect(),
        }
    });
    let places = places.collect();

    let center = Some(bounds.middle()).filter(|_| bounds.side_km() <= MAX_NAMED_KM);
    let center = center.and_then(|at| index.name_at(at));
    Ok(MapPicksResponse {
        bounds,
        center: MapCenter {
            name: center.map(|(name, _)| name.to_owned()),
            city: center.and_then(|(_, city)| city.map(|city| city.name.clone())),
        },
        places,
        has_more: skipped.saturating_add(page_size) < total,
        total,
    })
}
