//! How values are written in the database.

use serde::{Serialize, de::DeserializeOwned};
use serde_json::Value;
use time::{OffsetDateTime, UtcOffset, format_description::well_known::Rfc3339};

use crate::database::StorageError;

pub(crate) fn optional<T>(
    text: Option<String>,
    read: impl FnOnce(String) -> Result<T, StorageError>,
) -> Result<Option<T>, StorageError> {
    text.map(read).transpose()
}

pub(crate) fn json<T: Serialize>(value: &T) -> Result<String, StorageError> {
    serde_json::to_string(value).map_err(|_| StorageError::Format)
}

pub(crate) fn from_json<T: DeserializeOwned>(text: String) -> Result<T, StorageError> {
    serde_json::from_str(&text).map_err(|_| StorageError::Format)
}

/// Stores a plain name or ID without JSON's quotation marks.
pub(crate) fn word<T: Serialize>(value: &T) -> Result<String, StorageError> {
    match serde_json::to_value(value) {
        Ok(Value::String(text)) => Ok(text),
        _ => Err(StorageError::Format),
    }
}

pub(crate) fn from_word<T: DeserializeOwned>(text: String) -> Result<T, StorageError> {
    serde_json::from_value(Value::String(text)).map_err(|_| StorageError::Format)
}

/// Always in UTC, so that text order is close to time order.
pub(crate) fn time(at: OffsetDateTime) -> Result<String, StorageError> {
    at.to_offset(UtcOffset::UTC)
        .format(&Rfc3339)
        .map_err(|_| StorageError::Format)
}

pub(crate) fn from_time(text: String) -> Result<OffsetDateTime, StorageError> {
    OffsetDateTime::parse(&text, &Rfc3339).map_err(|_| StorageError::Format)
}
