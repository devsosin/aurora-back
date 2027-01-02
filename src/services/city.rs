//! The first screens of a city: a short chosen list of places per view, and real routes.
//! The rules are those of DATA_PLAN.md 5.1 in aurora-collector.

use std::collections::{HashMap, HashSet};

use anyhow::Context;
use sqlx::{types::Json, FromRow, PgPool};

use crate::{
    dto::city::{
        CityOverviewItem, CityPicksQuery, CityPicksResponse, CityPlaceItem, CityRouteItem,
        CityRoutesQuery, CityRoutesResponse, ClosedReason, CompanionStat, DayTrip, PlaceReason,
        PlaceSeason, RouteStop, SeasonalPlaces, StopPlace, ThemeCount, ViewStatus,
    },
    dto::place::{PlaceInCity, PlaceStatus, StatusKind},
    error::{AppError, AppResult},
    services::{
        article::repeats_merged,
        fact,
        map::{distance_km, MapCache},
        place::{self, PLACE_LINES_SQL},
        season::{self, Season},
        theme::{self, Theme, LINES_SQL},
    },
};

// ── Thresholds ────────────────────────────────────────────────────────────────

/// Authors a place needs in any chosen list; of that companion in a companion view.
const MIN_PLACE_AUTHORS: i64 = 5;
/// Longest chosen list, not counting `FAMOUS_DAY_TRIPS` that are added to it.
const MAX_PICKS: usize = 20;
/// First visit: share of the city's authors that a place needs.
const FIRST_VISIT_SHARE: f64 = 0.05;
const FIRST_VISIT_SIGHTS: usize = 12;
const FIRST_VISIT_FOOD: usize = 3;
const MIN_LIFT: f64 = 1.3;
/// Authors a companion view needs to open.
const MIN_VIEW_AUTHORS: i64 = 25;
/// Places any view needs to open, facilities included. `top` of a thin city needs only a sight, and
/// its chosen list is filled up to this length.
const MIN_VIEW_PLACES: usize = 8;
/// Authors a place needs to fill the chosen list of a thin city.
const MIN_FILL_AUTHORS: i64 = 2;
/// Authors a restaurant or cafe needs to fill a short list of `FOOD_THEMES`, in any city.
const MIN_FOOD_FILL_AUTHORS: i64 = 3;
/// Places farther from the middle of the city are none of its own. Its lists have them only as day
/// trips. See `city_radius_m`.
pub(super) const CITY_RADIUS_M: f64 = 40_000.0;
/// Cities whose shape `CITY_RADIUS_M` does not fit, with their own radius. 제주 is a whole island:
/// 성산일출봉 and 우도 are about 40 km from the middle of its places.
const OWN_RADII: [(&str, f64); 1] = [("제주", 60_000.0)];
/// As the articles write the home country. Its cities have their own `DOMESTIC_` rules.
pub(super) const DOMESTIC_COUNTRIES: [&str; 2] = ["한국", "대한민국"];
/// The same for a main sight: one that this share of the authors who wrote about this city only
/// name, and no fewer than `MIN_PLACE_AUTHORS`. Such a sight stays also when another city is nearer.
const MAIN_SIGHT_RADIUS_M: f64 = 100_000.0;
const MAIN_SIGHT_SHARE: f64 = 0.25;
/// A day trip is a sight that `MIN_PLACE_AUTHORS` authors who wrote about this city only name: those
/// of a tour through several cities may just pass through. The farthest one is Mont-Saint-Michel, at
/// 283 km from Paris; behind it are places of another trip.
const DAY_TRIP_RADIUS_M: f64 = 300_000.0;
/// The same in the home country, thin cities included: 부산 and 경주 are a day trip apart, a trip to
/// another region is none.
const DOMESTIC_DAY_TRIP_RADIUS_M: f64 = 120_000.0;
/// The same for a thin city, where fewer authors are enough if they are this share. So few say less,
/// hence the shorter way.
const THIN_DAY_TRIP_AUTHORS: i64 = 3;
const THIN_DAY_TRIP_SHARE: f64 = 0.1;
const THIN_DAY_TRIP_RADIUS_M: f64 = 150_000.0;
/// Longest part of a chosen list that is day trips: the city itself stays in front.
const MAX_DAY_TRIPS: usize = 5;
/// Day trips this close to each other are one trip, of which a list shows only so many places.
const SAME_TRIP_KM: f64 = 10.0;
const MAX_OF_SAME_TRIP: usize = 2;
/// Places with a season label that a city needs before it shows them by season.
const MIN_SEASONAL_PLACES: usize = 2;
/// Known places that make an article a route.
const MIN_ROUTE_PLACES: i64 = 3;

const DEFAULT_PAGE_SIZE: i64 = 20;
const DEFAULT_ROUTES: i64 = 10;
const MAX_PAGE_SIZE: i64 = 50;

/// Never in a list of places to visit.
const EXCLUDED_CATEGORIES: [&str; 2] = ["교통시설", "숙소"];
pub(super) const SIGHT_CATEGORIES: [&str; 3] = ["관광명소", "액티비티/테마파크", "액티비티"];
const FOOD_CATEGORIES: [&str; 2] = ["식당", "카페"];

/// Other spellings of a city in the articles, then the one that is shown.
const CITY_SPELLINGS: [(&str, &str); 24] = [
    ("타이페이", "타이베이"),
    ("상해", "상하이"),
    ("북경", "베이징"),
    ("칭따오", "칭다오"),
    ("청도", "칭다오"),
    ("다롄", "대련"),
    ("심천", "선전"),
    ("서안", "시안"),
    ("동경", "도쿄"),
    ("키타큐슈", "기타큐슈"),
    ("큐슈", "규슈"),
    ("쿠알라룸프르", "쿠알라룸푸르"),
    ("호찌민", "호치민"),
    ("냐짱", "나트랑"),
    ("크라비", "끄라비"),
    ("꼬사무이", "코사무이"),
    ("발리 우붓", "우붓"),
    ("하와이 오아후", "오아후"),
    ("LA", "로스앤젤레스"),
    ("로스엔젤레스", "로스앤젤레스"),
    ("라스베이거스", "라스베가스"),
    ("프랑크프루트", "프랑크푸르트"),
    ("빈", "비엔나"),
    ("신베이시", "신베이"),
];

/// Well-known cities without a sight of `MIN_PLACE_AUTHORS` authors yet. They are listed with one of
/// `MIN_FILL_AUTHORS`.
const WELL_KNOWN_CITIES: [&str; 18] = [
    "리스본",
    "비엔나",
    "베네치아",
    "프라하",
    "부다페스트",
    "베른",
    "말라가",
    "멜버른",
    "라스베가스",
    "고베",
    "히로시마",
    "가고시마",
    "타이난",
    "페낭",
    "자카르타",
    "마닐라",
    "광저우",
    "시안",
];

/// Areas with a sight of enough authors that are no city to choose: regions, and villages whose
/// sights are those of the city next to them.
const NO_CITIES: [&str; 5] = [
    "남해",
    "예산",
    "하와이 빅아일랜드",
    // Interlaken
    "그린델발트",
    // Taipei
    "단수이",
];

/// Famous day trips by city and place ID that `top` has in any case, and `first` if they have its
/// share. Most articles about Europe are about several cities, so those about one city only name such
/// a sight too rarely. One that does not get in by its own rank is added to the list, which is then
/// longer than usual: nothing gives way. The order and the limits of day trips stay. The number of people counts like that of the other places of the city: in a rich one the
/// authors who wrote about this city only (Paris, Rome), in a thin one also those who wrote about
/// several cities (Seville). No other day trip of a thin city counts the latter.
const FAMOUS_DAY_TRIPS: [(&str, i32); 4] = [
    ("파리", 8765),   // 몽생미셸
    ("로마", 10863),  // 폼페이
    ("로마", 10865),  // 포지타노
    ("세비야", 8864), // 누에보다리, the main sight of 론다
];

/// How people get to a day trip, by place ID: the most usual way first, at most two of "tour", "car",
/// "train" and "bus". Not here = unknown. Read by hand in the lines about the place and the summaries
/// of the articles. The source is how many authors at least say so about the place, "area" with the
/// number for the whole area where the place is, or the owner. It leaves out tours that are only
/// something to do there: a jeep, whale sharks, a cruise, hopping between islands.
const WAYS_THERE: [(i32, &[&str]); 20] = [
    (3124, &["tour"]),        // 담넌사두억: 6
    (3105, &["tour"]),        // 위험한 기찻길 시장: 6
    (590, &["tour"]),         // 아유타야: 5
    (5503, &["tour"]),        // 렘뿌양 사원: 7
    (5467, &["tour"]),        // 바투르 산: 5, at sunrise or sunset
    (959, &["tour"]),         // 오슬롭: 4
    (4231, &["tour"]),        // 하롱베이: 7
    (917, &["tour"]),         // 초콜릿힐: 9
    (3748, &["tour"]),        // 피피섬: 6
    (10776, &["tour"]),       // 블루마운틴 국립공원: 3
    (308, &["tour"]),         // 유후인: 7
    (542, &["tour"]),         // 킨린코 호수: area 23 (유후인)
    (1681, &["tour"]),        // 유후인 유노츠보 거리: area 23 (유후인)
    (4306, &["tour"]),        // 판랑 탄욜리 사막: 16
    (1779, &["tour", "car"]), // 흰수염폭포: tour 4, car area 4 (비에이)
    (2348, &["tour", "car"]), // 청의 호수: tour 2, car area 4 (비에이)
    (8765, &["tour"]),        // 몽생미셸: 7, and the owner
    (10863, &["tour"]),       // 폼페이: 5, and the owner
    (10865, &["tour"]),       // 포지타노: 5, and the owner
    (8864, &["tour", "car"]), // 누에보다리: owner
];

/// Places that are only the city itself under another name than the city's, as (city, place name).
const OTHER_CITY_NAMES: [(&str, &str); 2] =
    [("보라카이", "보라카이 섬"), ("말라가", "말라가 센트로")];

/// Towns that are stored as a place next to their own sights, by name. They are in no chosen list,
/// but on the later pages and in the search.
const TOWNS: [&str; 1] = ["벳푸"];

/// Shops with many branches: a list shows one of them. Written like `place_name_norm` does.
const CHAINS: [&str; 33] = [
    "돈키",
    "이치란",
    "딘타이펑",
    "까르푸",
    "롯데마트",
    "키키레스토랑",
    "라뜰리에",
    "세븐일레븐",
    "스타벅스",
    "패밀리마트",
    "훼미리마트",
    "로손",
    "왓슨스",
    "맥도날드",
    "버거킹",
    "다이소",
    "유니클로",
    "무인양품",
    "마츠모토키요시",
    "다이코쿠드럭",
    "콩카페",
    "파이브가이즈",
    "크리스피크림",
    "하이디라오",
    "팝마트",
    "올리브영",
    "루이싱커피",
    "블루보틀",
    "칼디",
    "차트라뮤",
    "애프터유",
    "mk수끼",
    "빅c",
];

/// Kinds that say too little: both malls that people travel for and places for an errand have them.
const MIXED_CATEGORIES: [&str; 2] = ["쇼핑몰", "기타"];
/// Places of `MIXED_CATEGORIES` that serve a trip and are no reason for one, by a part of the name.
/// Written like `place_name_norm` does. Not here: "마켓" and "시장", which are sights as often.
const FACILITIES: [&str; 76] = [
    // Changing money
    "환전",
    // Groceries and daily needs
    "마트",
    "슈퍼마켓",
    "supermarket",
    "편의점",
    "까르푸",
    "빅c",
    "로피아",
    "빈땅마켓",
    "mercadona",
    "메르카도나",
    "고메마켓",
    "세븐일레븐",
    "로손",
    "돈키",
    // Supermarkets of Europe. Not plain "coop" ("Cooper's", "Coop's") or "aldi" ("KALDI").
    "migros",
    "미그로스",
    "알버트하인",
    "albertheij",
    "coopmart",
    "coopsupermarkt",
    "carrefour",
    "카르푸",
    "까르프",
    "aldisüd",
    "슈퍼aldi",
    "알디",
    "lidl",
    "리들",
    "penny",
    "sparhrvatska",
    "conad",
    "kaufland",
    "netto",
    "rema1000",
    "jumbo",
    "윰보",
    "esselunga",
    "icamaxi",
    "슈퍼rewe",
    "auchan",
    "amanhecer",
    "meusuper",
    // Supermarkets of Japan, Australia and America. Not "이온": its malls are a reason to go.
    "푸지마켓",
    "마루요시센터",
    "울워스",
    "콜스",
    "kmart",
    "트레이더스조",
    "랄프스",
    // Medicine and cosmetics
    "약국",
    "드럭스토어",
    "왓슨스",
    "올리브영",
    "마츠모토키요시",
    "다이코쿠드럭",
    "dmdrog",
    "dmdrug",
    "dm디엠",
    "dm뉘른베르크",
    "rossmann",
    "로스만",
    "boots",
    "druni",
    "drogaria",
    // Souvenir shops
    "기념품",
    "gift",
    "엘스토어",
    "souvenir",
    "aufco",
    "jp슈퍼스토어",
    "meiadúzia",
    // Transit
    "국제공항",
    "면세점",
    "t갤러리아",
    // A hotel that is not stored as one
    "인터컨티넨탈",
];
/// The same at the end of the name only: the bar of a hotel can be a reason to go.
/// "dm" is a drugstore: not anywhere in a name, as in "landmark".
const FACILITY_ENDINGS: [&str; 3] = ["호텔", "리조트", "dm"];
/// At the start of the name only: "Brewery" has it too.
const FACILITY_STARTS: [&str; 1] = ["rewe"];
/// At the end of the name, in the home country only. Not "역": many shops have the name of a station,
/// and stations are left out by their category.
const DOMESTIC_FACILITY_ENDINGS: [&str; 4] = ["터미널", "휴게소", "주차장", "공항"];
/// Has the name of a facility and is none: a toy shop.
const NO_FACILITY: &str = "팝마트";

// ── Shared SQL ────────────────────────────────────────────────────────────────

/// The blog a post is in, for counting people instead of posts. It never leaves the server.
pub(crate) const AUTHOR_SQL: &str =
    r"COALESCE(lower(substring(a.link FROM 'blog\.naver\.com/([^/?]+)/\d')), a.link)";

/// Who the author went with, as the keys of `COMPANIONS`. Empty = the article does not say, or
/// only lets one guess. An article with two kinds counts for both.
pub(crate) const COMPANIONS_SQL: &str = "CASE WHEN a.companion LIKE '%추정%' THEN '{}'
    ELSE array_remove(ARRAY[
        CASE WHEN a.companion LIKE '%부모님%' THEN 'parents' END,
        CASE WHEN a.companion LIKE '%아이%' THEN 'kids' END,
        CASE WHEN a.companion ~ '연인|부부|배우자' THEN 'couple' END,
        CASE WHEN a.companion LIKE '%친구%' THEN 'friends' END,
        CASE WHEN a.companion LIKE '%나홀로%' THEN 'solo' END
    ]::text[], NULL) END";

/// Whether the article says who the author went with, also someone without a view: a group.
pub(super) const COMPANION_KNOWN_SQL: &str =
    "(a.companion IS NOT NULL AND a.companion !~ '추정|^(null)?$')";

/// Which line about a place to show first, over the columns `companions`, `text`, `quality`,
/// `mention_id` and, from `theme::LINES_SQL`, `fits` and `rank`: about an asked theme, of the
/// companion in `$2` if asked, not one that advises against the place, one that says more than when
/// the author went, then of the best article.
pub(crate) const REASON_ORDER_SQL: &str = "COALESCE(fits, FALSE) DESC,
    ($2::text IS NOT NULL AND $2 = ANY(companions)) DESC,
    text ~ '비추천|추천하지', rank NULLS LAST, quality DESC NULLS LAST, mention_id";

// ── Views ─────────────────────────────────────────────────────────────────────

const COMPANIONS: [Companion; 5] = [
    Companion {
        key: "parents",
        label: "부모님",
    },
    Companion {
        key: "kids",
        label: "아이",
    },
    Companion {
        key: "couple",
        label: "연인",
    },
    Companion {
        key: "friends",
        label: "친구",
    },
    Companion {
        key: "solo",
        label: "혼자",
    },
];

struct Companion {
    key: &'static str,
    label: &'static str,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum View {
    Top,
    First,
    /// Position in `COMPANIONS`
    With(usize),
    Repeat,
}

impl View {
    pub(super) const ALL: [View; 8] = [
        View::Top,
        View::First,
        View::With(0),
        View::With(1),
        View::With(2),
        View::With(3),
        View::With(4),
        View::Repeat,
    ];

    fn key(self) -> &'static str {
        match self {
            View::Top => "top",
            View::First => "first",
            View::With(who) => COMPANIONS[who].key,
            View::Repeat => "repeat",
        }
    }

    pub(super) fn parse(key: &str) -> AppResult<Self> {
        Self::ALL
            .into_iter()
            .find(|view| view.key() == key)
            .ok_or_else(|| AppError::Validation(format!("알 수 없는 보기입니다: {key}")))
    }

    pub(super) fn companion(self) -> Option<&'static str> {
        match self {
            View::With(who) => Some(COMPANIONS[who].key),
            _ => None,
        }
    }
}

// ── Statistics of a city ──────────────────────────────────────────────────────

/// One place of a city. The columns of the city are the same in all its rows.
#[derive(Debug, FromRow)]
pub(super) struct PlaceRow {
    pub(super) city: String,
    pub(super) country: Option<String>,
    pub(super) city_lat: f64,
    pub(super) city_lng: f64,
    pub(super) article_count: i64,
    pub(super) city_authors: i64,
    /// Authors who say who they went with
    pub(super) city_known: i64,
    /// Per companion, in the order of `COMPANIONS`
    pub(super) city_with: Vec<i64>,
    pub(super) id: i32,
    pub(super) name: String,
    /// As `place_name_norm` writes it
    pub(super) name_norm: String,
    pub(super) category: String,
    pub(super) lat: f64,
    pub(super) lng: f64,
    pub(super) authors: i64,
    pub(super) known: i64,
    pub(super) with: Vec<i64>,
    pub(super) has_reason: bool,
    pub(super) line: Option<String>,
    pub(super) status: Option<Json<PlaceStatus>>,
    /// Whether the articles about this city only are too few for its lists, so that those about
    /// several cities count too. The same in all rows of the city
    pub(super) is_thin: bool,
    /// Whether so many go there that it belongs to the city from farther away (`MAIN_SIGHT_SHARE`)
    pub(super) is_main_sight: bool,
    /// How far a day trip is from the middle of the city. None for the places of the city itself
    pub(super) day_trip_km: Option<f64>,
    /// Whether the city is in `DOMESTIC_COUNTRIES`. Without a city, whether most of the articles
    /// about the place are
    pub(super) is_domestic: bool,
}

impl PlaceRow {
    /// How much more often the authors with this companion name the place than all who say who
    /// they went with.
    pub(super) fn lift(&self, who: usize) -> Option<f64> {
        // A place outside of the cities has nobody to compare with.
        if self.with[who] < MIN_PLACE_AUTHORS || self.city_known == 0 {
            return None;
        }
        let of_companion = self.with[who] as f64 / self.city_with[who] as f64;
        let of_known = self.known as f64 / self.city_known as f64;
        Some(of_companion / of_known)
    }

    fn companions(&self) -> Vec<CompanionStat> {
        COMPANIONS
            .iter()
            .enumerate()
            .map(|(who, companion)| CompanionStat {
                companion: companion.key,
                author_count: self.with[who],
                lift: self.lift(who).map(|lift| (lift * 100.0).round() / 100.0),
            })
            .collect()
    }

    pub(super) fn is_listed(&self) -> bool {
        !EXCLUDED_CATEGORIES.contains(&self.category.as_str())
    }

    /// Whether it closed for good. Such a place counts when a view opens and is in no list.
    pub(super) fn is_closed(&self) -> bool {
        self.status
            .as_ref()
            .is_some_and(|status| status.kind == StatusKind::Closed)
    }

    /// Whether it is a place of the city, and not only one that its travellers go to for a day.
    pub(super) fn is_of_city(&self) -> bool {
        self.day_trip_km.is_none() || self.is_main_sight
    }

    fn is_sight(&self) -> bool {
        SIGHT_CATEGORIES.contains(&self.category.as_str())
    }

    pub(super) fn chain(&self) -> Option<&'static str> {
        CHAINS
            .into_iter()
            .find(|chain| self.name_norm.contains(chain))
    }

    /// Whether a list has room for only one of the two: the same place or chain.
    fn is_same(&self, other: &PlaceRow) -> bool {
        self.id == other.id || (self.chain().is_some() && self.chain() == other.chain())
    }

    /// Whether one goes there for an errand and not for the place itself.
    pub(super) fn is_facility(&self) -> bool {
        let name = &self.name_norm;
        MIXED_CATEGORIES.contains(&self.category.as_str())
            && !name.contains(NO_FACILITY)
            && (FACILITIES.iter().any(|part| name.contains(part))
                || FACILITY_ENDINGS.iter().any(|end| name.ends_with(end))
                || FACILITY_STARTS.iter().any(|start| name.starts_with(start))
                || self.is_domestic
                    && DOMESTIC_FACILITY_ENDINGS
                        .iter()
                        .any(|end| name.ends_with(end)))
    }

    /// Whether it is only the city `city` itself, as in "a base for trips", by its name.
    fn is_named_as(&self, city: &str) -> bool {
        let norm = |name: &str| name.split_whitespace().collect::<String>().to_lowercase();
        let others = CITY_SPELLINGS
            .into_iter()
            .chain(OTHER_CITY_NAMES.map(|(city, name)| (name, city)))
            .filter_map(|(name, of)| (of == city).then_some(name));
        others
            .chain([city])
            .any(|name| norm(name) == self.name_norm)
    }

    /// Whether it is only the city whose place it is here. Such a place is in no list of that city,
    /// and only counts when a view opens. Another city may have it, as a day trip for example.
    fn is_own_city(&self) -> bool {
        self.is_named_as(&self.city)
    }

    /// Whether it is only the name of a town whose sights are places too.
    fn is_town(&self) -> bool {
        TOWNS.contains(&self.name.as_str())
    }

    fn is_famous_day_trip(&self) -> bool {
        FAMOUS_DAY_TRIPS.contains(&(self.city.as_str(), self.id))
    }

    pub(super) fn to_card(
        &self,
        reason: Option<PlaceReason>,
        seasons: Vec<PlaceSeason>,
    ) -> CityPlaceItem {
        CityPlaceItem {
            id: self.id,
            name: self.name.clone(),
            category: self.category.clone(),
            lat: self.lat,
            lng: self.lng,
            author_count: self.authors,
            line: self.line.clone(),
            status: self.status.as_ref().map(|Json(status)| status.clone()),
            reason,
            companions: self.companions(),
            seasons,
            day_trip: self.day_trip_km.map(|km| DayTrip {
                distance_km: km.round() as i64,
                by: way_there(self.id),
            }),
        }
    }
}

/// How far from its middle the places of a city are its own.
pub(super) fn city_radius_m(city: &str) -> f64 {
    let mut own = OWN_RADII.into_iter();
    own.find(|(name, _)| *name == city)
        .map_or(CITY_RADIUS_M, |(_, metres)| metres)
}

fn way_there(place_id: i32) -> Option<&'static [&'static str]> {
    let mut ways = WAYS_THERE.into_iter();
    ways.find(|(id, _)| *id == place_id).map(|(_, by)| by)
}

pub(super) fn spellings() -> (Vec<&'static str>, Vec<&'static str>) {
    CITY_SPELLINGS.into_iter().unzip()
}

/// The authors of `table` per companion, in the order of `COMPANIONS`.
pub(super) fn with_sql(table: &str) -> String {
    let count = |c: &Companion| {
        format!(
            "count(DISTINCT {table}.author) FILTER (WHERE '{}' = ANY({table}.who))",
            c.key
        )
    };
    format!("ARRAY[{}]", COMPANIONS.each_ref().map(count).join(", "))
}

fn shown_city(name: &str) -> &str {
    let name = name.trim();
    CITY_SPELLINGS
        .into_iter()
        .find(|(spelling, _)| *spelling == name)
        .map_or(name, |(_, city)| city)
}

/// The middle of a listed city.
#[derive(Debug, Clone)]
pub(super) struct Center {
    pub(super) name: String,
    pub(super) lat: f64,
    pub(super) lng: f64,
}

impl Center {
    /// Whether the place is only this city itself. The distance keeps apart what merely has its
    /// name, like a restaurant in another country.
    pub(super) fn is_only(&self, place: &PlaceRow) -> bool {
        let metres = distance_km((self.lat, self.lng), (place.lat, place.lng)) * 1000.0;
        place.is_named_as(&self.name) && metres <= MAIN_SIGHT_RADIUS_M
    }

    pub(super) fn of(rows: &[PlaceRow]) -> Self {
        Center {
            name: rows[0].city.clone(),
            lat: rows[0].city_lat,
            lng: rows[0].city_lng,
        }
    }
}

/// The cities to choose from, each with its places: the rich ones, then the thin ones, whose numbers
/// also count articles about several cities. In both, the most authors first.
/// A rich city keeps all places within its reach: its own articles say that people go there. In a
/// thin one, a place that is nearer to another city of the list belongs to that one.
pub(super) async fn listed_cities(db: &PgPool) -> AppResult<Vec<Vec<PlaceRow>>> {
    let mut cities = by_city(place_rows(db, None, None).await?);
    cities.retain(|rows| is_open(rows));
    let mut centers: Vec<Center> = cities.iter().map(|rows| Center::of(rows)).collect();
    let mut thin = by_city(place_rows(db, None, Some(&centers)).await?);
    // First without what the rich cities have: only what is left can make a city.
    for of_all in [false, true] {
        if of_all {
            centers.extend(thin.iter().map(|rows| Center::of(rows)));
        }
        for rows in &mut thin {
            leave_to_nearer(rows, &centers);
        }
        thin.retain(|rows| is_open(rows));
    }
    cities.extend(thin);
    Ok(cities)
}

/// The places of one city, listed or not, with the same numbers as in `listed_cities`.
async fn rows_of_city(db: &PgPool, map: &MapCache, city: &str) -> AppResult<Vec<PlaceRow>> {
    let rows = place_rows(db, Some(city), None).await?;
    if rows.is_empty() || is_open(&rows) {
        return Ok(rows);
    }
    let mut others = map.centers(db).await?;
    others.retain(|other| other.name != city);
    let mut rows = place_rows(db, Some(city), Some(&others)).await?;
    leave_to_nearer(&mut rows, &others);
    Ok(rows)
}

/// Takes the places out of a thin city that are nearer to another one, except its main sights and
/// day trips.
fn leave_to_nearer(rows: &mut Vec<PlaceRow>, centers: &[Center]) {
    rows.retain(|p| {
        let to = |lat, lng| distance_km((lat, lng), (p.lat, p.lng));
        let to_city = to(p.city_lat, p.city_lng);
        let mut others = centers.iter().filter(|other| other.name != p.city);
        p.is_main_sight
            || p.day_trip_km.is_some()
            || others.all(|other| to(other.lat, other.lng) >= to_city)
    });
}

fn by_city(rows: Vec<PlaceRow>) -> Vec<Vec<PlaceRow>> {
    let mut cities: Vec<Vec<PlaceRow>> = Vec::new();
    for row in rows {
        match cities.last_mut() {
            Some(rows) if rows[0].city == row.city => rows.push(row),
            _ => cities.push(vec![row]),
        }
    }
    cities
}

/// Whether the city has a first screen: only then it is listed.
fn is_open(rows: &[PlaceRow]) -> bool {
    let places: Vec<_> = rows.iter().filter(|p| p.is_listed()).collect();
    status(View::Top, &places).open
}

/// The places within reach of a city and its day trips, or those of every city with enough authors
/// for a list. Counts articles about that city only, and people instead of articles, after merging
/// places.
/// With `others`, for thin cities: counts articles about several cities too, and leaves out those
/// other cities. The middle of a city and its day trips always come from the articles about that
/// city only, except `FAMOUS_DAY_TRIPS`.
/// Sorted by city, then by authors. Sorting by the rules of a language would take half of the time
/// for all cities, hence "C".
async fn place_rows(
    db: &PgPool,
    city: Option<&str>,
    others: Option<&[Center]>,
) -> AppResult<Vec<PlaceRow>> {
    let (spelled, shown) = spellings();
    let is_thin = others.is_some();
    let others = others.unwrap_or_default();
    let names: Vec<&str> = others.iter().map(|city| city.name.as_str()).collect();
    let names_of = if is_thin {
        "SELECT DISTINCT unnest(a.city) AS name"
    } else {
        "SELECT a.city[1] AS name WHERE cardinality(a.city) = 1"
    };
    let (famous_of, famous): (Vec<&str>, Vec<i32>) = FAMOUS_DAY_TRIPS.into_iter().unzip();
    let (radius_of, radii): (Vec<&str>, Vec<f64>) = OWN_RADII.into_iter().unzip();
    let sql = format!(
        r#"
        WITH article AS MATERIALIZED (
            SELECT DISTINCT ON (a.id, COALESCE(s.city, c.name))
                a.id, COALESCE(s.city, c.name) COLLATE "C" AS city, a.country[1] AS country,
                ({AUTHOR_SQL}) COLLATE "C" AS author, {COMPANIONS_SQL} AS who,
                {COMPANION_KNOWN_SQL} AS known, cardinality(a.city) = 1 AS is_only
            FROM tb_article_metadata a
            CROSS JOIN LATERAL ({names_of}) AS c
            LEFT JOIN unnest($2::text[], $3::text[]) AS s(spelled, city) ON s.spelled = c.name
            WHERE ($1::text IS NULL OR COALESCE(s.city, c.name) = $1)
              AND COALESCE(s.city, c.name) <> ALL($6)
        ), city AS (
            SELECT a.city,
                mode() WITHIN GROUP (ORDER BY a.country) FILTER (WHERE a.is_only) AS country,
                count(*) AS article_count,
                count(DISTINCT a.author) AS city_authors,
                count(DISTINCT a.author) FILTER (WHERE a.is_only) AS own_authors,
                count(DISTINCT a.author) FILTER (WHERE a.known) AS city_known,
                {city_with} AS city_with
            FROM article a
            GROUP BY a.city
            HAVING $1 IS NOT NULL OR count(DISTINCT a.author) >= $4 OR a.city = ANY($7)
        ), visit AS MATERIALIZED (
            SELECT a.city, a.id, a.author, a.who, a.known, a.is_only,
                COALESCE(r.new_place_id, mp.place_id) AS place_id,
                bool_or(btrim(mp.review_context) <> '') AS has_reason
            FROM article a
            JOIN city c ON c.city = a.city
            JOIN tb_mentioned_place mp ON mp.article_id = a.id AND mp.place_id IS NOT NULL
            LEFT JOIN tb_place_redirect r ON r.old_place_id = mp.place_id
            GROUP BY 1, 2, 3, 4, 5, 6, 7
        ), middle AS (
            SELECT v.city,
                percentile_cont(0.5) WITHIN GROUP (ORDER BY ST_Y(p.geom)) AS lat,
                percentile_cont(0.5) WITHIN GROUP (ORDER BY ST_X(p.geom)) AS lng
            FROM visit v JOIN tb_place p ON p.id = v.place_id
            WHERE v.is_only
            GROUP BY v.city
        ), reach AS (
            SELECT c.city, COALESCE(own.metres, $5) AS radius,
                COALESCE(c.country = ANY($18), FALSE) AS is_domestic
            FROM city c
            LEFT JOIN unnest($19::text[], $20::float8[]) AS own(city, metres) ON own.city = c.city
        ), way AS MATERIALIZED (
            SELECT v.city, v.place_id, r.radius,
                ST_DistanceSphere(p.geom, ST_SetSRID(ST_MakePoint(m.lng, m.lat), 4326)) AS metres
            FROM (SELECT DISTINCT city, place_id FROM visit) AS v
            JOIN middle m ON m.city = v.city
            JOIN reach r ON r.city = v.city
            JOIN tb_place p ON p.id = v.place_id
        ), stat AS (
            SELECT v.city, v.place_id, way.metres,
                count(DISTINCT v.author) AS authors,
                count(DISTINCT v.author) FILTER (WHERE v.is_only) AS own_authors,
                count(DISTINCT v.author) FILTER (WHERE v.known) AS known,
                {place_with} AS with_whom,
                COALESCE(bool_or(v.has_reason), FALSE) AS has_reason
            FROM visit v
            JOIN way ON way.city = v.city AND way.place_id = v.place_id
            WHERE v.is_only OR way.metres <= way.radius
                OR (v.city, v.place_id) IN (SELECT * FROM unnest($16::text[], $17::int[]))
            GROUP BY v.city, v.place_id, way.metres
        )
        SELECT c.city, c.country, m.lat AS city_lat, m.lng AS city_lng,
            c.article_count, c.city_authors, c.city_known, c.city_with,
            p.id, p.name, p.category,
            p.name_norm,
            ST_Y(p.geom) AS lat, ST_X(p.geom) AS lng,
            s.authors, s.known, s.with_whom AS "with", s.has_reason, line.line,
            today.status, $8 AS is_thin, main.is_main_sight,
            CASE WHEN s.metres > r.radius THEN s.metres / 1000 END AS day_trip_km,
            r.is_domestic
        FROM stat s
        JOIN city c ON c.city = s.city
        JOIN middle m ON m.city = s.city
        JOIN reach r ON r.city = s.city
        JOIN tb_place p ON p.id = s.place_id
        LEFT JOIN {PLACE_LINES_SQL} AS line ON line.place_id = p.id
        LEFT JOIN {statuses} AS today ON today.place_id = p.id
        CROSS JOIN LATERAL (
            SELECT p.category = ANY($9) AND s.own_authors >= $4 AND s.metres <= $11
                AND s.own_authors >= $10 * c.own_authors AS is_main_sight
        ) AS main
        CROSS JOIN LATERAL (
            SELECT CASE WHEN r.is_domestic THEN $21 ELSE $12 END AS metres
        ) AS trip
        WHERE s.metres <= r.radius OR p.category = ANY($9) AND (
            s.own_authors >= $4 AND s.metres <= trip.metres
            OR $8 AND s.own_authors >= $13 AND s.own_authors >= $14 * c.own_authors
                AND s.metres <= LEAST($15, trip.metres)
        ) OR (c.city, p.id) IN (SELECT * FROM unnest($16::text[], $17::int[]))
        ORDER BY c.city_authors DESC, c.city, s.authors DESC, p.id
        "#,
        city_with = with_sql("a"),
        place_with = with_sql("v"),
        statuses = fact::statuses_sql(),
    );
    let query = sqlx::query_as(&sql)
        .bind(city)
        .bind(spelled)
        .bind(shown)
        .bind(MIN_PLACE_AUTHORS)
        .bind(CITY_RADIUS_M)
        .bind(names)
        .bind(if is_thin { &WELL_KNOWN_CITIES[..] } else { &[] })
        .bind(is_thin)
        .bind(&SIGHT_CATEGORIES[..])
        .bind(MAIN_SIGHT_SHARE)
        .bind(MAIN_SIGHT_RADIUS_M)
        .bind(DAY_TRIP_RADIUS_M)
        .bind(THIN_DAY_TRIP_AUTHORS)
        .bind(THIN_DAY_TRIP_SHARE)
        .bind(THIN_DAY_TRIP_RADIUS_M)
        .bind(famous_of)
        .bind(famous)
        .bind(&DOMESTIC_COUNTRIES[..])
        .bind(radius_of)
        .bind(radii)
        .bind(DOMESTIC_DAY_TRIP_RADIUS_M);
    let rows = if is_thin {
        // Postgres expects far too many rows and would compile the query, which takes most of the
        // time.
        let mut tx = db.begin().await?;
        sqlx::query("SET LOCAL jit = off").execute(&mut *tx).await?;
        let rows = query.fetch_all(&mut *tx).await;
        tx.commit().await?;
        rows
    } else {
        query.fetch_all(db).await
    };
    let rows = rows.context("도시 장소 집계 중 오류가 발생했습니다.")?;
    Ok(rows)
}

// ── Choosing ──────────────────────────────────────────────────────────────────

/// How many of the asked themes a place has, then how many people mention them, summed over the
/// themes. Places with more go first.
pub(super) type Match = (usize, i64);

/// Places with the same season label.
struct SeasonalGroup<'a> {
    when: &'static str,
    what: &'a str,
    /// With the people who stand for the label there
    places: Vec<(i64, &'a PlaceRow)>,
}

impl<'a> SeasonalGroup<'a> {
    fn order(&self) -> (Option<usize>, std::cmp::Reverse<usize>, &'a str) {
        let most_first = std::cmp::Reverse(self.places.len());
        (season::order(self.when), most_first, self.what)
    }
}

pub(super) fn match_of(themes: &[Theme], asked: impl Fn(&str) -> bool, min_score: i16) -> Match {
    let of_place = themes.iter();
    let asked = of_place.filter(|theme| theme.score >= min_score && asked(&theme.name));
    asked.fold((0, 0), |(count, authors), theme| {
        (count + 1, authors + i64::from(theme.author_count))
    })
}

/// How long the chosen list of the view is with each theme alone.
fn theme_counts(
    view: View,
    places: &[&PlaceRow],
    themes_of: &HashMap<i32, Vec<Theme>>,
) -> Vec<ThemeCount> {
    let count = |name: &'static str| {
        let is_sure = |theme: &Theme| theme.name == name && theme.score >= theme::MIN_SCORE;
        let of_theme = places
            .iter()
            .copied()
            .filter(|p| themes_of[&p.id].iter().any(is_sure));
        let mut of_theme: Vec<_> = of_theme.collect();
        let chosen = if theme::FOOD_THEMES.contains(&name) {
            of_theme.retain(|p| p.day_trip_km.is_none());
            choose_food(view, &of_theme, &HashMap::new())
        } else {
            choose(view, &of_theme, &HashMap::new())
        };
        ThemeCount {
            name,
            place_count: chosen.len(),
        }
    };
    theme::THEMES.map(count).into()
}

/// The chosen list of a view, without facilities and towns: they stay on the later pages and in the
/// search.
/// `places` are those of one city, the most authors first; `themed` has what the places have of the
/// asked themes and moves places with more of it up. In `top` of a thin city, places with fewer
/// authors follow when the list is short. Its day trips follow also when it is not.
pub(super) fn choose<'a>(
    view: View,
    places: &[&'a PlaceRow],
    themed: &HashMap<i32, Match>,
) -> Vec<&'a PlaceRow> {
    let places: Vec<_> = places
        .iter()
        .copied()
        .filter(|p| !p.is_facility() && !p.is_own_city() && !p.is_town())
        .collect();
    let mut chosen = pass(view, &places, themed, MIN_PLACE_AUTHORS);
    let is_thin = places.first().is_some_and(|p| p.is_thin);
    if view == View::Top && is_thin {
        for place in pass(view, &places, themed, MIN_FILL_AUTHORS) {
            let is_day_trip = place.day_trip_km.is_some();
            let has_room = if is_day_trip {
                chosen.len() < MAX_PICKS && has_room_for_trip(&chosen, place)
            } else {
                let of_city = chosen.iter().filter(|p| p.day_trip_km.is_none());
                of_city.count() < MIN_VIEW_PLACES && chosen.len() < MAX_PICKS
            };
            if has_room && !chosen.iter().any(|other| other.is_same(place)) {
                chosen.push(place);
            }
        }
    }
    chosen
}

/// `choose` for `FOOD_THEMES`. In `top`, a list shorter than `MIN_VIEW_PLACES` is filled up with
/// restaurants and cafes that fewer people name, those with a line first.
fn choose_food<'a>(
    view: View,
    places: &[&'a PlaceRow],
    themed: &HashMap<i32, Match>,
) -> Vec<&'a PlaceRow> {
    let mut chosen = choose(view, places, themed);
    if view != View::Top || chosen.len() >= MIN_VIEW_PLACES {
        return chosen;
    }
    let mut more: Vec<_> = places
        .iter()
        .copied()
        .filter(|p| FOOD_CATEGORIES.contains(&p.category.as_str()))
        .filter(|p| p.has_reason && p.authors >= MIN_FOOD_FILL_AUTHORS)
        .collect();
    // Stable: `places` has the most authors first.
    more.sort_by_key(|p| p.line.is_none());
    for place in more {
        if chosen.len() < MIN_VIEW_PLACES && !chosen.iter().any(|other| other.is_same(place)) {
            chosen.push(place);
        }
    }
    chosen
}

/// Whether a list may have this day trip next to those that it has.
fn has_room_for_trip(chosen: &[&PlaceRow], place: &PlaceRow) -> bool {
    let trips = chosen.iter().filter(|p| p.day_trip_km.is_some());
    let is_same_trip = |other: &&&PlaceRow| {
        distance_km((other.lat, other.lng), (place.lat, place.lng)) <= SAME_TRIP_KM
    };
    trips.clone().count() < MAX_DAY_TRIPS && trips.filter(is_same_trip).count() < MAX_OF_SAME_TRIP
}

/// Whether a thin city is one to choose: with a sight that enough people name.
fn is_destination(places: &[&PlaceRow]) -> bool {
    let Some(city) = places.first().map(|p| p.city.as_str()) else {
        return false;
    };
    let min_authors = if WELL_KNOWN_CITIES.contains(&city) {
        MIN_FILL_AUTHORS
    } else {
        MIN_PLACE_AUTHORS
    };
    let is_reason = |p: &&PlaceRow| {
        p.is_sight()
            && p.is_of_city()
            && p.has_reason
            && p.authors >= min_authors
            && !p.is_closed()
            && !p.is_facility()
            && !p.is_own_city()
    };
    !NO_CITIES.contains(&city) && places.iter().any(is_reason)
}

/// The places that pass the rules of a view, in its order and no more than it shows. In `top` and
/// `first`, the famous day trips that did not get in are added.
fn pass<'a>(
    view: View,
    places: &[&'a PlaceRow],
    themed: &HashMap<i32, Match>,
    min_authors: i64,
) -> Vec<&'a PlaceRow> {
    let is_sure = |p: &PlaceRow| matches!(view, View::Top | View::First) && p.is_famous_day_trip();
    let mut passed: Vec<(&PlaceRow, f64)> = places
        .iter()
        .filter(|p| p.has_reason && (p.authors >= min_authors || is_sure(p)))
        .filter_map(|p| {
            let score = match view {
                View::Top => p.authors as f64,
                View::First => {
                    let share = p.authors as f64 / p.city_authors as f64;
                    (share >= FIRST_VISIT_SHARE).then_some(p.authors as f64)?
                }
                View::With(who) => p.lift(who).filter(|lift| *lift >= MIN_LIFT)?,
                View::Repeat => return None,
            };
            Some((*p, score))
        })
        .collect();
    let themes_of = |p: &PlaceRow| themed.get(&p.id).copied().unwrap_or_default();
    let of_view = |p: &PlaceRow| match view {
        View::With(who) => p.with[who],
        _ => p.authors,
    };
    passed.sort_by(|(a, a_score), (b, b_score)| {
        themes_of(b)
            .cmp(&themes_of(a))
            .then(b_score.total_cmp(a_score))
            .then(of_view(b).cmp(&of_view(a)))
            .then(a.id.cmp(&b.id))
    });

    let (mut sights, mut food) = (0, 0);
    let mut chains = HashSet::new();
    let mut chosen = Vec::new();
    for &(place, _) in &passed {
        if chosen.len() == MAX_PICKS {
            break;
        }
        if place.day_trip_km.is_some() && !has_room_for_trip(&chosen, place) {
            continue;
        }
        // First visit: a number of sights, a few places to eat, nothing else.
        let mut slot = None;
        if view == View::First {
            let category = place.category.as_str();
            let (count, max) = if place.is_sight() {
                (&mut sights, FIRST_VISIT_SIGHTS)
            } else if FOOD_CATEGORIES.contains(&category) {
                (&mut food, FIRST_VISIT_FOOD)
            } else {
                continue;
            };
            if *count == max {
                continue;
            }
            slot = Some(count);
        }
        if place.chain().is_some_and(|chain| !chains.insert(chain)) {
            continue;
        }
        if let Some(count) = slot {
            *count += 1;
        }
        chosen.push(place);
    }
    // They take no place of the list above, only room among its day trips.
    for &(place, _) in passed.iter().filter(|(p, _)| is_sure(p)) {
        let is_in = chosen.iter().any(|p| p.id == place.id);
        if !is_in && has_room_for_trip(&chosen, place) {
            chosen.push(place);
        }
    }
    let ids = passed.iter().map(|(p, _)| p.id);
    let ranks: HashMap<i32, usize> = ids.zip(0..).collect();
    chosen.sort_by_key(|p| ranks[&p.id]);
    chosen
}

/// The labelled places of a city in the order of the year, the labels of the most places first.
/// None when there are too few. In a label, the places that the most people name for it come first,
/// then those with the most authors: `places` is in that order.
fn seasonal<'a>(
    places: &[&'a PlaceRow],
    seasons_of: &'a HashMap<i32, Vec<Season>>,
) -> Vec<SeasonalGroup<'a>> {
    if seasons_of.len() < MIN_SEASONAL_PLACES {
        return vec![];
    }
    let mut groups: Vec<SeasonalGroup> = Vec::new();
    for place in places {
        for season in seasons_of.get(&place.id).into_iter().flatten() {
            let same =
                |group: &&mut SeasonalGroup| group.when == season.when && group.what == season.what;
            match groups.iter_mut().find(same) {
                Some(group) => group.places.push((season.author_count, place)),
                None => groups.push(SeasonalGroup {
                    when: season.when,
                    what: &season.what,
                    places: vec![(season.author_count, place)],
                }),
            }
        }
    }
    for group in &mut groups {
        let most_first = |(people, _): &(i64, &PlaceRow)| std::cmp::Reverse(*people);
        group.places.sort_by_key(most_first);
    }
    groups.sort_by_key(SeasonalGroup::order);
    groups
}

pub(super) fn status(view: View, places: &[&PlaceRow]) -> ViewStatus {
    let visitable: Vec<_> = places.iter().copied().filter(|p| !p.is_closed()).collect();
    let place_count = choose(view, &visitable, &HashMap::new()).len();
    // Facilities and closed places count here: people wrote enough about the city, also if a list
    // gets a bit shorter. Day trips do not count: they are no reason to choose the city.
    let of_city: Vec<_> = places.iter().copied().filter(|p| p.is_of_city()).collect();
    let passed = pass(view, &of_city, &HashMap::new(), MIN_PLACE_AUTHORS).len();
    let is_thin_top = view == View::Top && places.first().is_some_and(|p| p.is_thin);
    let author_count = places.first().map_or(0, |p| match view {
        View::With(who) => p.city_with[who],
        View::Repeat => 0,
        _ => p.city_authors,
    });
    let closed_reason = match view {
        View::Repeat => Some(ClosedReason {
            code: "NO_DATA",
            message: "재방문 여부를 아는 글이 아직 없습니다.".to_owned(),
        }),
        View::With(who) if author_count < MIN_VIEW_AUTHORS => Some(ClosedReason {
            code: "NOT_ENOUGH_AUTHORS",
            message: format!(
                "동행이 '{}'인 작성자가 {author_count}명입니다. {MIN_VIEW_AUTHORS}명부터 보여 줍니다.",
                COMPANIONS[who].label
            ),
        }),
        _ if is_thin_top && is_destination(places) => None,
        _ if is_thin_top => Some(ClosedReason {
            code: "NOT_ENOUGH_PLACES",
            message: "추천 목록을 보여 줄 만큼 후기가 모이지 않았습니다.".to_owned(),
        }),
        _ if passed < MIN_VIEW_PLACES => Some(ClosedReason {
            code: "NOT_ENOUGH_PLACES",
            message: format!(
                "기준을 넘은 장소가 {passed}곳입니다. {MIN_VIEW_PLACES}곳부터 보여 줍니다."
            ),
        }),
        _ => None,
    };
    ViewStatus {
        view: view.key(),
        open: closed_reason.is_none(),
        few_places: is_thin_top && closed_reason.is_none() && passed < MIN_VIEW_PLACES,
        closed_reason,
        author_count,
        place_count,
    }
}

// ── Endpoints ─────────────────────────────────────────────────────────────────

#[derive(Debug, FromRow)]
struct ReasonRow {
    place_id: i32,
    text: String,
    article_id: i64,
    source_url: String,
    companions: Vec<String>,
}

#[derive(Debug, FromRow)]
struct RouteRow {
    id: i64,
    title: String,
    link: String,
    thumbnail: Option<String>,
    companions: Vec<String>,
    duration: Option<String>,
    themes: Vec<String>,
}

#[derive(Debug, FromRow)]
struct StopRow {
    article_id: i64,
    sequence: Option<i32>,
    review_context: Option<String>,
    /// The linked place. It differs from `place_id` when that place was merged.
    stored_place_id: Option<i32>,
    place_id: Option<i32>,
    name: Option<String>,
    category: Option<String>,
    lat: Option<f64>,
    lng: Option<f64>,
}

/// Cities whose `top` view is open, those with few articles last.
pub async fn list_cities(db: &PgPool, map: &MapCache) -> AppResult<Vec<CityOverviewItem>> {
    map.city_list(db).await
}

/// `rows` are those of one city.
pub(super) fn overview(rows: &[PlaceRow]) -> CityOverviewItem {
    let places: Vec<_> = rows.iter().filter(|p| p.is_listed()).collect();
    let city = &rows[0];
    CityOverviewItem {
        city: city.city.clone(),
        country: city.country.clone(),
        lat: city.city_lat,
        lng: city.city_lng,
        article_count: city.article_count,
        author_count: city.city_authors,
        place_count: places
            .iter()
            .filter(|p| !p.is_closed() && !p.is_own_city())
            .count(),
        views: View::ALL.map(|view| status(view, &places)).into(),
    }
}

/// Page 0 is the chosen list, whatever its length. The pages after it have the other places of
/// the city, the most authors first in every view: a lift of a few authors means nothing.
pub async fn get_city_picks(
    db: &PgPool,
    map: &MapCache,
    city: &str,
    query: CityPicksQuery,
) -> AppResult<CityPicksResponse> {
    let view = View::parse(query.view.as_deref().unwrap_or("top"))?;
    let themes = theme::parse(query.themes.as_deref())?;
    let page = usize::try_from(query.page.unwrap_or(0)).unwrap_or(0);
    let page_size = query
        .page_size
        .unwrap_or(DEFAULT_PAGE_SIZE)
        .clamp(1, MAX_PAGE_SIZE) as usize;
    let city = shown_city(city);

    let rows = rows_of_city(db, map, city).await?;
    if rows.is_empty() {
        return Err(unknown_city(city));
    }
    let mut places: Vec<_> = rows.iter().filter(|p| p.is_listed()).collect();
    let status = status(view, &places);
    if !status.open {
        return Ok(CityPicksResponse {
            city: city.to_owned(),
            view: status,
            themes: vec![],
            places: vec![],
            seasonal: vec![],
            has_more: false,
            total: 0,
        });
    }

    // It counts when a view opens, and is not shown.
    places.retain(|p| !p.is_own_city());
    // A place that closed does not hide the seasons of the others either.
    let ids: Vec<i32> = places.iter().map(|p| p.id).collect();
    let seasons_of = season::of_places(db, &ids, None).await?;
    places.retain(|p| !p.is_closed());

    let of: Vec<_> = places.iter().map(|p| (p.id, p.category.as_str())).collect();
    let mut themes_of = theme::of_active_run(db, &of).await?;
    let is_computed = !themes_of.is_empty();
    if is_computed || !themes.is_empty() {
        themes_of = theme::with_articles(db, &of, themes_of).await?;
    }
    let theme_counts = if is_computed {
        theme_counts(view, &places, &themes_of)
    } else {
        vec![]
    };

    let mut seasonal = match view {
        View::Top => seasonal(&places, &seasons_of),
        _ => vec![],
    };

    // To eat, one does not go to the sights of another city.
    let is_food = !themes.is_empty()
        && themes
            .iter()
            .all(|theme| theme::FOOD_THEMES.contains(&theme.as_str()));
    if is_food {
        places.retain(|p| p.day_trip_km.is_none());
        for group in &mut seasonal {
            group.places.retain(|(_, p)| p.day_trip_km.is_none());
        }
    }

    // Asked themes that a place surely has, and those that it may have: only for later pages.
    let (mut sure, mut maybe) = (HashMap::new(), HashMap::new());
    if !themes.is_empty() {
        let asked = |name: &str| themes.iter().any(|theme| theme == name);
        for (id, of_place) in &themes_of {
            sure.insert(*id, match_of(of_place, asked, theme::MIN_SCORE));
            maybe.insert(*id, match_of(of_place, asked, 1));
        }
        places.retain(|p| maybe[&p.id].0 > 0);
        for group in &mut seasonal {
            group.places.retain(|(_, p)| sure[&p.id].0 > 0);
        }
        seasonal.retain(|group| !group.places.is_empty());
        seasonal.sort_by_key(SeasonalGroup::order);
    }

    let sure_places: Vec<_> = places
        .iter()
        .copied()
        .filter(|p| themes.is_empty() || sure[&p.id].0 > 0)
        .collect();
    let picks = if is_food {
        choose_food(view, &sure_places, &sure)
    } else {
        choose(view, &sure_places, &sure)
    };
    let total = places.len();
    let chosen = picks.len();
    let shown: Vec<&PlaceRow> = if page == 0 {
        picks
    } else {
        let ids: HashSet<i32> = picks.iter().map(|p| p.id).collect();
        places.retain(|p| !ids.contains(&p.id));
        // Stable: places with as much of the themes stay in the order of their authors.
        places.sort_by_key(|p| std::cmp::Reverse(maybe.get(&p.id).copied().unwrap_or_default()));
        let skipped = (page - 1).saturating_mul(page_size);
        places.into_iter().skip(skipped).take(page_size).collect()
    };
    let has_more = chosen.saturating_add(page.saturating_mul(page_size)) < total;

    let of_seasons = seasonal
        .iter()
        .flat_map(|group| group.places.iter().map(|(_, place)| place));
    let ids: HashSet<i32> = shown.iter().chain(of_seasons).map(|p| p.id).collect();
    let ids: Vec<i32> = ids.into_iter().collect();
    let reasons = reasons(db, &ids, view.companion(), &themes).await?;
    let card = |p: &PlaceRow| {
        let seasons = seasons_of.get(&p.id).into_iter().flatten();
        p.to_card(
            reasons.get(&p.id).cloned(),
            seasons.map(Season::to_card).collect(),
        )
    };
    Ok(CityPicksResponse {
        city: city.to_owned(),
        view: status,
        themes: theme_counts,
        places: shown.into_iter().map(card).collect(),
        seasonal: seasonal
            .into_iter()
            .map(|group| SeasonalPlaces {
                when: group.when,
                what: group.what.to_owned(),
                places: group.places.into_iter().map(|(_, p)| card(p)).collect(),
            })
            .collect(),
        has_more,
        total,
    })
}

/// One line per place, the first by `REASON_ORDER_SQL`: about an asked theme if there is one, of an
/// article with that companion if there is one. `companions` tells which it is.
pub(super) async fn reasons(
    db: &PgPool,
    ids: &[i32],
    companion: Option<&str>,
    themes: &[String],
) -> AppResult<HashMap<i32, PlaceReason>> {
    let rows: Vec<ReasonRow> = sqlx::query_as(&format!(
        r#"
        WITH {LINES_SQL}
        SELECT DISTINCT ON (place_id) place_id, text, article_id, source_url, companions
        FROM (
            SELECT COALESCE(r.new_place_id, mp.place_id) AS place_id, mp.id AS mention_id,
                btrim(mp.review_context) AS text, a.id AS article_id, a.link AS source_url,
                a.quality, {COMPANIONS_SQL} AS companions, line.fits, line.rank
            FROM tb_mentioned_place mp
            JOIN tb_article_metadata a ON a.id = mp.article_id
            LEFT JOIN tb_place_redirect r ON r.old_place_id = mp.place_id
            LEFT JOIN line ON line.mention_id = mp.id
                AND line.place_id = COALESCE(r.new_place_id, mp.place_id)
            WHERE mp.place_id = ANY($1) AND btrim(mp.review_context) <> ''
        ) AS reason
        ORDER BY place_id, {REASON_ORDER_SQL}
        "#
    ))
    .bind(place::with_merged(db, ids).await?)
    .bind(companion)
    .bind(themes)
    .fetch_all(db)
    .await
    .context("장소 이유 조회 중 오류가 발생했습니다.")?;
    Ok(rows
        .into_iter()
        .map(|r| {
            let reason = PlaceReason {
                text: r.text,
                article_id: r.article_id,
                source_url: r.source_url,
                companions: r.companions,
            };
            (r.place_id, reason)
        })
        .collect())
}

/// The numbers of a place in the city whose articles name it most. None when that city is too far
/// away or no article is about one city only.
pub async fn place_in_city(
    db: &PgPool,
    map: &MapCache,
    kept_id: i32,
    ids: &[i32],
) -> AppResult<Option<PlaceInCity>> {
    let (spelled, shown) = spellings();
    let city: Option<String> = sqlx::query_scalar(
        "SELECT COALESCE(s.city, a.city[1]) AS shown
         FROM tb_mentioned_place mp
         JOIN tb_article_metadata a ON a.id = mp.article_id AND cardinality(a.city) = 1
         LEFT JOIN unnest($2::text[], $3::text[]) AS s(spelled, city) ON s.spelled = a.city[1]
         WHERE mp.place_id = ANY($1) AND a.city[1] IS NOT NULL
         GROUP BY shown ORDER BY count(DISTINCT a.id) DESC, shown LIMIT 1",
    )
    .bind(ids)
    .bind(spelled)
    .bind(shown)
    .fetch_optional(db)
    .await
    .context("장소의 도시 조회 중 오류가 발생했습니다.")?;
    let Some(city) = city else { return Ok(None) };
    let rows = rows_of_city(db, map, &city).await?;
    let row = rows.iter().find(|p| p.id == kept_id && p.is_of_city());
    Ok(row.map(|p| PlaceInCity {
        city,
        author_count: p.authors,
        companions: p.companions(),
    }))
}

/// Course articles about this city only, the best first, each with its places in order.
pub async fn get_city_routes(
    db: &PgPool,
    city: &str,
    query: CityRoutesQuery,
) -> AppResult<CityRoutesResponse> {
    let companion = query.companion.as_deref();
    check_companion(companion)?;
    let themes = theme::parse(query.themes.as_deref())?;
    let page = query.page.unwrap_or(0).max(0);
    let page_size = query
        .page_size
        .unwrap_or(DEFAULT_ROUTES)
        .clamp(1, MAX_PAGE_SIZE);
    let offset = page.saturating_mul(page_size);
    let city = shown_city(city);
    let names: Vec<&str> = CITY_SPELLINGS
        .into_iter()
        .filter(|(_, shown)| *shown == city)
        .map(|(spelling, _)| spelling)
        .chain([city])
        .collect();

    let known: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM tb_article_metadata
         WHERE cardinality(city) = 1 AND city[1] = ANY($1))",
    )
    .bind(&names)
    .fetch_one(db)
    .await
    .context("도시 조회 중 오류가 발생했습니다.")?;
    if !known {
        return Err(unknown_city(city));
    }

    // The articles of the city come first: Postgres would expect to look at the places of all
    // articles, and compile the query for that.
    let matching = format!(
        r#"
        WITH a AS MATERIALIZED (
            SELECT * FROM tb_article_metadata
            WHERE cardinality(city) = 1 AND city[1] = ANY($1) AND post_type = 'course'
        ), route AS (
            SELECT a.id, a.title, a.link, a.thumbnail, {COMPANIONS_SQL} AS companions,
                a.duration, a.quality,
                ARRAY(
                    SELECT t.name::text
                    FROM tb_theme_meta tm JOIN tb_theme t ON t.id = tm.theme_id
                    WHERE tm.article_id = a.id ORDER BY tm.score DESC NULLS LAST, t.id
                ) AS themes
            FROM a
            WHERE $4 <= (
                SELECT count(DISTINCT COALESCE(r.new_place_id, mp.place_id))
                FROM tb_mentioned_place mp
                LEFT JOIN tb_place_redirect r ON r.old_place_id = mp.place_id
                WHERE mp.article_id = a.id
            )
        ), matching AS (
            SELECT * FROM route
            WHERE ($2::text IS NULL OR $2 = ANY(companions)) AND themes @> $3
        )
        "#
    );
    let rows: Vec<RouteRow> = sqlx::query_as(&format!(
        "{matching} SELECT * FROM matching ORDER BY quality DESC NULLS LAST, id LIMIT $5 OFFSET $6"
    ))
    .bind(&names)
    .bind(companion)
    .bind(&themes)
    .bind(MIN_ROUTE_PLACES)
    .bind(page_size)
    .bind(offset)
    .fetch_all(db)
    .await
    .context("도시 동선 조회 중 오류가 발생했습니다.")?;
    let total: i64 = sqlx::query_scalar(&format!("{matching} SELECT count(*) FROM matching"))
        .bind(&names)
        .bind(companion)
        .bind(&themes)
        .bind(MIN_ROUTE_PLACES)
        .fetch_one(db)
        .await
        .context("도시 동선 개수 조회 중 오류가 발생했습니다.")?;

    let ids: Vec<i64> = rows.iter().map(|r| r.id).collect();
    let mut stops = stops(db, &ids).await?;
    Ok(CityRoutesResponse {
        city: city.to_owned(),
        has_more: offset.saturating_add(rows.len() as i64) < total,
        routes: rows
            .into_iter()
            .map(|r| CityRouteItem {
                stops: stops.remove(&r.id).unwrap_or_default(),
                article_id: r.id,
                title: r.title,
                source_url: r.link,
                thumbnail: r.thumbnail,
                companions: r.companions,
                duration: r.duration,
                themes: r.themes,
            })
            .collect(),
        total,
    })
}

async fn stops(db: &PgPool, article_ids: &[i64]) -> AppResult<HashMap<i64, Vec<RouteStop>>> {
    let mut rows: Vec<StopRow> = sqlx::query_as(
        r#"
        SELECT mp.article_id, mp.sequence, mp.review_context, mp.place_id AS stored_place_id,
            p.id AS place_id, p.name, p.category, ST_Y(p.geom) AS lat, ST_X(p.geom) AS lng
        FROM tb_mentioned_place mp
        LEFT JOIN tb_place_redirect r ON r.old_place_id = mp.place_id
        LEFT JOIN tb_place p ON p.id = COALESCE(r.new_place_id, mp.place_id)
        WHERE mp.article_id = ANY($1)
        ORDER BY mp.article_id, mp.sequence ASC NULLS LAST, mp.id
        "#,
    )
    .bind(article_ids)
    .fetch_all(db)
    .await
    .context("동선의 장소 조회 중 오류가 발생했습니다.")?;
    rows.dedup_by(|next, kept| {
        let (Some(next_stored), Some(next_id)) = (next.stored_place_id, next.place_id) else {
            return false;
        };
        let (Some(kept_stored), Some(kept_id)) = (kept.stored_place_id.as_mut(), kept.place_id)
        else {
            return false;
        };
        let repeats = next.article_id == kept.article_id
            && repeats_merged((next_stored, next_id), (kept_stored, kept_id));
        if repeats && kept.review_context.is_none() {
            kept.review_context = next.review_context.take();
        }
        repeats
    });

    let mut stops: HashMap<i64, Vec<RouteStop>> = HashMap::new();
    for row in rows {
        let of_article = stops.entry(row.article_id).or_default();
        let place = match (row.place_id, row.name, row.category, row.lat, row.lng) {
            (Some(id), Some(name), Some(category), Some(lat), Some(lng)) => Some(StopPlace {
                id,
                name,
                category,
                lat,
                lng,
            }),
            _ => None,
        };
        of_article.push(RouteStop {
            sequence: row.sequence.unwrap_or(of_article.len() as i32 + 1),
            place,
            review_context: row.review_context,
        });
    }
    Ok(stops)
}

/// An error for a companion that is none of `COMPANIONS`.
pub(crate) fn check_companion(companion: Option<&str>) -> AppResult<()> {
    match companion.filter(|key| COMPANIONS.iter().all(|c| c.key != *key)) {
        Some(key) => Err(AppError::Validation(format!(
            "알 수 없는 동행입니다: {key}"
        ))),
        None => Ok(()),
    }
}

fn unknown_city(city: &str) -> AppError {
    AppError::NotFound(format!("도시 {city}를 찾을 수 없습니다."))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_place_has_one_or_two_known_ways_there() {
        let ids: HashSet<i32> = WAYS_THERE.into_iter().map(|(id, _)| id).collect();
        assert_eq!(ids.len(), WAYS_THERE.len());
        for (id, by) in WAYS_THERE {
            let is_known = |way: &&str| ["tour", "car", "train", "bus"].contains(way);
            assert!(
                (1..=2).contains(&by.len()) && by.iter().all(is_known),
                "{id}"
            );
        }
    }
}
