//! laravel-rust 0.5 repeats a query once when its connection drops. These tests drop it at the
//! worst moment, when the server has run the statement and its reply is lost, in each query of
//! this crate and in the `update!` that replaces PHP's `attach`.
//!
//! They run on the server of `POSTGRES_URL` or `MYSQL_URL`, because SQLite has no connection to
//! lose, in a database of their own (`json_relations_lost_reads`, ...) that they drop and rebuild.
//! The application doesn't use `refresh_database`, which runs each test in a transaction, where
//! the framework repeats nothing.

mod common;

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use common::{Post, Role, User, create_tables, names, titles, user_names};
use laravel::Application;
use laravel::config::database::ConnectionConfig;
use laravel::db::{self, AssertSqlSafe, Condition, Json};
use laravel::model::{create, update};
use serde_json::json;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

fn app() -> Application {
    Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_env("DB_CONNECTION", "sqlite")
        .with_env("DATABASE_URL", "sqlite::memory:")
        .create()
}

/// A proxy in front of the database server that can lose a reply.
#[derive(Clone, Default)]
struct Proxy(Arc<Mutex<Fault>>);

#[derive(Default)]
struct Fault {
    /// Part of the statement whose reply is lost, until it's prepared.
    statement: Option<&'static str>,
    lost: usize,
}

impl Proxy {
    fn fault(&self) -> MutexGuard<'_, Fault> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Loses the reply to the next execution of a statement that contains `statement`.
    fn lose_reply_to(&self, statement: &'static str) -> laravel::Result<()> {
        // A new connection has no prepared statements, so the statement's text goes by again.
        db::connection("proxied")?.disconnect();
        *self.fault() = Fault {
            statement: Some(statement),
            lost: 0,
        };
        Ok(())
    }

    /// Whether `sent` prepares the statement to fail. That disarms the fault, so the statement's
    /// second run, on a new connection, goes through.
    fn prepares(&self, sent: &[u8]) -> bool {
        let mut fault = self.fault();
        let found = fault.statement.is_some_and(|statement| {
            sent.windows(statement.len())
                .any(|window| window == statement.as_bytes())
        });
        if found {
            fault.statement = None;
        }
        found
    }

    async fn serve(self, mut client: TcpStream, server: String) -> std::io::Result<()> {
        let mut server = TcpStream::connect(server).await?;
        let (mut from_client, mut from_server) = (vec![0; 65536], vec![0; 65536]);
        // Both drivers prepare a statement in one round trip and execute it in the next.
        let mut prepared = false;
        loop {
            tokio::select! {
                read = client.read(&mut from_client) => {
                    let sent = &from_client[..read?];
                    if sent.is_empty() {
                        return Ok(());
                    }
                    server.write_all(sent).await?;
                    if prepared {
                        // The server replies once it has run the statement.
                        if server.read(&mut from_server).await? > 0 {
                            self.fault().lost += 1;
                        }
                        return Ok(());
                    }
                    prepared = self.prepares(sent);
                }
                read = server.read(&mut from_server) => {
                    let replied = &from_server[..read?];
                    if replied.is_empty() {
                        return Ok(());
                    }
                    client.write_all(replied).await?;
                }
            }
        }
    }
}

/// A database URL's parts: everything before the server, the server with its port, and the
/// database's name.
fn parts(url: &str) -> (&str, String, &str) {
    let start = url.find("://").expect("a URL") + 3;
    let end = url[start..].find('/').map_or(url.len(), |at| start + at);
    let host = url[start..end]
        .rfind('@')
        .map_or(start, |at| start + at + 1);
    let mut server = url[host..end].to_owned();
    if !server.contains(':') {
        server.push_str(if url.starts_with("postgres") {
            ":5432"
        } else {
            ":3306"
        });
    }
    let name = url[end..].split('?').next().unwrap_or_default();
    (&url[..host], server, name.trim_start_matches('/'))
}

/// The `proxied` connection, whose replies the proxy can lose, to a new database with roles
/// 1 admin and 2 editor, user 1 Ann with both, and her post 1 Rust. `None` without a server.
async fn proxied(suffix: &str) -> laravel::Result<Option<Proxy>> {
    let Ok(url) = std::env::var("POSTGRES_URL").or_else(|_| std::env::var("MYSQL_URL")) else {
        return Ok(None);
    };
    let (start, server, name) = parts(&url);
    let name = format!("{name}_{suffix}");
    // Without TLS, which would hide the statements from the proxy.
    let (existing, plain) = if url.starts_with("postgres") {
        ("postgres", "sslmode=disable")
    } else {
        ("information_schema", "ssl-mode=disabled")
    };
    db::manager().add_connection(
        "server",
        ConnectionConfig::new(format!("{start}{server}/{existing}?{plain}")),
    );
    for sql in [
        format!("drop database if exists {name}"),
        format!("create database {name}"),
    ] {
        db::connection("server")?
            .query(AssertSqlSafe(sql))
            .unprepared()
            .await?;
    }

    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let port = listener.local_addr()?.port();
    let proxy = Proxy::default();
    let serving = proxy.clone();
    tokio::spawn(async move {
        while let Ok((client, _)) = listener.accept().await {
            tokio::spawn(serving.clone().serve(client, server.clone()));
        }
    });
    db::manager().add_connection(
        "proxied",
        ConnectionConfig::new(format!("{start}127.0.0.1:{port}/{name}?{plain}")),
    );
    create_tables(&db::connection("proxied")?).await?;
    db::using_connection("proxied", async {
        for (id, name) in [(1, "admin"), (2, "editor")] {
            create!(Role { id, name }).await?;
        }
        create!(User {
            id: 1,
            name: "Ann",
            options: Some(Json(json!({ "role_ids": [1, 2] })))
        })
        .await?;
        create!(Post {
            id: 1,
            title: "Rust",
            meta: Some(Json(json!({ "author_id": 1 })))
        })
        .await?;
        Ok::<_, laravel::Error>(())
    })
    .await?;
    Ok(Some(proxy))
}

#[laravel::test(app = app)]
async fn loads_and_existence_queries_are_repeated() -> laravel::Result<()> {
    let Some(proxy) = proxied("lost_reads").await? else {
        return Ok(());
    };
    let users = User::query().connection("proxied").get().await?;
    let roles = Role::query()
        .connection("proxied")
        .order_by(Role::id)
        .get()
        .await?;
    let posts = Post::query().connection("proxied").get().await?;

    // Each loader's query runs twice, on the parents' connection, and gives each row once.
    proxy.lose_reply_to("roles")?;
    let loaded = User::ROLES.load(&users).await?;
    assert_eq!(names(&loaded[0]), ["admin", "editor"]);
    assert_eq!(proxy.fault().lost, 1);
    proxy.lose_reply_to("users")?;
    let loaded = Role::USERS.load(&roles).await?;
    assert_eq!(
        loaded.iter().map(user_names).collect::<Vec<_>>(),
        [["Ann"], ["Ann"]]
    );
    assert_eq!(proxy.fault().lost, 1);
    proxy.lose_reply_to("posts")?;
    assert_eq!(titles(&User::POSTS.load(&users).await?[0]), ["Rust"]);
    assert_eq!(proxy.fault().lost, 1);
    proxy.lose_reply_to("users")?;
    let author = Post::AUTHOR.load(&posts).await?.remove(0);
    assert_eq!(author.map(|user| user.name).as_deref(), Some("Ann"));
    assert_eq!(proxy.fault().lost, 1);

    // Then the query for the keys of each `exists_where`, and the parents' query with them.
    db::using_connection("proxied", async {
        let ann = || User::name.eq("Ann");
        proxy.lose_reply_to("roles")?;
        let has_editor: Condition = User::ROLES.exists_where(Role::name.eq("editor")).await?;
        assert_eq!(proxy.fault().lost, 1);
        proxy.lose_reply_to("users")?;
        let found = User::query().filter(has_editor).get().await?;
        assert_eq!(user_names(&found), ["Ann"]);
        assert_eq!(proxy.fault().lost, 1);

        proxy.lose_reply_to("users")?;
        let of_ann = Role::USERS.exists_where(ann()).await?;
        assert_eq!(proxy.fault().lost, 1);
        assert_eq!(Role::query().filter(of_ann).count().await?, 2);

        proxy.lose_reply_to("users")?;
        let by_ann = Post::AUTHOR.exists_where(ann()).await?;
        assert_eq!(proxy.fault().lost, 1);
        assert_eq!(Post::query().filter(by_ann).count().await?, 1);

        proxy.lose_reply_to("posts")?;
        let wrote_rust = User::POSTS.exists_where(Post::title.eq("Rust")).await?;
        assert_eq!(proxy.fault().lost, 1);
        assert_eq!(User::query().filter(wrote_rust).count().await?, 1);
        Ok::<_, laravel::Error>(())
    })
    .await
}

#[laravel::test(app = app)]
async fn a_load_in_a_transaction_is_not_repeated() -> laravel::Result<()> {
    let Some(proxy) = proxied("lost_transaction").await? else {
        return Ok(());
    };
    let users = User::query().connection("proxied").get().await?;
    proxy.lose_reply_to("roles")?;
    let failed = db::connection("proxied")?
        .transaction(async |_| User::ROLES.load(&users).await)
        .await;
    let error = failed.unwrap_err();
    assert!(db::is_lost_connection(&error), "{error}");
    assert_eq!(proxy.fault().lost, 1);

    // The next load gets a new connection.
    assert_eq!(User::ROLES.load(&users).await?[0].len(), 2);
    Ok(())
}

/// The server commits the write and its reply is lost, so it runs twice. It sets the whole JSON
/// column, so the key is attached once.
#[laravel::test(app = app)]
async fn a_repeated_attach_adds_the_key_once() -> laravel::Result<()> {
    let Some(proxy) = proxied("lost_attach").await? else {
        return Ok(());
    };
    let mut ann = User::query().connection("proxied").find_or_fail(1).await?;
    let mut options = ann.options.clone().expect("options");
    options.0["role_ids"]
        .as_array_mut()
        .expect("an array")
        .push(json!(3));
    proxy.lose_reply_to("update ")?;
    update!(ann {
        options: Some(options)
    })
    .await?;
    assert_eq!(proxy.fault().lost, 1);

    let ann = User::query().connection("proxied").find_or_fail(1).await?;
    assert_eq!(ann.options.unwrap().0["role_ids"], json!([1, 2, 3]));
    Ok(())
}
