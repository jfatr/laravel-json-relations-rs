//! `belongsToJson`: loading arrays of keys and of objects, and filtering by them.

mod common;

use common::*;
use laravel::db::Json;
use laravel_json_relations::{BelongsToJson, JsonRelationError};
use serde_json::json;

#[laravel::test(app = app)]
async fn loads_every_parent_in_its_arrays_order() -> laravel::Result<()> {
    let users = users().await?;
    let roles = User::ROLES.load(&users).await?;
    let roles: Vec<Vec<&str>> = roles.iter().map(names).collect();
    // Bob's repeated key loads once; Dee's "3" matches the integer key, as PHP's loose comparison.
    assert_eq!(
        roles,
        [
            vec!["admin", "editor"],
            vec!["editor", "viewer"],
            vec![],
            vec!["viewer"]
        ]
    );

    let roles = User::ROLES
        .load_with(&users, |query| query.filter(Role::name.ne("editor")))
        .await?;
    assert_eq!(names(&roles[0]), ["admin"]);
    assert_eq!(names(&roles[1]), ["viewer"]);
    Ok(())
}

#[laravel::test(app = app)]
async fn loads_objects_with_their_pivot_values() -> laravel::Result<()> {
    let users = users().await?;
    let roles = User::ROLE_OBJECTS.load_pivot(&users).await?;
    assert_eq!(roles[0].len(), 2);
    assert_eq!(roles[0][0].model.name, "admin");
    assert_eq!(
        roles[0][0].pivot,
        *json!({ "active": true }).as_object().unwrap()
    );
    assert_eq!(roles[0][1].model.name, "viewer");
    assert_eq!(roles[0][1].pivot["active"], json!(false));
    assert!(roles[1].is_empty() && roles[2].is_empty() && roles[3].is_empty());

    // An array of keys has no pivot values.
    let plain = User::ROLES.load_pivot(&users[..1]).await?;
    assert!(plain[0].iter().all(|role| role.pivot.is_empty()));
    Ok(())
}

#[laravel::test(app = app)]
async fn filters_parents_by_their_related_rows() -> laravel::Result<()> {
    let with_roles = User::query()
        .filter(User::ROLES.exists().await?)
        .order_by(User::id)
        .get()
        .await?;
    // Dee's "3" is a string, which SQLite's JSON functions don't equal to the integer 3.
    assert_eq!(user_names(&with_roles), ["Ann", "Bob"]);

    let viewers = User::ROLES.exists_where(Role::name.eq("viewer")).await?;
    let viewers = User::query().filter(viewers).get().await?;
    assert_eq!(user_names(&viewers), ["Bob"]);

    let not_admins = !User::ROLES.exists_where(Role::name.eq("admin")).await?;
    let not_admins = User::query()
        .filter(not_admins)
        .order_by(User::id)
        .get()
        .await?;
    assert_eq!(user_names(&not_admins), ["Bob", "Cid", "Dee"]);

    // No related row matches: no parent does.
    let nobody = User::ROLES.exists_where(Role::name.eq("root")).await?;
    assert!(User::query().filter(nobody).get().await?.is_empty());
    Ok(())
}

#[laravel::test(app = app)]
async fn reports_malformed_paths_and_json() -> laravel::Result<()> {
    let users = users().await?;
    let broken: BelongsToJson<User, _, Role, i64> =
        BelongsToJson::new(User::options, "roles[]", Role::id);
    let error = broken.load(&users).await.unwrap_err();
    assert!(matches!(
        error.downcast_ref::<JsonRelationError>(),
        Some(JsonRelationError::InvalidPath { .. })
    ));

    let mut bob = users[1].clone();
    bob.options = Some(Json(json!({ "role_ids": { "admin": 1 } })));
    let error = User::ROLES.load(&[bob.clone()]).await.unwrap_err();
    assert_eq!(
        error.downcast_ref::<JsonRelationError>(),
        Some(&JsonRelationError::UnexpectedJson {
            path: "users.options->role_ids".to_owned(),
            expected: "an array",
            found: r#"{"admin":1}"#.to_owned(),
        })
    );

    bob.options = Some(Json(json!({ "role_ids": [true] })));
    let error = User::ROLES.load(&[bob]).await.unwrap_err();
    assert!(matches!(
        error.downcast_ref::<JsonRelationError>(),
        Some(JsonRelationError::InvalidKey { .. })
    ));
    Ok(())
}

#[laravel::test(app = app)]
async fn filters_parents_by_objects_in_their_arrays() -> laravel::Result<()> {
    // Filtering searches the arrays with `json_contains`, which needs PostgreSQL, MySQL, or
    // MariaDB for objects.
    let with_roles = User::query()
        .filter(User::ROLE_OBJECTS.exists().await?)
        .order_by(User::id)
        .get()
        .await;
    if driver() == laravel::db::Driver::Sqlite {
        let error = with_roles.unwrap_err();
        assert!(error.to_string().contains("json_contains"), "{error}");
        return Ok(());
    }
    let with_roles = with_roles?;
    assert_eq!(user_names(&with_roles), ["Ann"]);

    let viewers = User::ROLE_OBJECTS
        .exists_where(Role::name.eq("viewer"))
        .await?;
    let viewers = User::query().filter(viewers).get().await?;
    assert_eq!(user_names(&viewers), ["Ann"]);

    // Ann holds role 2 only in `role_ids`, not among her role objects.
    let editors = User::ROLE_OBJECTS
        .exists_where(Role::name.eq("editor"))
        .await?;
    assert!(User::query().filter(editors).get().await?.is_empty());
    Ok(())
}
