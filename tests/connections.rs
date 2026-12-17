//! Loading follows the connection each parent was read from, as laravel-rust's own `load` does
//! since 0.4: a list can mix models of several connections that share keys.

mod common;

use common::*;
use laravel::db::{self, Json};
use laravel::model::create;
use serde_json::json;

/// Fills the `other` connection, an in-memory SQLite database, with rows whose keys are the
/// default connection's but whose names aren't: role 2 `staff`, user 1 Zed with `role_ids` `[2]`,
/// and post 1 Elixir by Zed.
async fn seed_other() -> laravel::Result<()> {
    db::using_connection("other", async {
        let connection = db::default_connection()?;
        connection
            .schema()
            .create("users", |table| {
                table.id();
                table.string("name");
                table.json("options").nullable();
            })
            .await?;
        connection
            .schema()
            .create("roles", |table| {
                table.id();
                table.string("name");
            })
            .await?;
        connection
            .schema()
            .create("posts", |table| {
                table.id();
                table.string("title");
                table.json("meta").nullable();
            })
            .await?;
        create!(Role {
            id: 2,
            name: "staff"
        })
        .await?;
        create!(User {
            id: 1,
            name: "Zed",
            options: Some(Json(json!({ "role_ids": [2] })))
        })
        .await?;
        create!(Post {
            id: 1,
            title: "Elixir",
            meta: Some(Json(json!({ "author_id": 1 })))
        })
        .await?;
        Ok(())
    })
    .await
}

#[laravel::test(app = app)]
async fn loads_each_parent_from_its_own_connection() -> laravel::Result<()> {
    seed_other().await?;
    let ann = User::query().find_or_fail(1).await?;
    let zed = User::query().connection("other").find_or_fail(1).await?;
    let users = [zed.clone(), ann.clone()];

    let roles = User::ROLES.load(&users).await?;
    assert_eq!(names(&roles[0]), ["staff"]);
    assert_eq!(names(&roles[1]), ["admin", "editor"]);

    let posts = User::POSTS.load(&users).await?;
    assert_eq!(titles(&posts[0]), ["Elixir"]);
    assert_eq!(titles(&posts[1]), ["Rust", "PHP"]);

    let editor = Role::query().find_or_fail(2).await?;
    let staff = Role::query().connection("other").find_or_fail(2).await?;
    let members = Role::USERS.load(&[editor, staff]).await?;
    assert_eq!(user_names(&members[0]), ["Ann", "Bob"]);
    assert_eq!(user_names(&members[1]), ["Zed"]);

    let rust = Post::query().find_or_fail(1).await?;
    let elixir = Post::query().connection("other").find_or_fail(1).await?;
    let authors = Post::AUTHOR.load(&[elixir, rust]).await?;
    assert_eq!(
        authors[0].as_ref().map(|user| user.name.as_str()),
        Some("Zed")
    );
    assert_eq!(
        authors[1].as_ref().map(|user| user.name.as_str()),
        Some("Ann")
    );

    // The clauses run on each group's connection, after it's chosen.
    let roles = User::ROLES
        .load_with(&users, |query| query.filter(Role::name.ne("staff")))
        .await?;
    assert!(roles[0].is_empty());
    assert_eq!(names(&roles[1]), ["admin", "editor"]);

    // `exists_where` reads the related keys on the default connection, unless it's scoped.
    let staff =
        db::using_connection("other", User::ROLES.exists_where(Role::name.eq("staff"))).await?;
    let found = User::query()
        .connection("other")
        .filter(staff)
        .get()
        .await?;
    assert_eq!(user_names(&found), ["Zed"]);
    let staff = User::ROLES.exists_where(Role::name.eq("staff")).await?;
    assert!(
        User::query()
            .connection("other")
            .filter(staff)
            .get()
            .await?
            .is_empty()
    );
    Ok(())
}
