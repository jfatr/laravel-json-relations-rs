//! `hasManyJson`: loading and filtering by the rows whose JSON array holds the parent's key.

mod common;

use std::sync::{Arc, Mutex};

use common::*;

async fn roles() -> laravel::Result<Vec<Role>> {
    Role::query().order_by(Role::id).get().await
}

#[laravel::test(app = app)]
async fn loads_every_parent() -> laravel::Result<()> {
    let roles = roles().await?;
    let users = Role::USERS
        .load_with(&roles, |query| query.order_by(User::id))
        .await?;
    let users: Vec<Vec<&str>> = users.iter().map(user_names).collect();
    // Bob's repeated key loads him once.
    assert_eq!(
        users,
        [vec!["Ann"], vec!["Ann", "Bob"], vec!["Bob"], vec![]]
    );

    // The same parent twice gets the same list twice.
    let twice = [roles[0].clone(), roles[0].clone()];
    let users = Role::USERS.load(&twice).await?;
    assert_eq!(users.iter().map(Vec::len).collect::<Vec<_>>(), [1, 1]);
    Ok(())
}

#[laravel::test(app = app)]
async fn filters_parents_by_their_related_rows() -> laravel::Result<()> {
    let used = Role::query()
        .filter(Role::USERS.exists().await?)
        .order_by(Role::id)
        .get()
        .await?;
    // Dee's "3" is read loosely in Rust, so it counts here, unlike in SQLite's `json_each`.
    assert_eq!(names(&used), ["admin", "editor", "viewer"]);

    let bobs = Role::USERS.exists_where(User::name.eq("Bob")).await?;
    let bobs = Role::query().filter(bobs).order_by(Role::id).get().await?;
    assert_eq!(names(&bobs), ["editor", "viewer"]);

    let unused = !Role::USERS.exists().await?;
    assert_eq!(names(&Role::query().filter(unused).get().await?), ["guest"]);
    Ok(())
}

#[laravel::test(app = app)]
async fn arrays_of_objects() -> laravel::Result<()> {
    let roles = roles().await?;
    // Loading searches the arrays with `json_contains`, which needs PostgreSQL, MySQL, or MariaDB
    // for objects.
    let loaded = Role::USER_OBJECTS.load(&roles).await;
    if driver() == laravel::db::Driver::Sqlite {
        let error = loaded.unwrap_err();
        assert!(error.to_string().contains("json_contains"), "{error}");
    } else {
        let loaded = loaded?;
        let users: Vec<Vec<&str>> = loaded.iter().map(user_names).collect();
        assert_eq!(users, [vec!["Ann"], vec![], vec!["Ann"], vec![]]);
    }

    // `exists_where` reads the arrays in Rust, so it works with objects everywhere.
    let used = Role::query()
        .filter(Role::USER_OBJECTS.exists().await?)
        .order_by(Role::id)
        .get()
        .await?;
    assert_eq!(names(&used), ["admin", "viewer"]);
    Ok(())
}

#[laravel::test(app = app)]
async fn many_parents_share_users_across_batches() -> laravel::Result<()> {
    let roles = roles().await?;
    let role = |id| {
        let mut role = roles[3].clone();
        role.id = id;
        role
    };
    // The number of queries on `users`, to check how many keys each batch binds.
    let queries = Arc::new(Mutex::new(0));
    laravel::db::listen({
        let queries = Arc::clone(&queries);
        move |query| {
            if query.sql.contains("users") {
                *queries.lock().unwrap() += 1;
            }
        }
    });
    let ran = || std::mem::take(&mut *queries.lock().unwrap());

    // 500 distinct keys, one of them twice, fit one query: keys are deduplicated before batching.
    let mut parents = vec![roles[0].clone()];
    parents.extend((5..=503).map(role));
    parents.push(roles[0].clone());
    Role::USERS.load(&parents).await?;
    assert_eq!(ran(), 1);
    // 501 distinct keys take two.
    parents.push(role(504));
    Role::USERS.load(&parents).await?;
    assert_eq!(ran(), 2);

    let mut parents = vec![roles[0].clone()];
    parents.extend((5..=1004).map(role));
    parents.push(roles[1].clone());
    let users = Role::USERS
        .load_with(&parents, |query| query.order_by(User::id))
        .await?;
    // 1002 distinct keys: two batches of 500 and one of 2.
    assert_eq!(ran(), 3);
    assert_eq!(user_names(&users[0]), ["Ann"]);
    assert!(users[1..=1000].iter().all(Vec::is_empty));
    assert_eq!(user_names(&users[1001]), ["Ann", "Bob"]);
    Ok(())
}
