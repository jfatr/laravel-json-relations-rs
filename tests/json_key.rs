//! `belongsTo` and `hasMany` with a foreign key inside a JSON column.

mod common;

use common::*;
use laravel::db::Json;
use laravel::model::update;
use serde_json::json;

async fn posts() -> laravel::Result<Vec<Post>> {
    Post::query().order_by(Post::id).get().await
}

#[laravel::test(app = sqlite)]
async fn a_post_belongs_to_its_author() -> laravel::Result<()> {
    let posts = posts().await?;
    assert_eq!(Post::AUTHOR.key(&posts[0])?, Some(1));
    assert_eq!(Post::AUTHOR.key(&posts[3])?, None);
    assert_eq!(Post::AUTHOR.get(&posts[2]).await?.unwrap().name, "Bob");
    assert!(Post::AUTHOR.get(&posts[3]).await?.is_none());
    assert!(Post::AUTHOR.get(&posts[4]).await?.is_none());
    assert!(Post::AUTHOR.query(&posts[3])?.get().await?.is_empty());

    let authors = Post::AUTHOR.load(&posts).await?;
    let authors: Vec<Option<&str>> = authors
        .iter()
        .map(|author| author.as_ref().map(|user| user.name.as_str()))
        .collect();
    assert_eq!(authors, [Some("Ann"), Some("Ann"), Some("Bob"), None, None]);
    Ok(())
}

#[laravel::test(app = sqlite)]
async fn filters_posts_by_their_author() -> laravel::Result<()> {
    let authored = Post::query()
        .filter(Post::AUTHOR.exists().await?)
        .order_by(Post::id)
        .get()
        .await?;
    assert_eq!(titles(&authored), ["Rust", "PHP", "Go"]);

    let by_bob = Post::AUTHOR.exists_where(User::name.eq("Bob")).await?;
    assert_eq!(titles(&Post::query().filter(by_bob).get().await?), ["Go"]);

    let not_by_ann = !Post::AUTHOR.exists_where(User::name.eq("Ann")).await?;
    let not_by_ann = Post::query()
        .filter(not_by_ann)
        .order_by(Post::id)
        .get()
        .await?;
    assert_eq!(titles(&not_by_ann), ["Go", "Orphan", "Ghost"]);
    Ok(())
}

#[laravel::test(app = sqlite)]
async fn associates_and_dissociates_the_author() -> laravel::Result<()> {
    let mut orphan = Post::query().find_or_fail(4).await?;
    let bob = User::query().find_or_fail(2).await?;
    let meta = Post::AUTHOR.associate(&orphan, &bob)?;
    assert_eq!(meta, Some(Json(json!({ "author_id": 2 }))));
    update!(orphan { meta }).await?;
    let orphan = Post::query().find_or_fail(4).await?;
    assert_eq!(Post::AUTHOR.get(&orphan).await?.unwrap().name, "Bob");

    let mut draft = Post::query().find_or_fail(2).await?;
    let meta = Post::AUTHOR.dissociate(&draft)?;
    assert_eq!(
        meta,
        Some(Json(json!({ "author_id": null, "draft": true })))
    );
    update!(draft { meta }).await?;
    let draft = Post::query().find_or_fail(2).await?;
    assert!(Post::AUTHOR.get(&draft).await?.is_none());
    Ok(())
}

#[laravel::test(app = sqlite)]
async fn a_user_has_many_posts() -> laravel::Result<()> {
    let users = users().await?;
    let posts = User::POSTS
        .query(&users[0])?
        .order_by(Post::id)
        .get()
        .await?;
    assert_eq!(titles(&posts), ["Rust", "PHP"]);
    assert!(User::POSTS.get(&users[2]).await?.is_empty());

    let posts = User::POSTS
        .load_with(&users, |query| query.order_by(Post::id))
        .await?;
    let posts: Vec<Vec<&str>> = posts.iter().map(titles).collect();
    assert_eq!(posts, [vec!["Rust", "PHP"], vec!["Go"], vec![], vec![]]);
    Ok(())
}

#[laravel::test(app = sqlite)]
async fn filters_users_by_their_posts() -> laravel::Result<()> {
    let authors = User::query()
        .filter(User::POSTS.exists().await?)
        .order_by(User::id)
        .get()
        .await?;
    assert_eq!(user_names(&authors), ["Ann", "Bob"]);

    let drafters = User::POSTS.exists_where(Post::title.eq("PHP")).await?;
    assert_eq!(
        user_names(&User::query().filter(drafters).get().await?),
        ["Ann"]
    );

    let silent = !User::POSTS.exists().await?;
    let silent = User::query()
        .filter(silent)
        .order_by(User::id)
        .get()
        .await?;
    assert_eq!(user_names(&silent), ["Cid", "Dee"]);
    Ok(())
}
