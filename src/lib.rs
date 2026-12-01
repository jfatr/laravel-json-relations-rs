//! Relations through JSON columns for [laravel-rust](https://docs.rs/laravel-rust) models, ported
//! from [`staudenmeir/eloquent-json-relations`](https://github.com/staudenmeir/eloquent-json-relations).
//!
//! - [`BelongsToJson`]: the parent holds an array of related keys, such as `options->role_ids`,
//!   or of objects that hold them, such as `options->roles[]->role_id` (PHP's `belongsToJson`).
//! - [`HasManyJson`]: its inverse, the related rows whose array holds the parent's key (PHP's
//!   `hasManyJson`).
//! - [`BelongsToJsonKey`] and [`HasManyJsonKey`]: a one-to-many relation whose foreign key is a
//!   value inside a JSON column, such as `options->author_id` (PHP's `belongsTo` and `hasMany`
//!   with a JSON key).
//!
//! It ports only what laravel-rust and serde don't already do. For one parent, the framework's
//! query builder is enough (`col("users.options->role_ids").json_contains(role.id)`,
//! `Role::id.is_in(ids)`, `col("posts.meta->author_id").eq(user.id)`), and writes are serde
//! edits of a `Json<T>` field saved with `update!`; the README shows each of them. What's left
//! is what `#[model]` relations would give and laravel-rust can't extend, because its relation
//! attributes are a closed set: loading the related models of many parents without one query per
//! parent (`load`), and portable `has`/`whereHas` conditions on the parent query (`exists_where`).

mod belongs_to_json;
mod error;
mod framework;
mod has_many_json;
mod json_key;
mod path;

use laravel::db::{Condition, any};
use serde_json::{Map, Value};

pub use belongs_to_json::BelongsToJson;
pub use error::JsonRelationError;
pub use has_many_json::HasManyJson;
pub use json_key::{BelongsToJsonKey, HasManyJsonKey};

/// The most keys that one loading query binds, as laravel-rust's own eager loading. Larger key
/// lists run as several queries, so no query exceeds a database's limit on bound parameters.
const CHUNK: usize = 1000;

/// A related model that [`BelongsToJson::load_pivot`] loaded, with the members of the array's
/// object that refers to it, other than the key, as PHP's `$role->pivot`.
#[derive(Clone, Debug, PartialEq)]
pub struct Pivoted<N> {
    /// The related model.
    pub model: N,
    /// The object's other members, such as `{"active": true}`. Empty for an array of keys.
    pub pivot: Map<String, Value>,
}

/// Compiles the README's example as a doctest, so it stays in step with the API.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
pub struct ReadmeDoctests;

/// A condition that matches no row.
fn nothing() -> Condition {
    any(Vec::<Condition>::new())
}
