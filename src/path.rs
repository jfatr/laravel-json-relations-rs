//! Paths into a JSON column, such as `role_ids` or `roles[]->role_id`, and reading and writing
//! the keys they reach.

use std::collections::HashSet;
use std::hash::Hash;

use laravel::db::{Expr, Value as SqlValue, col};
use laravel::model::{Column, Model};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};

use crate::JsonRelationError;
use crate::framework;

/// A path that reaches one key, such as `user_id` or `author->id`.
#[derive(Clone, Debug)]
pub(crate) struct KeyPath {
    keys: Vec<String>,
}

/// A path that reaches an array of keys, such as `role_ids`, or an array of objects that each
/// hold a key, such as `roles[]->role_id`.
#[derive(Clone, Debug)]
pub(crate) struct ArrayPath {
    /// The keys from the column to the array. Empty when the column itself holds the array.
    array: Vec<String>,
    /// The keys from each element to its key. Empty when the elements are the keys.
    item: Vec<String>,
}

/// Splits `path` into its keys, each with whether it ends in `[]`.
fn segments(path: &str) -> Result<Vec<(String, bool)>, JsonRelationError> {
    if path.is_empty() {
        return Ok(Vec::new());
    }
    path.split("->")
        .map(|segment| {
            let (key, array) = segment
                .strip_suffix("[]")
                .map_or((segment, false), |key| (key, true));
            let valid = key.chars().all(|character| {
                character.is_ascii_alphanumeric() || character == '_' || character == '-'
            });
            if key.is_empty() || !valid {
                return Err(invalid(
                    path,
                    "each key needs letters, digits, `_`, or `-` only",
                ));
            }
            Ok((key.to_owned(), array))
        })
        .collect()
}

fn invalid(path: &str, reason: &'static str) -> JsonRelationError {
    JsonRelationError::InvalidPath {
        path: path.to_owned(),
        reason,
    }
}

impl KeyPath {
    pub(crate) fn parse(path: &str) -> Result<Self, JsonRelationError> {
        let segments = segments(path)?;
        if segments.is_empty() {
            return Err(invalid(path, "a JSON key path needs at least one key"));
        }
        if segments.iter().any(|(_, array)| *array) {
            return Err(invalid(
                path,
                "a single key can't go through an array (`[]`)",
            ));
        }
        Ok(Self {
            keys: segments.into_iter().map(|(key, _)| key).collect(),
        })
    }

    /// The path as a query column, such as `posts.options->user_id`.
    pub(crate) fn expr<M: Model, T>(&self, column: Column<M, T>) -> Expr {
        col(sql_path::<M, T>(column, &self.keys))
    }

    /// Reads the key of `model`, or `None` when the path is missing or null.
    pub(crate) fn key<M: Model, T: Serialize, K: DeserializeOwned>(
        &self,
        column: Column<M, T>,
        model: &M,
    ) -> Result<Option<K>, JsonRelationError> {
        let document = serde_json::to_value(framework::value(column, model))?;
        get(&document, &self.keys)
            .map(|value| {
                decode_key(value).ok_or_else(|| invalid_key::<M, T>(column, &self.keys, value))
            })
            .transpose()
    }
}

impl ArrayPath {
    pub(crate) fn parse(path: &str) -> Result<Self, JsonRelationError> {
        let segments = segments(path)?;
        let arrays = segments.iter().filter(|(_, array)| *array).count();
        if arrays > 1 {
            return Err(invalid(path, "only one key may end in `[]`"));
        }
        let Some(split) = segments.iter().position(|(_, array)| *array) else {
            return Ok(Self {
                array: segments.into_iter().map(|(key, _)| key).collect(),
                item: Vec::new(),
            });
        };
        if split + 1 == segments.len() {
            return Err(invalid(
                path,
                "`[]` needs the key of each object after it, such as `roles[]->role_id`",
            ));
        }
        let mut keys = segments.into_iter().map(|(key, _)| key);
        Ok(Self {
            array: keys.by_ref().take(split + 1).collect(),
            item: keys.collect(),
        })
    }

    /// The array as a query column, such as `users.options->role_ids`.
    pub(crate) fn expr<M: Model, T>(&self, column: Column<M, T>) -> Expr {
        col(sql_path::<M, T>(column, &self.array))
    }

    /// The value that `json_contains` looks for in the array to find `key`: the key itself on a
    /// path of keys, or a one-element array of the object that holds it on a path of objects, as
    /// the PHP package searches (PostgreSQL's `@>` finds a bare object only in an object, not
    /// among an array's elements). `json_contains` tests containment, which is equality only for
    /// JSON primitives, so a key that serializes to an object or an array is refused with
    /// [`JsonRelationError::UnsupportedKey`] on every driver.
    pub(crate) fn needle<K: Serialize>(
        &self,
        key: &K,
    ) -> Result<SqlValue<'static>, JsonRelationError> {
        let key = serde_json::to_value(key)?;
        if matches!(key, Value::Object(_) | Value::Array(_)) {
            return Err(JsonRelationError::UnsupportedKey {
                path: self.declared(),
                value: key.to_string(),
            });
        }
        let element = self.element(&key)?;
        Ok(SqlValue::json(if self.item.is_empty() {
            element
        } else {
            Value::Array(vec![element])
        }))
    }

    /// The path as a relation declares it, such as `roles[]->role_id`.
    fn declared(&self) -> String {
        let mut path = self.array.join("->");
        if !self.item.is_empty() {
            path.push_str("[]->");
            path.push_str(&self.item.join("->"));
        }
        path
    }

    /// The members of an element other than the one that holds its key, as PHP's `pivot`.
    pub(crate) fn pivot(&self, element: Value) -> Map<String, Value> {
        let (Value::Object(mut object), Some(first)) = (element, self.item.first()) else {
            return Map::new();
        };
        object.remove(first);
        object
    }

    /// A new element of the array that holds `key`.
    fn element<K: Serialize>(&self, key: &K) -> Result<Value, JsonRelationError> {
        let mut element = serde_json::to_value(key)?;
        for name in self.item.iter().rev() {
            let mut object = Map::new();
            object.insert(name.clone(), element);
            element = Value::Object(object);
        }
        Ok(element)
    }

    /// Reads the keys of `model` with the element that holds each, skipping null keys and
    /// repeated keys. A missing or null array has no keys.
    pub(crate) fn entries<M: Model, T: Serialize, K: DeserializeOwned + Eq + Hash + Clone>(
        &self,
        column: Column<M, T>,
        model: &M,
    ) -> Result<Vec<(K, Value)>, JsonRelationError> {
        let document = serde_json::to_value(framework::value(column, model))?;
        let Some(array) = get(&document, &self.array) else {
            return Ok(Vec::new());
        };
        let Value::Array(elements) = array else {
            return Err(unexpected::<M, T>(column, &self.array, "an array", array));
        };
        let mut seen = HashSet::new();
        let mut entries = Vec::new();
        for element in elements {
            let Some(value) = get(element, &self.item) else {
                continue;
            };
            let key: K =
                decode_key(value).ok_or_else(|| invalid_key::<M, T>(column, &self.array, value))?;
            if seen.insert(key.clone()) {
                entries.push((key, element.clone()));
            }
        }
        Ok(entries)
    }

    /// Reads the keys of `model`.
    pub(crate) fn keys<M: Model, T: Serialize, K: DeserializeOwned + Eq + Hash + Clone>(
        &self,
        column: Column<M, T>,
        model: &M,
    ) -> Result<Vec<K>, JsonRelationError> {
        Ok(self
            .entries(column, model)?
            .into_iter()
            .map(|(key, _)| key)
            .collect())
    }
}

/// The column and path as a query column name, such as `users.options->roles`.
fn sql_path<M: Model, T>(column: Column<M, T>, keys: &[String]) -> String {
    let mut path = format!("{}.{}", M::META.table, column.name());
    for key in keys {
        path.push_str("->");
        path.push_str(key);
    }
    path
}

/// The value at `keys` in `value`, or `None` when it's missing or null.
fn get<'a>(value: &'a Value, keys: &[String]) -> Option<&'a Value> {
    let found = keys
        .iter()
        .try_fold(value, |value, key| value.as_object()?.get(key))?;
    (!found.is_null()).then_some(found)
}

/// Reads `value` as a key. A key stored as a string also matches a numeric key type, and a
/// number also matches a string key type, as PHP's loose comparison does.
fn decode_key<K: DeserializeOwned>(value: &Value) -> Option<K> {
    if let Ok(key) = K::deserialize(value) {
        return Some(key);
    }
    match value {
        Value::String(text) => serde_json::from_str(text).ok(),
        Value::Number(number) => K::deserialize(Value::String(number.to_string())).ok(),
        _ => None,
    }
}

fn unexpected<M: Model, T>(
    column: Column<M, T>,
    keys: &[String],
    expected: &'static str,
    found: &Value,
) -> JsonRelationError {
    JsonRelationError::UnexpectedJson {
        path: sql_path::<M, T>(column, keys),
        expected,
        found: found.to_string(),
    }
}

fn invalid_key<M: Model, T>(
    column: Column<M, T>,
    keys: &[String],
    value: &Value,
) -> JsonRelationError {
    JsonRelationError::InvalidKey {
        path: sql_path::<M, T>(column, keys),
        value: value.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn array_paths_split_at_the_brackets() {
        let path = ArrayPath::parse("options->roles[]->meta->id").unwrap();
        assert_eq!(path.array, ["options", "roles"]);
        assert_eq!(path.item, ["meta", "id"]);
        let path = ArrayPath::parse("role_ids").unwrap();
        assert_eq!(path.array, ["role_ids"]);
        assert_eq!(path.item, Vec::<String>::new());
        assert_eq!(ArrayPath::parse("").unwrap().array, Vec::<String>::new());
    }

    #[test]
    fn malformed_paths_are_rejected() {
        for path in ["roles[]", "a[]->b[]->c", "a->->b", "a b", "a'b"] {
            assert!(ArrayPath::parse(path).is_err(), "{path}");
        }
        for path in ["", "roles[]->id", "a.b"] {
            assert!(KeyPath::parse(path).is_err(), "{path}");
        }
    }

    #[test]
    fn keys_match_loosely() {
        assert_eq!(decode_key::<i64>(&Value::from("5")), Some(5));
        assert_eq!(decode_key::<String>(&Value::from(5)), Some("5".to_owned()));
        assert_eq!(decode_key::<i64>(&Value::from("five")), None);
    }

    #[test]
    fn needles_are_bare_keys_or_objects_in_an_array() {
        let keys = ArrayPath::parse("role_ids").unwrap();
        assert_eq!(
            keys.needle(&1).unwrap(),
            SqlValue::json(serde_json::json!(1))
        );
        let objects = ArrayPath::parse("roles[]->role_id").unwrap();
        assert_eq!(
            objects.needle(&1).unwrap(),
            SqlValue::json(serde_json::json!([{ "role_id": 1 }]))
        );
    }

    #[test]
    fn needles_refuse_keys_that_are_objects_or_arrays() {
        for (path, declared) in [
            ("role_ids", "role_ids"),
            ("roles[]->role_id", "roles[]->role_id"),
        ] {
            let path = ArrayPath::parse(path).unwrap();
            for key in [serde_json::json!({ "value": 1 }), serde_json::json!([1, 2])] {
                assert_eq!(
                    path.needle(&key).unwrap_err(),
                    JsonRelationError::UnsupportedKey {
                        path: declared.to_owned(),
                        value: key.to_string(),
                    }
                );
            }
        }
    }

    #[test]
    fn elements_nest_the_key() {
        let path = ArrayPath::parse("roles[]->meta->id").unwrap();
        assert_eq!(
            path.element(&3).unwrap(),
            serde_json::json!({ "meta": { "id": 3 } })
        );
    }
}
