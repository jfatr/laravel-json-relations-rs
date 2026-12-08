use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("users", |table| {
            table.id();
            table.string("name");
            table.json("options").nullable();
        })
        .await?;
    tx.schema()
        .create("roles", |table| {
            table.id();
            table.string("name");
        })
        .await?;
    tx.schema()
        .create("posts", |table| {
            table.id();
            table.string("title");
            table.json("meta").nullable();
        })
        .await
}
