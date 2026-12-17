//! [`BelongsToJson`]: a JSON array of keys that refers to many related rows.

use std::collections::{HashMap, HashSet};
use std::fmt;

use laravel::db::{Builder, Condition, IntoCondition, any};
use laravel::model::{Column, Model, ModelKey};
use serde::Serialize;

use crate::path::ArrayPath;
use crate::{CHUNK, JsonRelationError, Pivoted, framework, nothing};

/// A relation whose parent holds the related keys in a JSON array, as PHP's `belongsToJson`.
///
/// The array is at `path` inside the parent's `local` column, and holds keys of the related
/// model's `owner` column, such as a user's `options->role_ids` holding role ids. The path may
/// also name an array of objects that each hold a key, such as `roles[]->role_id`; the other
/// members of each object are its pivot values, which [`load_pivot`](Self::load_pivot) returns.
/// An empty path means the column itself holds the array.
///
/// ```no_run
/// # async fn example() -> laravel::Result<()> {
/// use laravel::db::Json;
/// use laravel::model::model;
/// use laravel_json_relations::BelongsToJson;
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
/// impl User {
///     pub const ROLES: BelongsToJson<User, Json<serde_json::Value>, Role, i64> =
///         BelongsToJson::new(User::options, "role_ids", Role::id);
/// }
///
/// let users = User::query().get().await?;
/// let roles = User::ROLES.load(&users).await?;
/// let admins = User::query()
///     .filter(User::ROLES.exists_where(Role::name.eq("admin")).await?)
///     .get()
///     .await?;
/// # Ok(()) }
/// ```
pub struct BelongsToJson<P, T, N, K> {
    local: Column<P, T>,
    path: &'static str,
    owner: Column<N, K>,
}

impl<P, T, N, K> Clone for BelongsToJson<P, T, N, K> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<P, T, N, K> Copy for BelongsToJson<P, T, N, K> {}

impl<P, T, N, K> fmt::Debug for BelongsToJson<P, T, N, K> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("BelongsToJson")
            .field("local", &self.local.name())
            .field("path", &self.path)
            .field("owner", &self.owner.name())
            .finish()
    }
}

impl<P, T, N, K> BelongsToJson<P, T, N, K> {
    /// Declares the relation: the array at `path` in the parent's `local` column holds values of
    /// the related model's `owner` column.
    ///
    /// The path's keys hold letters, digits, `_`, and `-`, separated by `->`, and one key may end
    /// in `[]` to name an array of objects, such as `roles[]->role_id`. A malformed path makes
    /// every method return [`JsonRelationError::InvalidPath`].
    #[must_use]
    pub const fn new(local: Column<P, T>, path: &'static str, owner: Column<N, K>) -> Self {
        Self { local, path, owner }
    }
}

impl<P, T, N, K> BelongsToJson<P, T, N, K>
where
    P: Model,
    T: Serialize,
    N: Model,
    K: ModelKey,
{
    fn path(&self) -> Result<ArrayPath, JsonRelationError> {
        ArrayPath::parse(self.path)
    }

    /// Loads the related models of every parent with as few queries as possible, as
    /// `User::with('roles')`. The result has one list per parent, in the parents' order, and each
    /// list follows its parent's array.
    ///
    /// # Errors
    ///
    /// Returns a [`JsonRelationError`] when the path is malformed, a parent's column holds
    /// something other than an array there, or an element isn't a key, and the query's errors.
    pub async fn load(&self, parents: &[P]) -> laravel::Result<Vec<Vec<N>>> {
        self.load_with(parents, |query| query).await
    }

    /// Loads the related models like [`load`](Self::load), with `clauses` on the related query,
    /// such as a filter. A related row that the clauses leave out is missing from every list.
    ///
    /// # Errors
    ///
    /// Returns the same errors as [`load`](Self::load).
    pub async fn load_with(
        &self,
        parents: &[P],
        clauses: impl Fn(Builder<N>) -> Builder<N>,
    ) -> laravel::Result<Vec<Vec<N>>> {
        Ok(self
            .load_pivot_with(parents, clauses)
            .await?
            .into_iter()
            .map(|related| related.into_iter().map(|pivoted| pivoted.model).collect())
            .collect())
    }

    /// Loads the related models like [`load`](Self::load), each with the other members of the
    /// array's object that refers to it, as PHP's `$role->pivot`. The pivot is empty for an array
    /// of keys.
    ///
    /// # Errors
    ///
    /// Returns the same errors as [`load`](Self::load).
    pub async fn load_pivot(&self, parents: &[P]) -> laravel::Result<Vec<Vec<Pivoted<N>>>> {
        self.load_pivot_with(parents, |query| query).await
    }

    /// Loads the related models like [`load_pivot`](Self::load_pivot), with `clauses` on the
    /// related query.
    ///
    /// # Errors
    ///
    /// Returns the same errors as [`load`](Self::load).
    pub async fn load_pivot_with(
        &self,
        parents: &[P],
        clauses: impl Fn(Builder<N>) -> Builder<N>,
    ) -> laravel::Result<Vec<Vec<Pivoted<N>>>> {
        let path = self.path()?;
        let mut lists: Vec<Vec<Pivoted<N>>> = vec![Vec::new(); parents.len()];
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
    ) -> laravel::Result<Vec<Vec<Pivoted<N>>>> {
        let entries = parents
            .iter()
            .map(|parent| path.entries::<P, T, K>(self.local, parent))
            .collect::<Result<Vec<_>, _>>()?;
        let mut seen = HashSet::new();
        let keys: Vec<K> = entries
            .iter()
            .flatten()
            .filter(|(key, _)| seen.insert(key.clone()))
            .map(|(key, _)| key.clone())
            .collect();
        let mut related = HashMap::new();
        for chunk in keys.chunks(CHUNK) {
            let query = clauses(
                framework::related::<N>(connection).filter(self.owner.expr().is_in(chunk.to_vec())),
            );
            for model in query.get().await? {
                related.insert(framework::value(self.owner, &model).clone(), model);
            }
        }
        Ok(entries
            .into_iter()
            .map(|entries| {
                entries
                    .into_iter()
                    .filter_map(|(key, element)| {
                        let model = related.get(&key)?.clone();
                        Some(Pivoted {
                            model,
                            pivot: path.pivot(element),
                        })
                    })
                    .collect()
            })
            .collect())
    }

    /// Returns the condition that a parent refers to at least one related row, as
    /// `User::has('roles')`.
    ///
    /// # Errors
    ///
    /// Returns the same errors as [`exists_where`](Self::exists_where).
    pub async fn exists(&self) -> laravel::Result<Condition> {
        self.exists_where(None::<Condition>).await
    }

    /// Returns the condition that a parent refers to a related row that meets `condition`, as
    /// `User::whereHas('roles', ...)`. Negate it with `!` for `whereDoesntHave`.
    ///
    /// SQL can't compare a JSON array with a column on every driver, so this runs a query for the
    /// keys of the matching related rows first, and the condition binds them. It's a snapshot:
    /// rows that change afterwards don't change the condition, and many matching rows make a
    /// long condition. On SQLite it needs an array of keys, not of objects.
    ///
    /// The query for the keys runs on the related model's connection. For parents on another
    /// connection, call this inside `laravel::db::using_connection`.
    ///
    /// # Errors
    ///
    /// Returns a [`JsonRelationError`] when the path is malformed,
    /// [`JsonRelationError::UnsupportedKey`] when a related row's key serializes to a JSON object or
    /// array, and the query's errors.
    pub async fn exists_where(&self, condition: impl IntoCondition) -> laravel::Result<Condition> {
        let path = self.path()?;
        let keys = framework::query::<N>()
            .filter(condition)
            .pluck(self.owner)
            .await?;
        if keys.is_empty() {
            return Ok(nothing());
        }
        let array = path.expr(self.local);
        let checks = keys
            .iter()
            .map(|key| Ok(array.clone().json_contains(path.needle(key)?)))
            .collect::<Result<Vec<_>, JsonRelationError>>()?;
        Ok(any(checks))
    }
}
