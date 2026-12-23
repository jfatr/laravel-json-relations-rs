//! laravel-rust 0.5 keeps a text given to `similar_to` or `cosine_distance` out of the SQL and its
//! bindings until the query runs. It must reach the database from the clauses of every loader and
//! the conditions of every `exists_where`, in its place among the keys they bind.
//!
//! It runs only on PostgreSQL (`POSTGRES_URL`), with the pgvector extension.

mod common;

use common::{app, driver};
use laravel::ai;
use laravel::db::{self, Condition, Driver, Json, Vector};
use laravel::model::{create, model};
use laravel_json_relations::{BelongsToJson, BelongsToJsonKey, HasManyJson, HasManyJsonKey};
use serde_json::{Value, json};

const WINE: &str = "Napa Valley wineries";
const RUST: &str = "Rust web framework";
const DIMENSIONS: usize = 8;

/// `meta` holds `document_ids` and `document_id`.
#[model]
struct Shelf {
    id: i64,
    meta: Json<Value>,
}

/// `meta` holds `shelf_ids` and `shelf_id`.
#[model]
struct Document {
    id: i64,
    meta: Json<Value>,
    embedding: Vector,
}

impl Shelf {
    const HELD: BelongsToJson<Shelf, Json<Value>, Document, i64> =
        BelongsToJson::new(Shelf::meta, "document_ids", Document::id);
    const PINNED: BelongsToJsonKey<Shelf, Json<Value>, Document, i64> =
        BelongsToJsonKey::new(Shelf::meta, "document_id", Document::id);
    const HOLDING: HasManyJson<Shelf, i64, Document, Json<Value>> =
        HasManyJson::new(Shelf::id, Document::meta, "shelf_ids");
    const PINNING: HasManyJsonKey<Shelf, i64, Document, Json<Value>> =
        HasManyJsonKey::new(Shelf::id, Document::meta, "shelf_id");
}

impl Document {
    const SHELVES: BelongsToJson<Document, Json<Value>, Shelf, i64> =
        BelongsToJson::new(Document::meta, "shelf_ids", Shelf::id);
}

/// Shelf 1 holds document 11 about wine and 12 about Rust, and pins 11. Shelf 2 holds and pins
/// document 12. Each document's `meta` says the same from its side.
async fn seed() -> laravel::Result<()> {
    let connection = db::default_connection()?;
    connection.schema().ensure_vector_extension().await?;
    connection
        .schema()
        .create("shelves", |table| {
            table.id();
            table.json("meta");
        })
        .await?;
    connection
        .schema()
        .create("documents", |table| {
            table.id();
            table.json("meta");
            table.vector("embedding", 8);
        })
        .await?;
    for (id, meta) in [
        (1, json!({ "document_ids": [11, 12], "document_id": 11 })),
        (2, json!({ "document_ids": [12], "document_id": 12 })),
    ] {
        create!(Shelf {
            id,
            meta: Json(meta)
        })
        .await?;
    }
    for (id, text, meta) in [
        (11, WINE, json!({ "shelf_ids": [1], "shelf_id": 1 })),
        (12, RUST, json!({ "shelf_ids": [1, 2], "shelf_id": 2 })),
    ] {
        create!(Document {
            id,
            meta: Json(meta),
            embedding: Vector::from(ai::fake_embedding_for(text, DIMENSIONS).to_vec())
        })
        .await?;
    }
    Ok(())
}

fn about(text: &str) -> Condition {
    Document::embedding.cosine_distance(text).le(0.1)
}

fn ids(documents: &[Document]) -> Vec<i64> {
    documents.iter().map(|document| document.id).collect()
}

fn lists(loaded: &[Vec<Document>]) -> Vec<Vec<i64>> {
    loaded.iter().map(|documents| ids(documents)).collect()
}

#[laravel::test(app = app)]
async fn texts_reach_every_query() -> laravel::Result<()> {
    if driver() != Driver::Postgres {
        return Ok(());
    }
    seed().await?;
    let fake = ai::fake_embeddings().reply_with(|request| {
        request
            .texts()
            .into_iter()
            .map(|text| ai::fake_embedding_for(text, DIMENSIONS))
            .collect::<Vec<_>>()
    });
    let shelves = Shelf::query().order_by(Shelf::id).get().await?;

    // The document about each text, and the shelves that hold and that pin it.
    for (text, document, holders, pinner) in [(WINE, 11, vec![1], 1), (RUST, 12, vec![1, 2], 2)] {
        let held: Vec<Vec<i64>> = [1, 2]
            .map(|shelf| {
                holders
                    .iter()
                    .filter(|id| **id == shelf)
                    .map(|_| document)
                    .collect()
            })
            .to_vec();
        let pinned: Vec<Vec<i64>> = [1, 2]
            .map(|shelf| (shelf == pinner).then_some(document).into_iter().collect())
            .to_vec();

        // In the loaders' clauses, after the keys.
        let loaded = Shelf::HELD
            .load_with(&shelves, |query| {
                query.similar_to(Document::embedding, text, 0.9)
            })
            .await?;
        assert_eq!(lists(&loaded), held, "BelongsToJson: {text}");
        let loaded = Shelf::HOLDING
            .load_with(&shelves, |query| {
                query.similar_to(Document::embedding, text, 0.9)
            })
            .await?;
        assert_eq!(lists(&loaded), held, "HasManyJson: {text}");
        let loaded = Shelf::PINNED
            .load_with(&shelves, |query| query.filter(about(text)))
            .await?;
        let loaded: Vec<Vec<Document>> = loaded
            .into_iter()
            .map(|document| document.into_iter().collect())
            .collect();
        assert_eq!(lists(&loaded), pinned, "BelongsToJsonKey: {text}");
        let loaded = Shelf::PINNING
            .load_with(&shelves, |query| query.filter(about(text)))
            .await?;
        assert_eq!(lists(&loaded), pinned, "HasManyJsonKey: {text}");

        // In the conditions of `exists_where`, which binds only keys in the parents' query.
        for (exists, expected) in [
            (Shelf::HELD.exists_where(about(text)).await?, &holders),
            (Shelf::HOLDING.exists_where(about(text)).await?, &holders),
            (
                Shelf::PINNED.exists_where(about(text)).await?,
                &vec![pinner],
            ),
            (
                Shelf::PINNING.exists_where(about(text)).await?,
                &vec![pinner],
            ),
        ] {
            let found = Shelf::query()
                .filter(exists)
                .order_by(Shelf::id)
                .get()
                .await?;
            let found: Vec<i64> = found.iter().map(|shelf| shelf.id).collect();
            assert_eq!(found, *expected, "{text}");
        }

        // In the parents' own query, on both sides of a relation's condition.
        let on_a_shelf = Document::SHELVES.exists().await?;
        for query in [
            Document::query()
                .filter(on_a_shelf.clone())
                .similar_to(Document::embedding, text, 0.9),
            Document::query().filter(about(text)).filter(on_a_shelf),
        ] {
            assert_eq!(ids(&query.get().await?), [document], "{text}");
        }
    }

    // Two texts in one query: it filters by both and orders by one.
    let loaded = Shelf::HOLDING
        .load_with(&shelves, |query| {
            query
                .filter(about(WINE) | about(RUST))
                .order_by(Document::embedding.cosine_distance(RUST))
        })
        .await?;
    assert_eq!(lists(&loaded), [vec![12, 11], vec![12]]);
    fake.assert_generated(|request| request.contains(WINE));
    fake.assert_generated(|request| request.contains(RUST));
    Ok(())
}
