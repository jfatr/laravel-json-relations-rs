//! [`HasManyJson`]: the related rows whose JSON array holds the parent's key.

use std::collections::{HashMap, HashSet};
use std::fmt;

use laravel::db::{Builder, Condition, IntoCondition, any};
use laravel::model::{Column, Model, ModelKey};
use serde::Serialize;

use crate::path::ArrayPath;
use crate::{CHUNK, JsonRelationError, framework};

// Each key adds an OR branch. Leave room below SQLite's default expression
// depth of 1000 for JSON predicates and caller-supplied conditions.
const KEYS_PER_BATCH: usize = CHUNK / 2;

/// The inverse of [`BelongsToJson`](crate::BelongsToJson): the related rows whose JSON array
/// holds the parent's key, as PHP's `hasManyJson`.
///
/// The parent's `local` column, usually its key, is held by the array at `path` in the related
/// model's `foreign` column, such as a role's users through `options->role_ids`. The path takes
/// the same forms as `BelongsToJson`'s, including arrays of objects (`roles[]->role_id`), which
/// SQLite can't search: on SQLite, use an array of keys.
///
/// ```no_run
/// # async fn example() -> laravel::Result<()> {
/// use laravel::db::Json;
/// use laravel::model::model;
/// use laravel_json_relations::HasManyJson;
///
/// #[model]
/// pub struct User {
///     pub id: i64,
///     pub options: Json<serde_json::Value>,
/// }
///
/// #[model]
/// pub struct Role {
///     pub id: i64,
///     pub name: String,
/// }
///
/// impl Role {
///     pub const USERS: HasManyJson<Role, i64, User, Json<serde_json::Value>> =
///         HasManyJson::new(Role::id, User::options, "role_ids");
/// }
///
/// let roles = Role::query().get().await?;
/// let users = Role::USERS.load(&roles).await?;
/// let used = Role::query().filter(Role::USERS.exists().await?).get().await?;
/// # Ok(()) }
/// ```
pub struct HasManyJson<P, K, N, T> {
    local: Column<P, K>,
    foreign: Column<N, T>,
    path: &'static str,
}

impl<P, K, N, T> Clone for HasManyJson<P, K, N, T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<P, K, N, T> Copy for HasManyJson<P, K, N, T> {}

impl<P, K, N, T> fmt::Debug for HasManyJson<P, K, N, T> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("HasManyJson")
            .field("local", &self.local.name())
            .field("foreign", &self.foreign.name())
            .field("path", &self.path)
            .finish()
    }
}

impl<P, K, N, T> HasManyJson<P, K, N, T> {
    /// Declares the relation: the array at `path` in the related model's `foreign` column holds
    /// values of the parent's `local` column.
    ///
    /// The path takes the same forms as [`BelongsToJson::new`](crate::BelongsToJson::new)'s.
    #[must_use]
    pub const fn new(local: Column<P, K>, foreign: Column<N, T>, path: &'static str) -> Self {
        Self {
            local,
            foreign,
            path,
        }
    }
}

impl<P, K, N, T> HasManyJson<P, K, N, T>
where
    P: Model,
    K: ModelKey,
    N: Model,
    T: Serialize,
{
    fn path(&self) -> Result<ArrayPath, JsonRelationError> {
        ArrayPath::parse(self.path)
    }

    /// The condition that a related row's array holds `key`.
    fn holds(&self, path: &ArrayPath, key: &K) -> Result<Condition, JsonRelationError> {
        Ok(path.expr(self.foreign).json_contains(path.needle(key)?))
    }

    /// Loads the related models of every parent with as few queries as possible, as
    /// `Role::with('users')`. The result has one list per parent, in the parents' order, and each
    /// list follows the related query's order. A related row that holds several parents' keys is
    /// in each of their lists.
    ///
    /// # Errors
    ///
    /// Returns [`JsonRelationError::InvalidPath`] when the path is malformed, the query's errors, a
    /// [`JsonRelationError`] when a related row's column doesn't hold an array at the path, and
    /// [`JsonRelationError::UnsupportedKey`] when a parent's key serializes to a JSON object or array.
    pub async fn load(&self, parents: &[P]) -> laravel::Result<Vec<Vec<N>>> {
        self.load_with(parents, |query| query).await
    }

    /// Loads the related models like [`load`](Self::load), with `clauses` on the related query,
    /// such as a filter or an order.
    ///
    /// # Errors
    ///
    /// Returns the same errors as [`load`](Self::load).
    pub async fn load_with(
        &self,
        parents: &[P],
        clauses: impl Fn(Builder<N>) -> Builder<N>,
    ) -> laravel::Result<Vec<Vec<N>>> {
        let path = self.path()?;
        let mut lists: Vec<Vec<N>> = vec![Vec::new(); parents.len()];
        for (connection, indices) in framework::by_connection(parents) {
            let group: Vec<&P> = indices.iter().map(|&index| &parents[index]).collect();
            let loaded = self.load_group(&path, &group, connection, &clauses).await?;
            for (index, related) in indices.into_iter().zip(loaded) {
                lists[index] = related;
            }
        }
        Ok(lists)
    }

    /// Loads the related models of `parents`, all read from `connection`.
    async fn load_group(
        &self,
        path: &ArrayPath,
        parents: &[&P],
        connection: Option<&str>,
        clauses: impl Fn(Builder<N>) -> Builder<N>,
    ) -> laravel::Result<Vec<Vec<N>>> {
        let mut positions = HashMap::new();
        let mut unique = Vec::new();
        for (index, parent) in parents.iter().enumerate() {
            let key = framework::value(self.local, parent);
            let (_, indices) = positions.entry(key).or_insert_with(|| {
                let batch = unique.len() / KEYS_PER_BATCH;
                unique.push(key);
                (batch, Vec::new())
            });
            indices.push(index);
        }
        let mut lists: Vec<Vec<N>> = vec![Vec::new(); parents.len()];
        for (batch, chunk) in unique.chunks(KEYS_PER_BATCH).enumerate() {
            let checks = chunk
                .iter()
                .map(|key| self.holds(path, key))
                .collect::<Result<Vec<_>, _>>()?;
            for model in clauses(framework::related::<N>(connection).filter(any(checks)))
                .get()
                .await?
            {
                for key in path.keys::<N, T, K>(self.foreign, &model)? {
                    // A row can match multiple batches. Only fill this batch's lists.
                    let Some((owner, indices)) = positions.get(&key) else {
                        continue;
                    };
                    if *owner != batch {
                        continue;
                    }
                    for &index in indices {
                        lists[index].push(model.clone());
                    }
                }
            }
        }
        Ok(lists)
    }

    /// Returns the condition that a parent has at least one related row, as `Role::has('users')`.
    ///
    /// # Errors
    ///
    /// Returns the same errors as [`exists_where`](Self::exists_where).
    pub async fn exists(&self) -> laravel::Result<Condition> {
        self.exists_where(None::<Condition>).await
    }

    /// Returns the condition that a parent has a related row that meets `condition`, as
    /// `Role::whereHas('users', ...)`. Negate it with `!` for `whereDoesntHave`.
    ///
    /// Like [`BelongsToJson::exists_where`](crate::BelongsToJson::exists_where), it runs a query
    /// first: it reads the arrays of the matching related rows, and the condition binds the
    /// parent keys they hold.
    ///
    /// The query for the keys runs on the related model's connection. For parents on another
    /// connection, call this inside `laravel::db::using_connection`.
    ///
    /// # Errors
    ///
    /// Returns a [`JsonRelationError`] when the path is malformed or a related row's column
    /// doesn't hold an array at the path, and the query's errors.
    pub async fn exists_where(&self, condition: impl IntoCondition) -> laravel::Result<Condition> {
        let path = self.path()?;
        let documents = framework::query::<N>()
            .filter(condition)
            .filter(path.expr(self.foreign).is_not_null())
            .get()
            .await?;
        let mut keys = HashSet::new();
        for model in &documents {
            keys.extend(path.keys::<N, T, K>(self.foreign, model)?);
        }
        Ok(self.local.expr().is_in(keys))
    }
}
