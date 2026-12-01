//! `hasManyJson`: the rows whose JSON array holds the parent's key.

mod common;

use common::*;
use laravel_json_relations::JsonRelationError;

async fn roles() -> laravel::Result<Vec<Role>> {
    Role::query().order_by(Role::id).get().await
}

#[laravel::test(app = sqlite)]
async fn queries_one_parents_models() -> laravel::Result<()> {
    let roles = roles().await?;
    let editors = Role::USERS
        .query(&roles[1])?
        .order_by(User::id)
        .get()
        .await?;
    assert_eq!(user_names(&editors), ["Ann", "Bob"]);
    // Bob's repeated key returns him once.
    let viewers = Role::USERS.get(&roles[2]).await?;
    assert_eq!(user_names(&viewers), ["Bob"]);
    assert!(Role::USERS.get(&roles[3]).await?.is_empty());
    Ok(())
}

#[laravel::test(app = sqlite)]
async fn loads_every_parent() -> laravel::Result<()> {
    let roles = roles().await?;
    let users = Role::USERS
        .load_with(&roles, |query| query.order_by(User::id))
        .await?;
    let users: Vec<Vec<&str>> = users.iter().map(user_names).collect();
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

#[laravel::test(app = sqlite)]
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

#[laravel::test(app = sqlite)]
async fn sqlite_cant_search_arrays_of_objects() -> laravel::Result<()> {
    let roles = roles().await?;
    // `json_contains` with an object needs PostgreSQL, MySQL, or MariaDB.
    let error = Role::USER_OBJECTS.get(&roles[0]).await.unwrap_err();
    assert!(error.to_string().contains("json_contains"), "{error}");
    assert!(error.downcast_ref::<JsonRelationError>().is_none());

    // `exists_where` reads the arrays in Rust, so it works with objects everywhere.
    let used = Role::query()
        .filter(Role::USER_OBJECTS.exists().await?)
        .order_by(Role::id)
        .get()
        .await?;
    assert_eq!(names(&used), ["admin", "viewer"]);
    Ok(())
}
