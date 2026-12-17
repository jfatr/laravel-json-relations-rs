//! Loading futures stay `Send` when `clauses` is `Send` but not `Sync`, so they can run in a
//! spawned task.

mod common;

use std::cell::Cell;
use std::future::Future;

use common::*;
use laravel::db::Builder;
use laravel::model::Model;

fn assert_send<F: Future + Send>(future: F) -> F {
    future
}

/// A closure that counts its calls in a `Cell`: `Send`, not `Sync`.
fn counting<M: Model>() -> impl Fn(Builder<M>) -> Builder<M> + Send {
    let calls = Cell::new(0);
    move |query| {
        calls.set(calls.get() + 1);
        query
    }
}

#[laravel::test(app = app)]
async fn load_with_futures_are_send_for_closures_that_are_not_sync() -> laravel::Result<()> {
    let users = users().await?;
    let posts: Vec<Post> = Vec::new();
    let roles: Vec<Role> = Vec::new();
    assert_send(User::ROLES.load_with(&users, counting())).await?;
    assert_send(User::ROLES.load_pivot_with(&users, counting())).await?;
    assert_send(Role::USERS.load_with(&roles, counting())).await?;
    assert_send(User::POSTS.load_with(&users, counting())).await?;
    assert_send(Post::AUTHOR.load_with(&posts, counting())).await?;
    Ok(())
}
