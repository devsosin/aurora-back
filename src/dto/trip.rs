//! No `Debug` on what holds a trip, so that it cannot end up in a log.

use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveTripRequest {
    /// The revision that the change was made on, 0 for a new trip
    pub base_rev: i64,
    pub doc: Value,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeleteTripQuery {
    pub base_rev: i64,
}

#[derive(Serialize)]
pub struct SavedTripResponse {
    pub rev: i64,
}

/// What the server has instead: revision 0 and no document if the trip was deleted.
#[derive(Serialize)]
pub struct TripConflictResponse {
    pub message: &'static str,
    pub error_code: &'static str,
    pub rev: i64,
    pub doc: Option<Value>,
}
