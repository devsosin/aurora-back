use serde::{Deserialize, Serialize};
use sqlx::FromRow;

#[derive(Debug, Deserialize)]
pub struct CreateReportRequest {
    pub answer: ReportAnswer,
}

/// Whether what a place page says is still right
#[derive(Debug, Clone, Copy, Deserialize, sqlx::Type)]
#[serde(rename_all = "lowercase")]
#[sqlx(type_name = "text", rename_all = "lowercase")]
pub enum ReportAnswer {
    Same,
    Closed,
    Open,
    Differs,
}

/// How often each answer came since the place was last checked
#[derive(Debug, Serialize, FromRow)]
#[serde(rename_all = "camelCase")]
pub struct PlaceReportItem {
    /// The kept place, with the reports of those merged into it
    pub place_id: i32,
    pub same: i64,
    pub closed: i64,
    pub open: i64,
    pub differs: i64,
}
