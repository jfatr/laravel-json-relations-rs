# laravel-json-relations

What [`staudenmeir/eloquent-json-relations`](https://github.com/staudenmeir/eloquent-json-relations)
does that [Laravel for Rust](https://docs.rs/laravel-rust) (`laravel-rust` 0.7) and serde don't:
**loading the JSON relations of many models at once, and `has`/`whereHas` filters by them.**
Everything else in the PHP package is native already. This crate covers only what's missing.

```toml
[dependencies]
laravel = { package = "laravel-rust", version = "0.7", features = ["database-sqlite"] }
laravel-json-relations = "0.6"
```

For Laravel Rust 0.5 applications, keep `laravel-json-relations` on the 0.5.x series.

Applications still on `laravel-rust` 0.4 use `laravel-json-relations = "0.4"`, and those on 0.3 use
`"0.3"`: each version of this crate follows one minor version of laravel-rust, so an application
never builds two of them.

The application's own `laravel` dependency picks the database driver; this crate's `sqlite`,
`postgres` and `mysql` features only matter when it is built alone.

## What's native, and what isn't

| eloquent-json-relations | In Rust | |
|---|---|---|
| `$casts = ['options' => 'json']` | a `Json<T>` field, with your own `T` | native (serde) |
| `$user->roles` / `->roles()` (`belongsToJson`) | `Role::query().filter(Role::id.is_in(user.options.role_ids.clone()))` | native |
| `$role->users` (`hasManyJson`) | `User::query().filter(col("users.options->role_ids").json_contains(role.id))` | native |
| `$user->posts` (`hasMany` with `options->author_id`) | `Post::query().filter(col("posts.meta->author_id").eq(user.id))` | native |
| `$post->author` (`belongsTo` with a JSON key) | `User::query().find(post.meta.author_id)` | native |
| `attach`, `detach`, `sync`, `toggle`, `associate`, `dissociate` | edit the `Json<T>` field (`push`, `retain`, assign) and save with `update!` | native |
| `where('options->x', ..)`, `whereJsonContains`, `whereJsonLength` | `col("options->x")`, `.json_contains(..)`, `.json_length()` | native |
| **eager loading** `User::with('roles')` for a list of models | `User::ROLES.load(&users)` | **this crate** |
| `$role->pivot` of an array of objects, while eager loading | `User::ROLE_OBJECTS.load_pivot(&users)` | **this crate** |
| **`has`, `whereHas`, `whereDoesntHave`** | `User::ROLES.exists_where(cond).await?`, `!` | **this crate** |
| constrained eager loading `User::with(['roles' => fn ($q) => ..])` | `User::ROLES.load_with(&users, \|q\| q.filter(..))` | **this crate** |
| `withCount('roles')` | `load(..)` + `len()` | via this crate |
| `BelongsToMany` with JSON pivot columns, morph relations with JSON keys, `hasManyThroughJson`, composite keys | — | not ported |

Why the two remaining pieces aren't native:

- **Eager loading.** In laravel-rust a relation is a model field with an attribute (`#[belongs_to]`,
  `#[has_many]`, …) that `#[model]` turns into a relation method for `with`, `has` and
  `with_count`. Those attributes are a closed set, and the machinery behind them
  (`AnyRelation`, `Model::__relation`) is `#[doc(hidden)]`: the framework has **no extension point
  for custom relations**. Without one, loading the roles of 100 users natively is 100 queries, or a
  hand-written batch that collects the keys, chunks them, and gives each user its rows back.
- **`whereHas`.** A correlated subquery that compares a JSON value with a column isn't portable:
  PostgreSQL's `->>` reads text, which doesn't compare with `bigint`, and the framework's
  `json_contains` binds a value, not a column.

## Native usage

```rust
use laravel::db::{Json, col};
use laravel::model::{model, update};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct UserOptions {
    #[serde(default)]
    pub role_ids: Vec<i64>,
}

#[model]
pub struct User {
    pub id: i64,
    pub options: Json<UserOptions>,
}

#[model]
pub struct Role {
    pub id: i64,
    pub name: String,
}

async fn native(role: &Role) -> laravel::Result<()> {
    let mut user = User::query().find_or_fail(1).await?;

    // $user->roles
    let roles = Role::query().filter(Role::id.is_in(user.options.role_ids.clone())).get().await?;
    // $role->users
    let users = User::query()
        .filter(col("users.options->role_ids").json_contains(role.id))
        .get()
        .await?;

    // $user->roles()->attach(4); $user->save();
    let mut options = user.options.clone();
    if !options.role_ids.contains(&4) {
        options.role_ids.push(4);
    }
    update!(user { options }).await?;
    Ok(())
}
```

`update!` moves the model's `updated_at`, if it has one. To keep it, pass it with the JSON:
`update!(user { options, updated_at: imported_at })`.

## What this crate adds

Relations are values, usually associated constants of the model. Paths are written as in PHP
but start inside the column that the first argument names: `'options->roles[]->role_id'` becomes
`(User::options, "roles[]->role_id")`.

| Type | PHP | Declared as |
|---|---|---|
| `BelongsToJson` | `belongsToJson(Role::class, 'options->role_ids')` | `BelongsToJson::new(User::options, "role_ids", Role::id)` |
| `HasManyJson` | `hasManyJson(User::class, 'options->role_ids')` | `HasManyJson::new(Role::id, User::options, "role_ids")` |
| `BelongsToJsonKey` | `belongsTo(User::class, 'meta->author_id')` | `BelongsToJsonKey::new(Post::meta, "author_id", User::id)` |
| `HasManyJsonKey` | `hasMany(Post::class, 'meta->author_id')` | `HasManyJsonKey::new(User::id, Post::meta, "author_id")` |

Each has `load(&parents)` / `load_with(&parents, clauses)`, which return one list per parent in
the parents' order (`Option<N>` for `BelongsToJsonKey`) with one query per 1000 keys (500 for `HasManyJson` to stay below SQLite's expression depth limit), and
`exists()` / `exists_where(condition)`, which return a `Condition` for the parent query.
As laravel-rust's own `load`, the loaders query the related model on the connection each parent
was read from (unless the related model names its own with `#[model(connection)]`), so a list may
mix parents of several connections, with one set of queries per connection.
`BelongsToJson` also has `load_pivot`, whose `Pivoted { model, pivot }` holds the members of the
array's object other than the key.

```rust
use laravel::db::Json;
use laravel::model::model;
use laravel_json_relations::{BelongsToJson, BelongsToJsonKey};
use serde_json::Value;

#[model]
pub struct User {
    pub id: i64,
    pub name: String,
    // {"role_ids": [1, 2], "roles": [{"role_id": 1, "active": true}]}
    pub options: Json<Value>,
}

#[model]
pub struct Role {
    pub id: i64,
    pub name: String,
}

#[model]
pub struct Post {
    pub id: i64,
    pub meta: Json<Value>, // {"author_id": 1}
}

impl User {
    pub const ROLES: BelongsToJson<User, Json<Value>, Role, i64> =
        BelongsToJson::new(User::options, "role_ids", Role::id);
    pub const ROLE_OBJECTS: BelongsToJson<User, Json<Value>, Role, i64> =
        BelongsToJson::new(User::options, "roles[]->role_id", Role::id);
}

impl Post {
    pub const AUTHOR: BelongsToJsonKey<Post, Json<Value>, User, i64> =
        BelongsToJsonKey::new(Post::meta, "author_id", User::id);
}

async fn example() -> laravel::Result<()> {
    // User::with('roles')->get()
    let users = User::query().get().await?;
    for (user, roles) in users.iter().zip(User::ROLES.load(&users).await?) {
        println!("{}: {} roles", user.name, roles.len());
    }

    // $role->pivot->active
    for role in &User::ROLE_OBJECTS.load_pivot(&users).await?[0] {
        println!("{} active: {}", role.model.name, role.pivot["active"]);
    }

    // User::whereHas('roles', fn ($q) => $q->where('name', 'admin')) / whereDoesntHave
    let is_admin = User::ROLES.exists_where(Role::name.eq("admin")).await?;
    let admins = User::query().filter(is_admin.clone()).get().await?;
    let others = User::query().filter(!is_admin).get().await?;

    // Post::with('author'), Post::doesntHave('author')
    let posts = Post::query().get().await?;
    let authors = Post::AUTHOR.load(&posts).await?;
    let orphans = Post::query().filter(!Post::AUTHOR.exists().await?).get().await?;
    Ok(())
}
```

A malformed path, JSON of the wrong shape, or an element that isn't a key is a typed
`JsonRelationError` inside `laravel::Error`, never a panic.

## Differences from the PHP package

- **Not `#[model]` relations.** `with`, `with_where`, `with_required`, `has`, `with_count`,
  `load_missing`, `load_where` and serialization of loaded relations don't know them; `load` and
  `load_with` return lists instead of filling a field.
- **`exists_where` runs a query first.** It reads the keys of the matching related rows and binds
  them in the condition (`IN (..)`, or one `json_contains` per key for `BelongsToJson`). The
  condition is a snapshot, and many matching rows make a long condition.
- **Arrays of objects on SQLite.** SQLite can't search them, so `HasManyJson::load` and
  `BelongsToJson::exists_where` with `roles[]->role_id` need PostgreSQL or MySQL.
  `HasManyJson::exists_where` reads the arrays in Rust, so it works everywhere.
- **Keys are JSON primitives.** `HasManyJson::load`/`load_with` and `BelongsToJson::exists`/
  `exists_where` search the arrays with `json_contains`, which tests containment, so they refuse a
  key that serializes to a JSON object or array with `JsonRelationError::UnsupportedKey`, on every
  driver. Eloquent's keys are always scalars; the other methods read the arrays in Rust and
  accept any key.
- **Key matching.** Rust reads keys loosely, like PHP (`"3"` matches `3`); SQL doesn't, so
  queries that search arrays only find keys stored with the key's JSON type.
- **`whereDoesntHave` and missing keys.** The negation of `BelongsToJsonKey::exists_where`
  matches parents without a key, as `whereDoesntHave` does.
- **`exists_where` and connections.** Its query for the related keys runs on the related model's
  connection, not the parent query's, because a `Condition` doesn't know where it will run. For
  parents on another connection, call it inside `laravel::db::using_connection(name, ..)`.
- **Databases.** SQLite, PostgreSQL and MySQL/MariaDB; laravel-rust has no SQL Server driver.

## With laravel-rust 0.5

- **Lost connections.** laravel-rust runs a query once more when its connection drops, except in a
  transaction. This crate's queries only read, so running twice is harmless. The native writes
  above set the whole JSON column, so a repeated `attach` adds the key once; like any such write, it
  replaces what another process wrote to the column in the meantime.
- **Vector searches by text.** With laravel-rust's `ai` feature, a text given to `similar_to` or
  `cosine_distance` works in the clauses of `load_with` and `load_pivot_with` and in the condition
  of `exists_where`. Each query that runs with it embeds it, and laravel-rust caches the embedding.

## Upgrading from 0.3

laravel-rust 0.4's `laravel::str::Ulid` binds, serializes and stores lowercase values, and
parses either case. Where JSON holds ULID keys that 0.3 wrote in uppercase:

- `BelongsToJson` and `BelongsToJsonKey` still find their related rows: they read the keys in Rust
  and bind them in lowercase, so only the related table's own keys need lowercasing, as the
  laravel-rust upgrade guide says.
- `HasManyJson` and `HasManyJsonKey` search the JSON in SQL, which compares text by case on every
  driver (MySQL's JSON comparisons too), so they miss the uppercase keys, and so do
  `BelongsToJson::exists_where` and `BelongsToJsonKey::exists_where`. Rewrite those JSON values
  in lowercase.

`tests/ulid.rs` shows each case.

## Development

```bash
scripts/check
```

It runs `cargo fmt --check`, clippy with `-D warnings` (pedantic), the unit and integration tests
(in-memory SQLite, `tests/`, including `tests/native.rs` for the native equivalents above),
doctests (this README included), and `cargo doc` with `-D warnings`. The same integration tests run on
PostgreSQL or MySQL when a server URL is set, with the driver's feature. On PostgreSQL they need the
pgvector extension, for the vector searches:

```bash
POSTGRES_URL=postgres://postgres:postgres@localhost/json_relations cargo test --features postgres
MYSQL_URL=mysql://root:root@localhost/json_relations cargo test --features mysql
```

Each test borrows a numbered copy of the URL's database (`json_relations_1`, `json_relations_2`, …)
and drops and rebuilds its tables, and `tests/lost_connection.rs` drops and rebuilds
`json_relations_lost_reads`, `json_relations_lost_transaction` and `json_relations_lost_attach`, so
name a database whose copies hold nothing to keep.

See [AGENTS.md](AGENTS.md).

## License

MIT, like the PHP package.
