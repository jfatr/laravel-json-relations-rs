# laravel-json-relations

Relations through JSON columns for [Laravel for Rust](https://docs.rs/laravel-rust)
(`laravel-rust` 0.1), ported from
[`staudenmeir/eloquent-json-relations`](https://github.com/staudenmeir/eloquent-json-relations).

```toml
[dependencies]
laravel = { package = "laravel-rust", version = "0.1", features = ["database-sqlite"] }
laravel-json-relations = { path = "../laravel-json-relations-rs" }
```

The crate needs `laravel-rust`'s `database` layer, which refuses to build without a driver. The
application's own `laravel` dependency picks the driver (`database-sqlite`, `database-postgres`
or `database-mysql`); this crate's `sqlite`, `postgres` and `mysql` features only matter when it
is built alone.

## Why relations are values here

In `laravel-rust` a relation is a model field with an attribute (`#[belongs_to]`, `#[has_many]`,
…) that `#[model]` turns into a relation method. The set of attributes is closed, and the trait
behind it (`AnyRelation`) and the lookup `#[model]` generates (`Model::__relation`) are
`#[doc(hidden)]`: **the framework has no extension point for custom relations**, so a package
can't make `User::query().with(..)`, `.has(..)` or `.with_count(..)` understand a JSON relation.

This crate therefore declares each relation as a value, usually an associated constant of the
model, whose methods are built on the query builder with bound values:

| Method | Does | PHP |
|---|---|---|
| `query(&parent)` | the related query of one parent (`Builder<N>`) | `$user->roles()` |
| `get(&parent)` | loads one parent's related models | `$user->roles` |
| `load(&parents)` / `load_with(&parents, clauses)` | loads many parents' related models in one query per 1000 keys, as one list per parent | `User::with('roles')` |
| `exists()` / `exists_where(condition)` | a `Condition` for the parent query; negate with `!` | `has`, `whereHas`, `whereDoesntHave` |

## Usage

```rust
use laravel::db::Json;
use laravel::model::{model, update};
use laravel_json_relations::{BelongsToJson, BelongsToJsonKey, HasManyJson, HasManyJsonKey};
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
    pub title: String,
    pub meta: Json<Value>, // {"author_id": 1}
}

impl User {
    // $this->belongsToJson(Role::class, 'options->role_ids')
    pub const ROLES: BelongsToJson<User, Json<Value>, Role, i64> =
        BelongsToJson::new(User::options, "role_ids", Role::id);
    // $this->belongsToJson(Role::class, 'options->roles[]->role_id')
    pub const ROLE_OBJECTS: BelongsToJson<User, Json<Value>, Role, i64> =
        BelongsToJson::new(User::options, "roles[]->role_id", Role::id);
    // $this->hasMany(Post::class, 'meta->author_id')
    pub const POSTS: HasManyJsonKey<User, i64, Post, Json<Value>> =
        HasManyJsonKey::new(User::id, Post::meta, "author_id");
}

impl Role {
    // $this->hasManyJson(User::class, 'options->role_ids')
    pub const USERS: HasManyJson<Role, i64, User, Json<Value>> =
        HasManyJson::new(Role::id, User::options, "role_ids");
}

impl Post {
    // $this->belongsTo(User::class, 'meta->author_id')
    pub const AUTHOR: BelongsToJsonKey<Post, Json<Value>, User, i64> =
        BelongsToJsonKey::new(Post::meta, "author_id", User::id);
}

async fn example() -> laravel::Result<()> {
    let mut ann = User::query().find_or_fail(1).await?;

    // Lazy: $ann->roles, $ann->roles()->where(...)->get()
    let roles = User::ROLES.get(&ann).await?;
    let admins = User::ROLES.query(&ann)?.filter(Role::name.eq("admin")).get().await?;

    // Eager: User::with('roles')->get(), one list per user in the users' order.
    let users = User::query().get().await?;
    for (user, roles) in users.iter().zip(User::ROLES.load(&users).await?) {
        println!("{}: {} roles", user.name, roles.len());
    }

    // Pivot values of an array of objects: $role->pivot->active
    for role in &User::ROLE_OBJECTS.load_pivot(&users).await?[0] {
        println!("{} active: {}", role.model.name, role.pivot["active"]);
    }

    // User::whereHas('roles', fn ($q) => $q->where('name', 'admin')) / whereDoesntHave
    let is_admin = User::ROLES.exists_where(Role::name.eq("admin")).await?;
    let admins = User::query().filter(is_admin.clone()).get().await?;
    let others = User::query().filter(!is_admin).get().await?;

    // $ann->roles()->sync([1, 3]); $ann->save();
    let (options, changes) = User::ROLES.sync(&ann, [1, 3])?;
    update!(ann { options }).await?;
    println!("attached {:?}, detached {:?}", changes.attached, changes.detached);

    // $post->author()->associate($ann); $post->save();
    let mut post = Post::query().find_or_fail(1).await?;
    let meta = Post::AUTHOR.associate(&post, &ann)?;
    update!(post { meta }).await?;
    Ok(())
}
```

Paths are written as in PHP but start inside the column, which the first argument names:
`'options->roles[]->role_id'` becomes `(User::options, "roles[]->role_id")`. Keys hold letters,
digits, `_` and `-`; one key may end in `[]` to name an array of objects. An empty path means
the column itself holds the array. A malformed path, JSON of the wrong shape, or an element
that isn't a key is a typed `JsonRelationError` inside `laravel::Error`, never a panic.

The column may be any `Serialize + DeserializeOwned` type, such as `Json<Value>`,
`Option<Json<Value>>` or `Json<UserOptions>` with your own struct: keys are read from it in Rust
through serde, and writes return a new value of that type for `update!`.

## PHP → Rust

| eloquent-json-relations | laravel-json-relations | Notes |
|---|---|---|
| `use HasJsonRelationships;` + `$casts = ['options' => 'json']` | a `Json<T>` field; nothing else | |
| `belongsTo(User::class, 'options->user_id')` | `BelongsToJsonKey::new(Post::options, "user_id", User::id)` | |
| `hasMany(Post::class, 'options->user_id')` | `HasManyJsonKey::new(User::id, Post::options, "user_id")` | |
| `hasOne(..., 'options->user_id')` | `HasManyJsonKey` + `.query(&parent)?.first()` | no separate type |
| `belongsToJson(Role::class, 'options->role_ids')` | `BelongsToJson::new(User::options, "role_ids", Role::id)` | |
| `belongsToJson(Role::class, 'options->roles[]->role_id')` | `BelongsToJson::new(User::options, "roles[]->role_id", Role::id)` | |
| `hasManyJson(User::class, 'options->role_ids')` | `HasManyJson::new(Role::id, User::options, "role_ids")` | objects (`roles[]->role_id`) need PostgreSQL or MySQL in `query`/`load`; SQLite can't search them |
| `$role->pivot->active` | `load_pivot(..)` → `Pivoted { model, pivot }` | the object's members other than the key |
| lazy loading `$user->roles` / `$user->roles()` | `get(&user)` / `query(&user)?` | |
| eager loading `with('roles')`, `load('roles')` | `load(&users)` / `load_with(&users, \|q\| ..)` | returns lists; doesn't fill a model field |
| `has('roles')`, `whereHas`, `whereDoesntHave`, `orWhereHas` | `exists()`, `exists_where(c)`, `!`, `\|` | two queries, see below |
| `withCount('roles')` | `load(..)` + `len()` | not ported as SQL |
| `attach`, `detach`, `sync`, `toggle` | same names, return `(new column value, SyncChanges)` | save with `update!` |
| `attach([1 => ['active' => true]])` | `attach_with(&user, [(1, map)])` | merges into an existing object |
| `associate($user)` / `dissociate()` | `associate(&post, &user)` / `dissociate(&post)` | |
| `BelongsToMany` with JSON pivot columns | — | not ported |
| `MorphTo`/`MorphOne`/`MorphMany` with JSON keys | — | not ported |
| `hasManyThroughJson`, `hasOneThroughJson` (eloquent-has-many-deep) | — | not ported; chain `load` calls |
| composite keys | — | not ported |
| referential integrity via generated columns | — | a migration concern; use `laravel-rust`'s schema builder |
| MySQL, MariaDB, PostgreSQL, SQLite, SQL Server | SQLite, PostgreSQL, MySQL/MariaDB | `laravel-rust` has no SQL Server driver |

## Differences from the PHP package

- **Not `#[model]` relations.** See above: `with`, `has`, `with_count`, `load_missing`,
  factories' `has`/`for_`, and serialization of loaded relations don't know these relations.
- **`exists_where` runs a query first.** SQL can't compare a JSON value with a column portably
  (PostgreSQL's `->>` reads text, which doesn't compare with `bigint`), and the framework's
  `json_contains` binds a value, not a column. So `exists_where` reads the keys of the matching
  related rows, and its condition binds them (`IN (..)`, or one `json_contains` per key for
  `BelongsToJson`). The condition is a snapshot, and many matching rows make a long condition.
  `HasManyJson::exists_where` reads the arrays in Rust, so it also handles arrays of objects on
  SQLite; `BelongsToJson::exists_where` searches them in SQL, so objects need PostgreSQL or MySQL.
- **Key matching.** Rust reads keys loosely, like PHP: `"3"` matches the integer key `3`. SQL
  doesn't: SQLite's `json_each` and PostgreSQL's `jsonb` don't equal `"3"` to `3`, so a query that
  searches arrays (`HasManyJson::query`/`load`, `BelongsToJson::exists_where`) only finds keys
  stored with the key's JSON type.
- **Eager loading returns lists** in the parents' order (`Vec<Vec<N>>`, or `Vec<Option<N>>` for
  `BelongsToJsonKey`) instead of filling a relation on each model. `BelongsToJson` lists follow
  the parent's array order and skip repeated keys.
- **Writes don't save.** `attach` and friends return the column's new value and the changes;
  the application saves it with `update!`, so model events and hooks run as usual.
- **`whereDoesntHave` and missing keys.** The negation of `BelongsToJsonKey::exists_where`
  matches parents without a key (null or missing path), as `whereDoesntHave` does.

## Development

```bash
scripts/check
```

It runs `cargo fmt --check`, clippy with `-D warnings` (pedantic), the unit and integration
tests (in-memory SQLite, `tests/`), doctests, and `cargo doc` with `-D warnings`. See
[AGENTS.md](AGENTS.md) for the conventions.

## License

MIT, like the PHP package.
