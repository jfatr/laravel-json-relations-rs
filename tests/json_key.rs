//! `belongsTo` and `hasMany` with a foreign key inside a JSON column: loading and filtering.

mod common;

use common::*;

async fn posts() -> laravel::Result<Vec<Post>> {
    Post::query().order_by(Post::id).get().await
}

#[laravel::test(app = sqlite)]
async fn loads_each_posts_author() -> laravel::Result<()> {
    let posts = posts().await?;
    let authors = Post::AUTHOR.load(&posts).await?;
    let authors: Vec<Option<&str>> = authors
        .iter()
        .map(|author| author.as_ref().map(|user| user.name.as_str()))
        .collect();
    // Orphan has no meta, and Ghost's author 99 doesn't exist.
    assert_eq!(authors, [Some("Ann"), Some("Ann"), Some("Bob"), None, None]);

    let authors = Post::AUTHOR
        .load_with(&posts, |query| query.filter(User::name.ne("Ann")))
        .await?;
    assert!(authors[0].is_none() && authors[2].is_some());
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

    // A post without a key is among those without the author, as with `whereDoesntHave`.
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
async fn loads_each_users_posts() -> laravel::Result<()> {
    let users = users().await?;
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
