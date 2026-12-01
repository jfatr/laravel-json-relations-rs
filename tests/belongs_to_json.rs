//! `belongsToJson`: arrays of keys and of objects, loading, filtering, and writing.

mod common;

use common::*;
use laravel::db::Json;
use laravel::model::update;
use laravel_json_relations::JsonRelationError;
use serde_json::json;

#[laravel::test(app = sqlite)]
async fn reads_the_keys_in_order_without_repeats() -> laravel::Result<()> {
    let users = users().await?;
    assert_eq!(User::ROLES.keys(&users[0])?, [1, 2]);
    assert_eq!(User::ROLES.keys(&users[1])?, [2, 3]);
    assert_eq!(User::ROLES.keys(&users[2])?, Vec::<i64>::new());
    // A key stored as a string matches an integer key, as PHP's loose comparison.
    assert_eq!(User::ROLES.keys(&users[3])?, [3]);
    assert_eq!(User::ROLE_OBJECTS.keys(&users[0])?, [1, 3]);
    Ok(())
}

#[laravel::test(app = sqlite)]
async fn queries_and_gets_one_parents_models() -> laravel::Result<()> {
    let users = users().await?;
    let editors = User::ROLES
        .query(&users[1])?
        .order_by(Role::id)
        .get()
        .await?;
    assert_eq!(names(&editors), ["editor", "viewer"]);
    assert_eq!(
        names(&User::ROLES.get(&users[0]).await?),
        ["admin", "editor"]
    );
    assert!(User::ROLES.get(&users[2]).await?.is_empty());
    Ok(())
}

#[laravel::test(app = sqlite)]
async fn loads_every_parent_in_its_arrays_order() -> laravel::Result<()> {
    let users = users().await?;
    let roles = User::ROLES.load(&users).await?;
    let roles: Vec<Vec<&str>> = roles.iter().map(names).collect();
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
    assert!(roles[1].iter().all(|role| role.name == "viewer"));
    Ok(())
}

#[laravel::test(app = sqlite)]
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

#[laravel::test(app = sqlite)]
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

#[laravel::test(app = sqlite)]
async fn attaches_detaches_syncs_and_toggles_keys() -> laravel::Result<()> {
    let mut ann = User::query().find_or_fail(1).await?;

    let (options, changes) = User::ROLES.attach(&ann, [2, 4])?;
    assert_eq!(changes.attached, [4]);
    update!(ann { options }).await?;
    let mut ann = User::query().find_or_fail(1).await?;
    assert_eq!(User::ROLES.keys(&ann)?, [1, 2, 4]);
    // The rest of the column is untouched.
    assert_eq!(User::ROLE_OBJECTS.keys(&ann)?, [1, 3]);

    let (options, changes) = User::ROLES.detach(&ann, [1, 3])?;
    assert_eq!(changes.detached, [1]);
    update!(ann { options }).await?;
    assert_eq!(User::ROLES.keys(&ann)?, [2, 4]);

    let (options, changes) = User::ROLES.sync(&ann, [3, 2])?;
    assert_eq!((changes.attached, changes.detached), (vec![3], vec![4]));
    update!(ann { options }).await?;
    assert_eq!(User::ROLES.keys(&ann)?, [3, 2]);

    let (options, changes) = User::ROLES.toggle(&ann, [2, 1])?;
    assert_eq!((changes.attached, changes.detached), (vec![1], vec![2]));
    update!(ann { options }).await?;
    assert_eq!(User::ROLES.keys(&ann)?, [3, 1]);

    let (options, changes) = User::ROLES.detach_all(&ann)?;
    assert_eq!(changes.detached, [3, 1]);
    update!(ann { options }).await?;
    let ann = User::query().find_or_fail(1).await?;
    assert!(User::ROLES.get(&ann).await?.is_empty());
    Ok(())
}

#[laravel::test(app = sqlite)]
async fn writes_create_a_missing_array() -> laravel::Result<()> {
    let mut cid = User::query().find_or_fail(3).await?;
    let (options, _) = User::ROLE_OBJECTS.attach(&cid, [2])?;
    assert_eq!(options, Some(Json(json!({ "roles": [{ "role_id": 2 }] }))));
    update!(cid { options }).await?;
    let cid = User::query().find_or_fail(3).await?;
    assert_eq!(names(&User::ROLE_OBJECTS.get(&cid).await?), ["editor"]);
    Ok(())
}

#[laravel::test(app = sqlite)]
async fn writes_pivot_values_into_objects() -> laravel::Result<()> {
    let mut ann = User::query().find_or_fail(1).await?;
    let pivot = |value: serde_json::Value| value.as_object().unwrap().clone();
    let (options, changes) = User::ROLE_OBJECTS.attach_with(
        &ann,
        [
            (3, pivot(json!({ "active": true }))),
            (4, pivot(json!({ "active": false }))),
        ],
    )?;
    assert_eq!((changes.attached, changes.updated), (vec![4], vec![3]));
    update!(ann { options }).await?;

    let ann = User::query().find_or_fail(1).await?;
    let roles = User::ROLE_OBJECTS
        .load_pivot(std::slice::from_ref(&ann))
        .await?;
    let pivots: Vec<(&str, bool)> = roles[0]
        .iter()
        .map(|role| {
            (
                role.model.name.as_str(),
                role.pivot["active"].as_bool().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        pivots,
        [("admin", true), ("viewer", true), ("guest", false)]
    );

    // Sync keeps a retained object's pivot values.
    let (options, _) = User::ROLE_OBJECTS.sync(&ann, [4, 2])?;
    let elements = &options.as_ref().unwrap().0["roles"];
    assert_eq!(
        elements,
        &json!([{ "role_id": 4, "active": false }, { "role_id": 2 }])
    );

    // An array of keys has nowhere to put pivot values.
    let error = User::ROLES
        .attach_with(&ann, [(2, pivot(json!({ "active": true })))])
        .unwrap_err();
    assert!(matches!(
        error.downcast_ref::<JsonRelationError>(),
        Some(JsonRelationError::InvalidPath { .. })
    ));
    Ok(())
}

#[laravel::test(app = sqlite)]
async fn reports_malformed_paths_and_json() -> laravel::Result<()> {
    use laravel_json_relations::BelongsToJson;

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
    let error = User::ROLES.keys(&bob).unwrap_err();
    assert_eq!(
        error.downcast_ref::<JsonRelationError>(),
        Some(&JsonRelationError::UnexpectedJson {
            path: "users.options->role_ids".to_owned(),
            expected: "an array",
            found: r#"{"admin":1}"#.to_owned(),
        })
    );

    bob.options = Some(Json(json!({ "role_ids": [true] })));
    let error = User::ROLES.keys(&bob).unwrap_err();
    assert!(matches!(
        error.downcast_ref::<JsonRelationError>(),
        Some(JsonRelationError::InvalidKey { .. })
    ));
    Ok(())
}
