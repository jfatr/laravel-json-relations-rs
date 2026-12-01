//! What this crate leaves to laravel-rust and serde, as the README shows it: one parent's related
//! query, and writes to the JSON column.

mod common;

use common::*;
use laravel::db::{Json, col};
use laravel::model::update;
use serde_json::json;

fn role_ids(user: &User) -> Vec<i64> {
    let ids = user
        .options
        .as_ref()
        .map(|options| options.0["role_ids"].clone());
    serde_json::from_value(ids.unwrap_or_default()).unwrap_or_default()
}

#[laravel::test(app = sqlite)]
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

#[laravel::test(app = sqlite)]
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
