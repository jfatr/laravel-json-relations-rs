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

    /// Returns `column`'s value of `model` with the key set to `key`, or to null for `None`.
    pub(crate) fn write<M: Model, T: Serialize + DeserializeOwned, K: Serialize>(
        &self,
        column: Column<M, T>,
        model: &M,
        key: Option<&K>,
    ) -> Result<T, JsonRelationError> {
        let mut document = serde_json::to_value(framework::value(column, model))?;
        let (last, parents) = self.keys.split_last().expect("a parsed key path has a key");
        let parent = object_at::<M, T>(column, &mut document, parents)?;
        parent.insert(last.clone(), serde_json::to_value(key)?);
        Ok(serde_json::from_value(document)?)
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

    /// Whether the array's elements are objects that hold the keys.
    pub(crate) fn holds_objects(&self) -> bool {
        !self.item.is_empty()
    }

    /// The array as a query column, such as `users.options->role_ids`.
    pub(crate) fn expr<M: Model, T>(&self, column: Column<M, T>) -> Expr {
        col(sql_path::<M, T>(column, &self.array))
    }

    /// The value that `json_contains` looks for in the array to find `key`: the key itself, or an
    /// object that holds it.
    pub(crate) fn needle<K: Serialize>(
        &self,
        key: &K,
    ) -> Result<SqlValue<'static>, JsonRelationError> {
        Ok(SqlValue::json(self.element(key)?))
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

    /// Returns `column`'s value of `model` after `change` edits the array, which it receives as
    /// pairs of each element's key, if it has one, and the element. A missing or null array
    /// starts empty.
    pub(crate) fn edit<M, T, K>(
        &self,
        column: Column<M, T>,
        model: &M,
        change: impl FnOnce(
            Vec<(Option<K>, Value)>,
            &dyn Fn(&K) -> Result<Value, JsonRelationError>,
        ) -> Result<Vec<Value>, JsonRelationError>,
    ) -> Result<T, JsonRelationError>
    where
        M: Model,
        T: Serialize + DeserializeOwned,
        K: Serialize + DeserializeOwned,
    {
        let mut document = serde_json::to_value(framework::value(column, model))?;
        let slot = match self.array.split_last() {
            None => &mut document,
            Some((last, parents)) => object_at::<M, T>(column, &mut document, parents)?
                .entry(last.clone())
                .or_insert(Value::Null),
        };
        let elements = match slot.take() {
            Value::Null => Vec::new(),
            Value::Array(elements) => elements,
            other => return Err(unexpected::<M, T>(column, &self.array, "an array", &other)),
        };
        let elements = elements
            .into_iter()
            .map(|element| {
                let key = get(&element, &self.item).and_then(decode_key);
                (key, element)
            })
            .collect();
        *slot = Value::Array(change(elements, &|key| self.element(key))?);
        Ok(serde_json::from_value(document)?)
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

/// The object at `keys` in `document`, which it creates where the path is missing or null.
fn object_at<'a, M: Model, T>(
    column: Column<M, T>,
    document: &'a mut Value,
    keys: &[String],
) -> Result<&'a mut Map<String, Value>, JsonRelationError> {
    let mut current = document;
    for (depth, key) in keys.iter().enumerate() {
        current = object_in::<M, T>(column, current, &keys[..depth])?
            .entry(key.clone())
            .or_insert(Value::Null);
    }
    object_in::<M, T>(column, current, keys)
}

/// `value` as an object, which replaces null.
fn object_in<'a, M: Model, T>(
    column: Column<M, T>,
    value: &'a mut Value,
    keys: &[String],
) -> Result<&'a mut Map<String, Value>, JsonRelationError> {
    if value.is_null() {
        *value = Value::Object(Map::new());
    }
    match value {
        Value::Object(object) => Ok(object),
        other => Err(unexpected::<M, T>(column, keys, "an object", other)),
    }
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
    fn elements_nest_the_key() {
        let path = ArrayPath::parse("roles[]->meta->id").unwrap();
        assert_eq!(
            path.element(&3).unwrap(),
            serde_json::json!({ "meta": { "id": 3 } })
        );
    }
}
