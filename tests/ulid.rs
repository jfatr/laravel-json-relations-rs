//! ULID keys inside JSON. laravel-rust 0.4's `Ulid` displays, binds and stores lowercase values
//! and parses either case, so Rust matches a key whatever its case, while SQL searches of the
//! JSON compare text and miss the uppercase keys that laravel-rust 0.3 stored (README, "Upgrading
//! from 0.3").

mod common;

use common::*;
use laravel::db::Json;
use laravel::model::create;
use serde_json::json;

#[laravel::test(app = app)]
async fn ulid_keys_match_in_rust_and_lowercase_in_sql() -> laravel::Result<()> {
    let tag = create!(Tag { name: "rust" }).await?;
    let lower = tag.id.to_string();
    assert_eq!(lower, lower.to_lowercase());
    let upper = lower.to_uppercase();
    let fresh = create!(Note {
        id: 1,
        title: "fresh",
        meta: Some(Json(json!({ "tag_ids": [lower], "tag_id": lower })))
    })
    .await?;
    let legacy = create!(Note {
        id: 2,
        title: "legacy",
        meta: Some(Json(json!({ "tag_ids": [upper], "tag_id": upper })))
    })
    .await?;
    let notes = [fresh, legacy];

    // The parents' keys are read in Rust, and the related query binds them in lowercase.
    let tags = Note::TAGS.load(&notes).await?;
    assert!(
        tags.iter()
            .all(|tags| tags.len() == 1 && tags[0].id == tag.id)
    );
    let tags = Note::TAG.load(&notes).await?;
    assert!(
        tags.iter()
            .all(|found| found.as_ref().map(|found| found.id) == Some(tag.id))
    );

    // Searching the JSON in SQL finds only the lowercase key.
    let tags = [tag];
    assert_eq!(note_titles(&Tag::NOTES.load(&tags).await?[0]), ["fresh"]);
    assert_eq!(note_titles(&Tag::PINNED.load(&tags).await?[0]), ["fresh"]);

    // The parents' `has` searches their JSON in SQL with the related rows' lowercase keys, so
    // only the lowercase note matches, and the negation keeps the uppercase one.
    for exists in [Note::TAGS.exists().await?, Note::TAG.exists().await?] {
        let found = notes_where(exists.clone()).await?;
        assert_eq!(note_titles(&found), ["fresh"]);
        assert_eq!(note_titles(&notes_where(!exists).await?), ["legacy"]);
    }

    // The inverse `has` reads the notes' JSON in Rust and binds the tag's key, so the uppercase
    // key of the legacy note alone finds the tag.
    let legacy = || Note::title.eq("legacy");
    for exists in [
        Tag::NOTES.exists_where(legacy()).await?,
        Tag::PINNED.exists_where(legacy()).await?,
    ] {
        let ids: Vec<_> = Tag::query()
            .filter(exists)
            .get()
            .await?
            .into_iter()
            .map(|tag| tag.id)
            .collect();
        assert_eq!(ids, [tags[0].id]);
    }
    Ok(())
}

async fn notes_where(condition: laravel::db::Condition) -> laravel::Result<Vec<Note>> {
    Note::query()
        .filter(condition)
        .order_by(Note::id)
        .get()
        .await
}
