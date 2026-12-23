# Conventions for laravel-json-relations

This crate is a package for [laravel-rust](https://docs.rs/laravel-rust), ported from
`staudenmeir/eloquent-json-relations`. It follows the conventions of Spatie's laravel-rust packages
(`spatie-laravel-query-builder`, `spatie-laravel-permission`), of the other ports
(`laravel-json-api-rs`, `laravel-query-cache-rs`, `laravel-tenancy-rs`, `laravel-operations-rs`), and
of the framework itself. Review every change against these rules.

## Rust API

1. Follow the [Rust API Guidelines](https://rust-lang.github.io/api-guidelines/).
2. Every public type implements `Debug` (the `missing_debug_implementations` lint enforces it).
3. Every public item has documentation (`missing_docs`). A public function that returns `Result` documents its
   failures in an `# Errors` section (`clippy::missing_errors_doc`).
4. Expected failures return typed errors, never panic: a malformed path or JSON of the wrong shape is a
   `JsonRelationError` inside `laravel::Error`, and a database failure is the framework's `laravel::Error`.
   A panic is acceptable only for a broken invariant of this crate, with `unreachable!`/`expect` and the reason.
5. No `unsafe` (`unsafe_code = "forbid"`).
6. Builder-style functions that return `Self` and do nothing else are `#[must_use]`; relation constructors are
   `const fn`, so a model declares its relations as associated constants.

## laravel-rust

7. Depend on `laravel-rust` with a caret requirement (`version = "0.5"`), never an exact pin (`=0.5.x`): an
   exact pin cannot be combined with applications on a newer patch.
8. Use the framework's public facade (`laravel::…`). A `#[doc(hidden)]` item (`__name`, `Column::get`) is
   allowed only when no public API does the same thing generically, and only in `src/framework.rs`, with a
   comment saying why.
9. Reuse what the framework already owns: `Column`, `ModelKey`, `json_contains`, JSON paths in
   `col("table.column->key")`, and the query builder's `is_in` (which handles empty lists and PostgreSQL's
   `jsonb` comparisons). Don't copy its SQL compilation.
10. Database work goes through the query builder with bound values; never build SQL text. Path keys are
    validated (letters, digits, `_`, `-`) before they reach `col`.
11. Port only what laravel-rust, Rust or serde don't already do. One parent's related query and writes to the
    JSON column are native (README, "What's native"), so this crate has no `query`, `get`, `attach`, `sync`,
    `associate`…; it adds batch loading and `exists_where`. A new feature needs a reason it isn't native,
    recorded in the README table, and `tests/native.rs` keeps the native equivalents honest.
12. `#[model]`'s relation attributes are a closed set with no extension point (see the README). Don't try to
    register these relations with `with`/`has`/`with_count` through hidden traits (`AnyRelation`,
    `Model::__relation`); if a later laravel-rust adds a public extension point, adopt it and update the README.

## Behaviour

13. Behaviour follows `staudenmeir/eloquent-json-relations` unless the README's "Differences" section says
    otherwise: paths in PHP's syntax (`roles[]->role_id`), loose key matching in Rust, pivot values, and
    `whereDoesntHave` semantics.
14. Results must be the same on SQLite, PostgreSQL and MySQL/MariaDB, or the difference is documented on the
    method and in the README. A condition's negation (`!`) must match parents without a key, as
    `whereDoesntHave` does: guard nullable JSON with `is_not_null` so SQL's three-valued logic doesn't drop them.
15. Loading binds at most `CHUNK` (1000) keys per query.

## Tests and docs

16. A bug fix comes with a regression test. Integration tests run a real laravel-rust application on in-memory
    SQLite (`tests/common`, migrations in `tests/migrations`); the same tests run on PostgreSQL or MySQL when
    `POSTGRES_URL` or `MYSQL_URL` is set (`common::app`, with the driver's feature; each test drops and
    rebuilds a numbered copy of the URL's database, so point it at a throwaway one). PostgreSQL needs the
    pgvector extension. `tests/lost_connection.rs` and `tests/searches_by_text.rs` check nothing without
    a server: the first needs either one, the second PostgreSQL.
    Path parsing has unit tests in `src/path.rs`.
17. A change to the public API updates the README example (compiled as a doctest through `ReadmeDoctests`)
    and the comparison table with the PHP package.
18. `Cargo.lock` stays committed, including for this library, so CI and advisory checks are reproducible.
19. `scripts/check` must pass: formatting, clippy (pedantic) with `-D warnings`, tests, doctests and docs with
    `-D warnings`.
