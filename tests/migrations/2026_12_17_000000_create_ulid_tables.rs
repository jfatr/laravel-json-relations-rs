use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("tags", |table| {
            table.ulid("id").primary();
            table.string("name");
        })
        .await?;
    tx.schema()
        .create("notes", |table| {
            table.id();
            table.string("title");
            table.json("meta").nullable();
        })
        .await
}
