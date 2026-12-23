//! What this crate leaves to laravel-rust and serde, as the README shows it: one parent's related
//! query, and writes to the JSON column.

mod common;

use common::*;
use laravel::db::{Json, col};
use laravel::model::{create, update};
use laravel::time::Timestamp;
use serde_json::json;

fn role_ids(user: &User) -> Vec<i64> {
    let ids = user
        .options
        .as_ref()
        .map(|options| options.0["role_ids"].clone());
    serde_json::from_value(ids.unwrap_or_default()).unwrap_or_default()
}

#[laravel::test(app = app)]
async fn one_parents_related_rows_are_one_query() -> laravel::Result<()> {
    let ann = User::query().find_or_fail(1).await?;
    // $ann->roles
    let roles = Role::query()
        .filter(Role::id.is_in(role_ids(&ann)))
        .order_by(Role::id)
        .get()
        .await?;
    assert_eq!(names(&roles), ["admin", "editor"]);

    // $editor->users (hasManyJson)
    let users = User::query()
        .filter(col("users.options->role_ids").json_contains(2))
        .order_by(User::id)
        .get()
        .await?;
    assert_eq!(user_names(&users), ["Ann", "Bob"]);

    // $ann->posts (hasMany with a JSON key)
    let posts = Post::query()
        .filter(col("posts.meta->author_id").eq(ann.id))
        .order_by(Post::id)
        .get()
        .await?;
    assert_eq!(titles(&posts), ["Rust", "PHP"]);

    // $post->author (belongsTo with a JSON key)
    let post = Post::query().find_or_fail(3).await?;
    let author_id = post
        .meta
        .as_ref()
        .and_then(|meta| meta.0["author_id"].as_i64());
    let author = User::query().find_or_fail(author_id.unwrap()).await?;
    assert_eq!(author.name, "Bob");
    Ok(())
}

#[laravel::test(app = app)]
async fn writes_are_serde_edits_saved_with_update() -> laravel::Result<()> {
    let mut ann = User::query().find_or_fail(1).await?;
    // $ann->roles()->sync([3, 4]); $ann->save();
    let mut options = ann.options.clone().unwrap_or(Json(json!({})));
    options.0["role_ids"] = json!([3, 4]);
    let options = Some(options);
    update!(ann { options }).await?;
    let ann = User::query().find_or_fail(1).await?;
    assert_eq!(role_ids(&ann), [3, 4]);
    assert_eq!(
        names(&User::ROLES.load(&[ann]).await?[0]),
        ["viewer", "guest"]
    );

    // $post->author()->associate($bob); $post->save();
    let mut orphan = Post::query().find_or_fail(4).await?;
    let meta = Some(Json(json!({ "author_id": 2 })));
    update!(orphan { meta }).await?;
    let orphan = Post::query().find_or_fail(4).await?;
    assert_eq!(
        Post::AUTHOR.load(&[orphan]).await?[0]
            .as_ref()
            .unwrap()
            .name,
        "Bob"
    );
    Ok(())
}

/// `attach`, `sync` and `detach` are `update!`s of the JSON column, so an `updated_at` given with
/// them is kept, also when it's the one the model already holds (since laravel-rust 0.5). Without
/// one, the write moves it.
#[laravel::test(app = app)]
async fn writes_keep_an_explicit_updated_at() -> laravel::Result<()> {
    let imported: Timestamp = "2020-01-02T03:04:05Z".parse().unwrap();
    let later: Timestamp = "2021-01-02T03:04:05Z".parse().unwrap();
    let mut member = create!(Member {
        options: Json(json!({ "role_ids": [1] })),
        created_at: imported,
        updated_at: imported,
    })
    .await?;
    let stored = async |id| {
        let member = Member::query().find_or_fail(id).await?;
        Ok::<_, laravel::Error>((member.options.0["role_ids"].clone(), member.updated_at))
    };

    // attach(2), with the `updated_at` that the model holds.
    let options = Json(json!({ "role_ids": [1, 2] }));
    update!(member {
        options,
        updated_at: imported
    })
    .await?;
    assert_eq!(member.updated_at, imported);
    assert_eq!(stored(member.id).await?, (json!([1, 2]), imported));

    // sync([3, 4]), with another one.
    let options = Json(json!({ "role_ids": [3, 4] }));
    update!(member {
        options,
        updated_at: later
    })
    .await?;
    assert_eq!(stored(member.id).await?, (json!([3, 4]), later));

    // detach(3), with the held one again.
    let options = Json(json!({ "role_ids": [4] }));
    update!(member {
        options,
        updated_at: later
    })
    .await?;
    assert_eq!(stored(member.id).await?, (json!([4]), later));

    let options = Json(json!({ "role_ids": [] }));
    update!(member { options }).await?;
    let (role_ids, updated_at) = stored(member.id).await?;
    assert_eq!(role_ids, json!([]));
    assert_eq!(updated_at, member.updated_at);
    assert!(updated_at > later);
    Ok(())
}
