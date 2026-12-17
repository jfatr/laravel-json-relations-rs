//! The only module that uses laravel-rust's `#[doc(hidden)]` items (AGENTS.md, rule 8).
//!
//! laravel-rust 0.4 has no public, generic way to do any of these things for an `M: Model`:
//! `#[model]` generates `query()` as an inherent method, not a trait method; a `Column`'s value
//! is read with `Column::get`; and the connection a model was read from is the hidden field that
//! `Model::__connection` returns. They are what the framework's own relations use.

use laravel::db::Builder;
use laravel::model::{Column, Model};

/// Returns a new query of `M`, as `M::query()` does.
pub(crate) fn query<M: Model>() -> Builder<M> {
    laravel::model::__query::<M>()
}

/// Returns a query of `N`, the related model of parents read from `connection`, as the
/// framework's relations build it: on the parents' connection, unless `N` names its own with
/// `#[model(connection)]`.
pub(crate) fn related<N: Model>(connection: Option<&str>) -> Builder<N> {
    match (N::META.connection, connection) {
        (None, Some(name)) => query::<N>().connection(name),
        _ => query::<N>(),
    }
}

/// Returns the positions of `parents` grouped by the connection each was read from, in the
/// order of each group's first parent, as laravel-rust's `load` groups them since 0.4: a list can
/// hold models of several connections, and each group's related models come from its own.
pub(crate) fn by_connection<P: Model>(parents: &[P]) -> Vec<(Option<&str>, Vec<usize>)> {
    let mut groups: Vec<(Option<&str>, Vec<usize>)> = Vec::new();
    for (index, parent) in parents.iter().enumerate() {
        let connection = parent.__connection().name();
        match groups.iter_mut().find(|(name, _)| *name == connection) {
            Some((_, indices)) => indices.push(index),
            None => groups.push((connection, vec![index])),
        }
    }
    groups
}

/// Returns `model`'s value for `column`.
pub(crate) fn value<M, T>(column: Column<M, T>, model: &M) -> &T {
    column.get(model)
}
