//! [`BelongsToJsonKey`] and [`HasManyJsonKey`]: a one-to-many relation whose foreign key is a
//! value inside a JSON column.

use std::collections::{HashMap, HashSet};
use std::fmt;

use laravel::db::{Builder, Condition, IntoCondition};
use laravel::model::{Column, Model, ModelKey};
use serde::Serialize;

use crate::path::KeyPath;
use crate::{CHUNK, JsonRelationError, framework};

/// A relation whose parent holds the related key inside a JSON column, as PHP's `belongsTo`
/// with a foreign key such as `options->user_id`.
///
/// The key is at `path` in the parent's `foreign` column and refers to the related model's
/// `owner` column, such as a post's author through `options->author_id`.
///
/// ```no_run
/// # async fn example() -> laravel::Result<()> {
/// use laravel::db::Json;
/// use laravel::model::model;
/// use laravel_json_relations::BelongsToJsonKey;
///
/// #[model]
/// pub struct User {
///     pub id: i64,
/// }
///
/// #[model]
/// pub struct Post {
///     pub id: i64,
///     pub options: Json<serde_json::Value>,
/// }
///
/// impl Post {
///     pub const AUTHOR: BelongsToJsonKey<Post, Json<serde_json::Value>, User, i64> =
///         BelongsToJsonKey::new(Post::options, "author_id", User::id);
/// }
///
/// let posts = Post::query().get().await?;
/// let authors = Post::AUTHOR.load(&posts).await?;
/// let orphans = Post::query().filter(!Post::AUTHOR.exists().await?).get().await?;
/// # Ok(()) }
/// ```
pub struct BelongsToJsonKey<P, T, N, K> {
    foreign: Column<P, T>,
    path: &'static str,
    owner: Column<N, K>,
}

/// The inverse of [`BelongsToJsonKey`]: the related rows that hold the parent's key inside a
/// JSON column, as PHP's `hasMany` with a foreign key such as `options->user_id`.
///
/// The parent's `local` column, usually its key, is held at `path` in the related model's
/// `foreign` column.
///
/// ```no_run
/// # async fn example() -> laravel::Result<()> {
/// # use laravel::db::Json;
/// # use laravel::model::model;
/// # #[model] pub struct User { pub id: i64 }
/// # #[model] pub struct Post { pub id: i64, pub options: Json<serde_json::Value> }
/// use laravel_json_relations::HasManyJsonKey;
///
/// const POSTS: HasManyJsonKey<User, i64, Post, Json<serde_json::Value>> =
///     HasManyJsonKey::new(User::id, Post::options, "author_id");
///
/// let users = User::query().get().await?;
/// let posts = POSTS.load(&users).await?;
/// let authors = User::query().filter(POSTS.exists().await?).get().await?;
/// # Ok(()) }
/// ```
pub struct HasManyJsonKey<P, K, N, T> {
    local: Column<P, K>,
    foreign: Column<N, T>,
    path: &'static str,
}

macro_rules! copy_debug {
    ($name:ident, $($field:ident),+) => {
        impl<A, B, C, D> Clone for $name<A, B, C, D> {
            fn clone(&self) -> Self {
                *self
            }
        }

        impl<A, B, C, D> Copy for $name<A, B, C, D> {}

        impl<A, B, C, D> fmt::Debug for $name<A, B, C, D> {
            fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter
                    .debug_struct(stringify!($name))
                    $(.field(stringify!($field), &self.$field.name()))+
                    .field("path", &self.path)
                    .finish()
            }
        }
    };
}

copy_debug!(BelongsToJsonKey, foreign, owner);
copy_debug!(HasManyJsonKey, local, foreign);

impl<P, T, N, K> BelongsToJsonKey<P, T, N, K> {
    /// Declares the relation: the value at `path` in the parent's `foreign` column holds a value
    /// of the related model's `owner` column.
    ///
    /// The path's keys hold letters, digits, `_`, and `-`, separated by `->`, such as
    /// `author->id`. A malformed path makes every method return
    /// [`JsonRelationError::InvalidPath`].
    #[must_use]
    pub const fn new(foreign: Column<P, T>, path: &'static str, owner: Column<N, K>) -> Self {
        Self {
            foreign,
            path,
            owner,
        }
    }
}

impl<P, T, N, K> BelongsToJsonKey<P, T, N, K>
where
    P: Model,
    T: Serialize,
    N: Model,
    K: ModelKey,
{
    fn path(&self) -> Result<KeyPath, JsonRelationError> {
        KeyPath::parse(self.path)
    }

    /// Loads the related model of every parent with as few queries as possible, as
    /// `Post::with('author')`, in the parents' order.
    ///
    /// # Errors
    ///
    /// Returns a [`JsonRelationError`] when the path is malformed or a parent's value there isn't
    /// a key, and the query's errors.
    pub async fn load(&self, parents: &[P]) -> laravel::Result<Vec<Option<N>>> {
        self.load_with(parents, |query| query).await
    }

    /// Loads the related models like [`load`](Self::load), with `clauses` on the related query.
    ///
    /// # Errors
    ///
    /// Returns the same errors as [`load`](Self::load).
    pub async fn load_with(
        &self,
        parents: &[P],
        clauses: impl Fn(Builder<N>) -> Builder<N>,
    ) -> laravel::Result<Vec<Option<N>>> {
        let path = self.path()?;
        let mut lists: Vec<Option<N>> = vec![None; parents.len()];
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
        path: &KeyPath,
        parents: &[&P],
        connection: Option<&str>,
        clauses: impl Fn(Builder<N>) -> Builder<N>,
    ) -> laravel::Result<Vec<Option<N>>> {
        let keys = parents
            .iter()
            .map(|parent| path.key::<P, T, K>(self.foreign, parent))
            .collect::<Result<Vec<_>, _>>()?;
        let mut seen = HashSet::new();
        let unique: Vec<K> = keys
            .iter()
            .flatten()
            .filter(|key| seen.insert(*key))
            .cloned()
            .collect();
        let mut related = HashMap::new();
        for chunk in unique.chunks(CHUNK) {
            let query = clauses(
                framework::related::<N>(connection).filter(self.owner.expr().is_in(chunk.to_vec())),
            );
            for model in query.get().await? {
                related.insert(framework::value(self.owner, &model).clone(), model);
            }
        }
        Ok(keys
            .into_iter()
            .map(|key| key.and_then(|key| related.get(&key).cloned()))
            .collect())
    }

    /// Returns the condition that a parent refers to a related row, as `Post::has('author')`.
    ///
    /// # Errors
    ///
    /// Returns the same errors as [`exists_where`](Self::exists_where).
    pub async fn exists(&self) -> laravel::Result<Condition> {
        self.exists_where(None::<Condition>).await
    }

    /// Returns the condition that a parent refers to a related row that meets `condition`, as
    /// `Post::whereHas('author', ...)`. Negate it with `!` for `whereDoesntHave`.
    ///
    /// PostgreSQL can't compare a JSON value with a column of another type, so this runs a query
    /// for the keys of the matching related rows first, and the condition binds them.
    ///
    /// The query for the keys runs on the related model's connection. For parents on another
    /// connection, call this inside `laravel::db::using_connection`.
    ///
    /// # Errors
    ///
    /// Returns [`JsonRelationError::InvalidPath`] when the path is malformed, and the query's
    /// errors.
    pub async fn exists_where(&self, condition: impl IntoCondition) -> laravel::Result<Condition> {
        let path = self.path()?;
        let keys = framework::query::<N>()
            .filter(condition)
            .pluck(self.owner)
            .await?;
        let key = path.expr(self.foreign);
        // `is_not_null` makes the condition false, not NULL, for a parent without a key, so its
        // negation matches that parent, as `whereDoesntHave` does.
        Ok(key.clone().is_not_null() & key.is_in(keys))
    }
}

impl<P, K, N, T> HasManyJsonKey<P, K, N, T> {
    /// Declares the relation: the value at `path` in the related model's `foreign` column holds a
    /// value of the parent's `local` column.
    ///
    /// The path takes the same form as [`BelongsToJsonKey::new`]'s.
    #[must_use]
    pub const fn new(local: Column<P, K>, foreign: Column<N, T>, path: &'static str) -> Self {
        Self {
            local,
            foreign,
            path,
        }
    }
}

impl<P, K, N, T> HasManyJsonKey<P, K, N, T>
where
    P: Model,
    K: ModelKey,
    N: Model,
    T: Serialize,
{
    fn path(&self) -> Result<KeyPath, JsonRelationError> {
        KeyPath::parse(self.path)
    }

    /// Loads the related models of every parent with as few queries as possible, as
    /// `User::with('posts')`. The result has one list per parent, in the parents' order, and each
    /// list follows the related query's order.
    ///
    /// # Errors
    ///
    /// Returns [`JsonRelationError::InvalidPath`] when the path is malformed, the query's errors, and a
    /// [`JsonRelationError`] when a related row's value at the path isn't a key.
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
        path: &KeyPath,
        parents: &[&P],
        connection: Option<&str>,
        clauses: impl Fn(Builder<N>) -> Builder<N>,
    ) -> laravel::Result<Vec<Vec<N>>> {
        let mut positions: HashMap<K, Vec<usize>> = HashMap::new();
        for (index, parent) in parents.iter().enumerate() {
            positions
                .entry(framework::value(self.local, parent).clone())
                .or_default()
                .push(index);
        }
        let keys: Vec<K> = positions.keys().cloned().collect();
        let mut lists: Vec<Vec<N>> = vec![Vec::new(); parents.len()];
        for chunk in keys.chunks(CHUNK) {
            let query = clauses(
                framework::related::<N>(connection)
                    .filter(path.expr(self.foreign).is_in(chunk.to_vec())),
            );
            for model in query.get().await? {
                let Some(key) = path.key::<N, T, K>(self.foreign, &model)? else {
                    continue;
                };
                for &index in positions.get(&key).into_iter().flatten() {
                    lists[index].push(model.clone());
                }
            }
        }
        Ok(lists)
    }

    /// Returns the condition that a parent has at least one related row, as `User::has('posts')`.
    ///
    /// # Errors
    ///
    /// Returns the same errors as [`exists_where`](Self::exists_where).
    pub async fn exists(&self) -> laravel::Result<Condition> {
        self.exists_where(None::<Condition>).await
    }

    /// Returns the condition that a parent has a related row that meets `condition`, as
    /// `User::whereHas('posts', ...)`. Negate it with `!` for `whereDoesntHave`.
    ///
    /// Like [`BelongsToJsonKey::exists_where`], it runs a query for the keys that the matching
    /// related rows hold first, and the condition binds them.
    ///
    /// The query for the keys runs on the related model's connection. For parents on another
    /// connection, call this inside `laravel::db::using_connection`.
    ///
    /// # Errors
    ///
    /// Returns a [`JsonRelationError`] when the path is malformed or a related row's value at the
    /// path isn't a key, and the query's errors.
    pub async fn exists_where(&self, condition: impl IntoCondition) -> laravel::Result<Condition> {
        let path = self.path()?;
        let related = framework::query::<N>()
            .filter(condition)
            .filter(path.expr(self.foreign).is_not_null())
            .get()
            .await?;
        let mut keys = HashSet::new();
        for model in &related {
            keys.extend(path.key::<N, T, K>(self.foreign, model)?);
        }
        Ok(self.local.expr().is_in(keys))
    }
}
