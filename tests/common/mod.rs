#![allow(dead_code, missing_docs)]

use laravel::db::Json;
use laravel::model::{create, model};
use laravel::{Application, db};
use laravel_json_relations::{BelongsToJson, BelongsToJsonKey, HasManyJson, HasManyJsonKey};
use serde_json::{Value, json};

/// `options` holds `role_ids` (an array of keys) and `roles` (an array of objects with pivot
/// values), as the PHP package's README.
#[model]
pub struct User {
    pub id: i64,
    pub name: String,
    pub options: Option<Json<Value>>,
}

#[model]
pub struct Role {
    pub id: i64,
    pub name: String,
}

/// `meta->author_id` refers to a user.
#[model]
pub struct Post {
    pub id: i64,
    pub title: String,
    pub meta: Option<Json<Value>>,
}

type Options = Option<Json<Value>>;

impl User {
    /// `$this->belongsToJson(Role::class, 'options->role_ids')`
    pub const ROLES: BelongsToJson<User, Options, Role, i64> =
        BelongsToJson::new(User::options, "role_ids", Role::id);
    /// `$this->belongsToJson(Role::class, 'options->roles[]->role_id')`
    pub const ROLE_OBJECTS: BelongsToJson<User, Options, Role, i64> =
        BelongsToJson::new(User::options, "roles[]->role_id", Role::id);
    /// `$this->hasMany(Post::class, 'meta->author_id')`
    pub const POSTS: HasManyJsonKey<User, i64, Post, Options> =
        HasManyJsonKey::new(User::id, Post::meta, "author_id");
}

impl Role {
    /// `$this->hasManyJson(User::class, 'options->role_ids')`
    pub const USERS: HasManyJson<Role, i64, User, Options> =
        HasManyJson::new(Role::id, User::options, "role_ids");
    /// `$this->hasManyJson(User::class, 'options->roles[]->role_id')`
    pub const USER_OBJECTS: HasManyJson<Role, i64, User, Options> =
        HasManyJson::new(Role::id, User::options, "roles[]->role_id");
}

impl Post {
    /// `$this->belongsTo(User::class, 'meta->author_id')`
    pub const AUTHOR: BelongsToJsonKey<Post, Options, User, i64> =
        BelongsToJsonKey::new(Post::meta, "author_id", User::id);
}

pub fn migrations() -> db::Migrations {
    db::migrations!("tests/migrations")
}

/// An application on an in-memory SQLite database with the seed below.
pub fn sqlite() -> Application {
    Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_env("DB_CONNECTION", "sqlite")
        .with_env("DATABASE_URL", "sqlite::memory:")
        .with_migrations(migrations())
        .refresh_database()
        .seed(seed)
        .create()
}

/// Roles: 1 admin, 2 editor, 3 viewer, 4 guest.
///
/// | User  | `role_ids`               | `roles` (objects)                        |
/// |-------|--------------------------|------------------------------------------|
/// | 1 Ann | `[1, 2]`                 | `role_id` 1 active, 3 inactive           |
/// | 2 Bob | `[2, 3, 2]` (a repeat)   | `[]`                                     |
/// | 3 Cid | `options` is null        |                                          |
/// | 4 Dee | `["3"]` (a string key)   | missing                                  |
///
/// Posts: 1 Rust and 2 PHP by Ann, 3 Go by Bob, 4 Orphan without `meta`, 5 Ghost by a missing
/// user 99.
async fn seed() -> laravel::Result<()> {
    for name in ["admin", "editor", "viewer", "guest"] {
        create!(Role { name }).await?;
    }
    let users: [(&str, Option<Value>); 4] = [
        (
            "Ann",
            Some(json!({
                "role_ids": [1, 2],
                "roles": [{ "role_id": 1, "active": true }, { "role_id": 3, "active": false }],
            })),
        ),
        ("Bob", Some(json!({ "role_ids": [2, 3, 2], "roles": [] }))),
        ("Cid", None),
        ("Dee", Some(json!({ "role_ids": ["3"] }))),
    ];
    for (name, options) in users {
        create!(User {
            name,
            options: options.map(Json)
        })
        .await?;
    }
    let posts: [(&str, Option<Value>); 5] = [
        ("Rust", Some(json!({ "author_id": 1 }))),
        ("PHP", Some(json!({ "author_id": 1, "draft": true }))),
        ("Go", Some(json!({ "author_id": 2 }))),
        ("Orphan", None),
        ("Ghost", Some(json!({ "author_id": 99 }))),
    ];
    for (title, meta) in posts {
        create!(Post {
            title,
            meta: meta.map(Json)
        })
        .await?;
    }
    Ok(())
}

pub fn names<'a>(models: impl IntoIterator<Item = &'a Role>) -> Vec<&'a str> {
    models.into_iter().map(|role| role.name.as_str()).collect()
}

pub fn user_names<'a>(models: impl IntoIterator<Item = &'a User>) -> Vec<&'a str> {
    models.into_iter().map(|user| user.name.as_str()).collect()
}

pub fn titles<'a>(models: impl IntoIterator<Item = &'a Post>) -> Vec<&'a str> {
    models.into_iter().map(|post| post.title.as_str()).collect()
}

pub async fn users() -> laravel::Result<Vec<User>> {
    User::query().order_by(User::id).get().await
}
