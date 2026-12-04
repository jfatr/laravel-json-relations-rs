//! The only module that uses laravel-rust's `#[doc(hidden)]` items (AGENTS.md, rule 8).
//!
//! laravel-rust 0.2 has no public, generic way to do either of these things for an `M: Model`:
//! `#[model]` generates `query()` as an inherent method, not a trait method, and a `Column`'s
//! value is read with `Column::get`, which is hidden. Both are what the framework's own relations
//! and `spatie-laravel-permission` use.

use laravel::db::Builder;
use laravel::model::{Column, Model};

/// Returns a new query of `M`, as `M::query()` does.
pub(crate) fn query<M: Model>() -> Builder<M> {
    laravel::model::__query::<M>()
}

/// Returns `model`'s value for `column`.
pub(crate) fn value<M, T>(column: Column<M, T>, model: &M) -> &T {
    column.get(model)
}
