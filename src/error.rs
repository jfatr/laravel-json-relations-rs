//! The crate's errors. They travel inside [`laravel::Error`]; recover them with
//! [`laravel::Error::downcast_ref`].

use std::fmt;

/// Why a JSON relation couldn't read or write its keys.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum JsonRelationError {
    /// The relation's path isn't valid, such as `roles[]` without a key after it.
    InvalidPath {
        /// The path as the relation declares it.
        path: String,
        /// What is wrong with it.
        reason: &'static str,
    },
    /// The JSON at the relation's path isn't the shape the path describes, such as an object
    /// where `role_ids` should hold an array.
    UnexpectedJson {
        /// The column and path, such as `users.options->role_ids`.
        path: String,
        /// What the path should hold, such as `an array`.
        expected: &'static str,
        /// The JSON that the column holds there.
        found: String,
    },
    /// A key in the JSON column can't be read as the related model's key type.
    InvalidKey {
        /// The column and path, such as `users.options->role_ids`.
        path: String,
        /// The JSON value that isn't a key.
        value: String,
    },
    /// A key that serializes to a JSON object or array, which a search of the JSON arrays can't
    /// tell apart from a larger object or a reordered array. Keys must be JSON numbers, strings,
    /// booleans or null, as Eloquent's are.
    UnsupportedKey {
        /// The relation's array path, such as `roles[]->role_id`.
        path: String,
        /// The key as JSON.
        value: String,
    },
    /// A value couldn't be converted to or from JSON.
    Json(String),
}

impl fmt::Display for JsonRelationError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidPath { path, reason } => {
                write!(formatter, "invalid JSON relation path `{path}`: {reason}")
            }
            Self::UnexpectedJson {
                path,
                expected,
                found,
            } => {
                write!(
                    formatter,
                    "`{path}` should hold {expected}, but holds `{found}`"
                )
            }
            Self::InvalidKey { path, value } => {
                write!(
                    formatter,
                    "`{path}` holds `{value}`, which isn't a key of the related model"
                )
            }
            Self::UnsupportedKey { path, value } => {
                write!(
                    formatter,
                    "JSON relation `{path}` can only search for keys that are JSON numbers, \
                     strings, booleans or null, not `{value}`"
                )
            }
            Self::Json(message) => write!(formatter, "JSON relation value: {message}"),
        }
    }
}

impl std::error::Error for JsonRelationError {}

impl From<serde_json::Error> for JsonRelationError {
    fn from(error: serde_json::Error) -> Self {
        Self::Json(error.to_string())
    }
}
