//! [`BelongsToJson`]: a JSON array of keys that refers to many related rows.

use std::collections::{HashMap, HashSet};
use std::fmt;

use laravel::db::{Builder, Condition, IntoCondition, any};
use laravel::model::{Column, Model, ModelKey, SyncChanges};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};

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
    T: Serialize + DeserializeOwned,
    N: Model,
    K: ModelKey,
{
    fn path(&self) -> Result<ArrayPath, JsonRelationError> {
        ArrayPath::parse(self.path)
    }

    /// Returns the related keys that `parent` holds, in the array's order, without repeats.
    ///
    /// # Errors
    ///
    /// Returns a [`JsonRelationError`] when the path is malformed, the column holds something
    /// other than an array there, or an element isn't a key.
    pub fn keys(&self, parent: &P) -> laravel::Result<Vec<K>> {
        Ok(self.path()?.keys(self.local, parent)?)
    }

    /// Returns the query of `parent`'s related models, as `$user->roles()`.
    ///
    /// # Errors
    ///
    /// Returns the same errors as [`keys`](Self::keys).
    pub fn query(&self, parent: &P) -> laravel::Result<Builder<N>> {
        Ok(framework::query::<N>().filter(self.owner.expr().is_in(self.keys(parent)?)))
    }

    /// Loads `parent`'s related models, as `$user->roles`, in the array's order.
    ///
    /// # Errors
    ///
    /// Returns the same errors as [`keys`](Self::keys), and the query's errors.
    pub async fn get(&self, parent: &P) -> laravel::Result<Vec<N>> {
        let mut related = self.load(std::slice::from_ref(parent)).await?;
        Ok(related.pop().unwrap_or_default())
    }

    /// Loads the related models of every parent with as few queries as possible, as
    /// `User::with('roles')`. The result has one list per parent, in the parents' order, and each
    /// list follows its parent's array.
    ///
    /// # Errors
    ///
    /// Returns the same errors as [`keys`](Self::keys), and the query's errors.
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
            let query =
                clauses(framework::query::<N>().filter(self.owner.expr().is_in(chunk.to_vec())));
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
    /// # Errors
    ///
    /// Returns a [`JsonRelationError`] when the path is malformed, and the query's errors.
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

    /// Returns `parent`'s column with `keys` added to the array, as `$user->roles()->attach()`.
    /// A key the array already holds stays once. An array of objects gets an object that holds
    /// only the key.
    ///
    /// Save the returned value with `update!`; the relation doesn't write to the database.
    ///
    /// # Errors
    ///
    /// Returns a [`JsonRelationError`] when the path is malformed or the column holds something
    /// other than an array there.
    pub fn attach(
        &self,
        parent: &P,
        keys: impl IntoIterator<Item = K>,
    ) -> laravel::Result<(T, SyncChanges<K>)> {
        self.attach_with(parent, keys.into_iter().map(|key| (key, Map::new())))
    }

    /// Returns `parent`'s column with each key and its pivot values added to an array of
    /// objects, as `$user->roles()->attach([1 => ['active' => true]])`. An object that already
    /// holds the key gets the pivot values merged into it, and its key is in `updated`.
    ///
    /// # Errors
    ///
    /// Returns the same errors as [`attach`](Self::attach), and
    /// [`JsonRelationError::InvalidPath`] when a pivot isn't empty and the array holds keys, not
    /// objects.
    pub fn attach_with(
        &self,
        parent: &P,
        pivots: impl IntoIterator<Item = (K, Map<String, Value>)>,
    ) -> laravel::Result<(T, SyncChanges<K>)> {
        let path = self.path()?;
        let mut changes = no_changes();
        let value = path.edit::<P, T, K>(self.local, parent, |mut elements, element| {
            for (key, values) in pivots {
                if !values.is_empty() && !path.holds_objects() {
                    return Err(JsonRelationError::InvalidPath {
                        path: self.path.to_owned(),
                        reason: "pivot values need an array of objects, such as `roles[]->role_id`",
                    });
                }
                match elements
                    .iter_mut()
                    .find(|(existing, _)| existing.as_ref() == Some(&key))
                {
                    Some((_, Value::Object(object))) if !values.is_empty() => {
                        object.extend(values);
                        changes.updated.push(key);
                    }
                    Some(_) => {}
                    None => {
                        let mut new = element(&key)?;
                        if let Value::Object(object) = &mut new {
                            object.extend(values);
                        }
                        elements.push((Some(key.clone()), new));
                        changes.attached.push(key);
                    }
                }
            }
            Ok(elements.into_iter().map(|(_, element)| element).collect())
        })?;
        Ok((value, changes))
    }

    /// Returns `parent`'s column without the elements that hold `keys`, as
    /// `$user->roles()->detach([1, 2])`.
    ///
    /// # Errors
    ///
    /// Returns the same errors as [`attach`](Self::attach).
    pub fn detach(
        &self,
        parent: &P,
        keys: impl IntoIterator<Item = K>,
    ) -> laravel::Result<(T, SyncChanges<K>)> {
        let keys: Vec<K> = keys.into_iter().collect();
        self.retain(parent, |key| !keys.contains(key))
    }

    /// Returns `parent`'s column with an empty array, as `$user->roles()->detach()`.
    ///
    /// # Errors
    ///
    /// Returns the same errors as [`attach`](Self::attach).
    pub fn detach_all(&self, parent: &P) -> laravel::Result<(T, SyncChanges<K>)> {
        self.retain(parent, |_| false)
    }

    fn retain(
        &self,
        parent: &P,
        keep: impl Fn(&K) -> bool,
    ) -> laravel::Result<(T, SyncChanges<K>)> {
        let path = self.path()?;
        let mut changes = no_changes();
        let value = path.edit::<P, T, K>(self.local, parent, |elements, _| {
            Ok(elements
                .into_iter()
                .filter(|(key, _)| match key {
                    Some(key) if !keep(key) => {
                        if !changes.detached.contains(key) {
                            changes.detached.push(key.clone());
                        }
                        false
                    }
                    _ => true,
                })
                .map(|(_, element)| element)
                .collect())
        })?;
        Ok((value, changes))
    }

    /// Returns `parent`'s column with an array of exactly `keys`, in their order, as
    /// `$user->roles()->sync([1, 2])`. A key the array already held keeps its object and pivot
    /// values.
    ///
    /// # Errors
    ///
    /// Returns the same errors as [`attach`](Self::attach).
    pub fn sync(
        &self,
        parent: &P,
        keys: impl IntoIterator<Item = K>,
    ) -> laravel::Result<(T, SyncChanges<K>)> {
        let path = self.path()?;
        let mut changes = no_changes();
        let value = path.edit::<P, T, K>(self.local, parent, |elements, element| {
            let mut synced: Vec<(K, Value)> = Vec::new();
            for key in keys {
                if synced.iter().any(|(existing, _)| *existing == key) {
                    continue;
                }
                let kept = elements
                    .iter()
                    .find(|(existing, _)| existing.as_ref() == Some(&key))
                    .map(|(_, element)| element.clone());
                let new = if let Some(element) = kept {
                    element
                } else {
                    changes.attached.push(key.clone());
                    element(&key)?
                };
                synced.push((key, new));
            }
            for key in elements.into_iter().filter_map(|(key, _)| key) {
                if !synced.iter().any(|(kept, _)| *kept == key) && !changes.detached.contains(&key)
                {
                    changes.detached.push(key);
                }
            }
            Ok(synced.into_iter().map(|(_, element)| element).collect())
        })?;
        Ok((value, changes))
    }

    /// Returns `parent`'s column with each of `keys` removed when the array holds it and added
    /// when it doesn't, as `$user->roles()->toggle([1, 2])`.
    ///
    /// # Errors
    ///
    /// Returns the same errors as [`attach`](Self::attach).
    pub fn toggle(
        &self,
        parent: &P,
        keys: impl IntoIterator<Item = K>,
    ) -> laravel::Result<(T, SyncChanges<K>)> {
        let path = self.path()?;
        let mut changes = no_changes();
        let value = path.edit::<P, T, K>(self.local, parent, |mut elements, element| {
            for key in keys {
                let held = elements
                    .iter()
                    .any(|(existing, _)| existing.as_ref() == Some(&key));
                if held {
                    elements.retain(|(existing, _)| existing.as_ref() != Some(&key));
                    changes.detached.push(key);
                } else {
                    elements.push((Some(key.clone()), element(&key)?));
                    changes.attached.push(key);
                }
            }
            Ok(elements.into_iter().map(|(_, element)| element).collect())
        })?;
        Ok((value, changes))
    }
}

/// Empty changes. `SyncChanges` derives `Default`, which needs `K: Default`.
fn no_changes<K>() -> SyncChanges<K> {
    SyncChanges {
        attached: Vec::new(),
        detached: Vec::new(),
        updated: Vec::new(),
    }
}
