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
    Ok(())
}
