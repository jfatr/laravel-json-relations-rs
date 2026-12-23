#![allow(dead_code, missing_docs)]

use laravel::config::database::ConnectionConfig;
use laravel::db::Json;
use laravel::model::{create, model};
use laravel::str::Ulid;
use laravel::time::Timestamp;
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

/// A tag keyed by a ULID, which laravel-rust 0.4 displays, binds and stores in lowercase.
#[model]
pub struct Tag {
    pub id: Ulid,
    pub name: String,
}

/// `meta->tag_ids` holds tags' keys and `meta->tag_id` one tag's key.
#[model]
pub struct Note {
    pub id: i64,
    pub title: String,
    pub meta: Option<Json<Value>>,
}

/// A user with timestamps, to follow `updated_at` through writes to its JSON.
#[model]
pub struct Member {
    pub id: i64,
    pub options: Json<Value>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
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

impl Note {
    pub const TAGS: BelongsToJson<Note, Options, Tag, Ulid> =
        BelongsToJson::new(Note::meta, "tag_ids", Tag::id);
    pub const TAG: BelongsToJsonKey<Note, Options, Tag, Ulid> =
        BelongsToJsonKey::new(Note::meta, "tag_id", Tag::id);
}

impl Tag {
    pub const NOTES: HasManyJson<Tag, Ulid, Note, Options> =
        HasManyJson::new(Tag::id, Note::meta, "tag_ids");
    pub const PINNED: HasManyJsonKey<Tag, Ulid, Note, Options> =
        HasManyJsonKey::new(Tag::id, Note::meta, "tag_id");
}

db::migrations!(pub fn migrations = "tests/migrations");

/// The application the tests run on, with the seed below: PostgreSQL when `POSTGRES_URL` is set,
/// else MySQL when `MYSQL_URL` is set, else in-memory SQLite. A server run needs the driver's
/// feature. Each test borrows a numbered copy of the URL's database (such as `json_relations_1`)
/// and drops and rebuilds its tables, so the URL must name a throwaway database.
pub fn app() -> Application {
    if let Ok(url) = std::env::var("POSTGRES_URL") {
        on("pgsql", &url)
    } else if let Ok(url) = std::env::var("MYSQL_URL") {
        on("mysql", &url)
    } else {
        on("sqlite", "sqlite::memory:")
    }
}

/// The application on the database at `url`, with a second, empty in-memory SQLite connection
/// named `other` that `tests/connections.rs` fills.
pub fn on(connection: &str, url: &str) -> Application {
    Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_env("DB_CONNECTION", connection)
        .with_env("DATABASE_URL", url)
        .with_config(|config, _| {
            config
                .database
                .add_connection("other", ConnectionConfig::new("sqlite::memory:"));
        })
        .with_migrations(migrations())
        .refresh_database()
        .seed(seed)
        .create()
}

/// Creates the `users`, `roles` and `posts` tables on a connection without the migrations.
pub async fn create_tables(connection: &db::Connection) -> laravel::Result<()> {
    for (name, json) in [("users", "options"), ("roles", ""), ("posts", "meta")] {
        connection
            .schema()
            .create(name, |table| {
                table.id();
                table.string(if name == "posts" { "title" } else { "name" });
                if !json.is_empty() {
                    table.json(json).nullable();
                }
            })
            .await?;
    }
    Ok(())
}

/// The driver of the default connection.
pub fn driver() -> db::Driver {
    db::default_connection().unwrap().driver()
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
///
/// The ids are explicit: on PostgreSQL and MySQL the database outlives each test, and its
/// auto-increment keeps counting, so generated ids would drift from the ids the JSON holds.
async fn seed() -> laravel::Result<()> {
    for (id, name) in (1_i64..).zip(["admin", "editor", "viewer", "guest"]) {
        create!(Role { id, name }).await?;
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
    for (id, (name, options)) in (1_i64..).zip(users) {
        create!(User {
            id,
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
    for (id, (title, meta)) in (1_i64..).zip(posts) {
        create!(Post {
            id,
            title,
            meta: meta.map(Json)
        })
        .await?;
    }
    // MySQL moves its auto-increment past an explicit id; PostgreSQL's sequences need a nudge so
    // the rows a test creates don't reuse the seeded ids.
    let connection = db::default_connection()?;
    if connection.driver() == db::Driver::Postgres {
        connection
            .query(
                "select setval(pg_get_serial_sequence('roles', 'id'), 4), \
                 setval(pg_get_serial_sequence('users', 'id'), 4), \
                 setval(pg_get_serial_sequence('posts', 'id'), 5)",
            )
            .select()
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

pub fn note_titles<'a>(models: impl IntoIterator<Item = &'a Note>) -> Vec<&'a str> {
    models.into_iter().map(|note| note.title.as_str()).collect()
}

pub fn titles<'a>(models: impl IntoIterator<Item = &'a Post>) -> Vec<&'a str> {
    models.into_iter().map(|post| post.title.as_str()).collect()
}

pub async fn users() -> laravel::Result<Vec<User>> {
    User::query().order_by(User::id).get().await
}
