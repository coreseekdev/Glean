// Copyright (c) Meta Platforms, Inc. and affiliates.
// All rights reserved.
//
// This source code is licensed under the BSD-style license found in the
// LICENSE file in the root directory of this source tree.

//! RUST-ONLY SCAFFOLDING: this file has NO Haskell counterpart — the
//! Haskell area has no `Glean.Database` root module (glean/db/Glean/
//! contains only Database/, Logger/, Logger.hs, Query/, Write/; there is no
//! Database.hs). It exists so lib.rs's `pub mod database;` resolves to the
//! `src/database/` directory the manifest's RULE §4 naming generates
//! (glean/db/Glean/Database/Meta.hs -> src/database/meta.rs,
//! migration/manifest.tsv line 48; glean/db/Glean/Database/Catalog/
//! Filter.hs -> src/database/catalog/filter.rs, line 49; Catalog/Store.hs
//! -> src/database/catalog/store.rs, line 50; Repo.hs -> src/database/
//! repo.rs, line 52; Exception.hs -> src/database/exception.rs, line 53;
//! Catalog.hs -> src/database/catalog.rs, line 54; ACLConfig.hs ->
//! src/database/acl_config.rs, line 55; Backup/Backend.hs ->
//! src/database/backup/backend.rs, line 56; Storage.hs -> src/database/
//! storage.rs, line 58; ACLOwnership.hs -> src/database/acl_ownership.rs,
//! line 59; Data.hs -> src/database/data.rs, line 60; Catalog/Local/
//! {Files,Memory}.hs
//! -> src/database/catalog/local/{files,memory}.rs, lines 64-65; …). Owned by
//! the same unit that owns the area's first write file (row 48,
//! src/database/meta.rs), following the query.rs precedent (row
//! 45, src/query.rs) and the write.rs precedent (row 46, src/write.rs):
//! the earliest unit of an area owns the area's scaffolding. Because row
//! 48's file is a DIRECT child of this directory module, its
//! `pub mod meta;` line is declared here immediately — the
//! write.rs:29 `pub mod send_batch;` shape.
//!
//! ROW 49'S WIRING CONTRACT — CONSUMED (row 49 shipped
//! src/database/catalog/filter.rs): that unit appended `pub mod catalog;`
//! in THIS file (migration/HANDOFF.md §2.4 pinned the same two
//! edits) and created src/database/catalog.rs (the Catalog/ subdirectory's
//! directory module — Rust-only scaffolding for that level) declaring
//! `pub mod filter;` there. Those two lines are what bind
//! `crate::database::catalog` and `crate::database::catalog::filter` to
//! the crate root; both paths now resolve. NOTE for the reader of the
//! manifest: manifest line 54 maps
//! glean/db/Glean/Database/Catalog.hs to the same src/database/catalog.rs
//! path — a file can be both a port target and a directory module, the
//! src/query/thrift.rs precedent (row 47's port of Thrift.hs declares
//! `pub mod internal;` at query/thrift.rs:369 for row 45's deeper file);
//! reconciling the two roles at that path is row 54's call, not this
//! unit's, and this contract records only the two lines row 49 owed.
//!
//! ROW 58'S WIRING CONTRACT — CONSUMED (row 58 shipped
//! src/database/storage.rs): this unit appended `pub mod storage;` in
//! THIS file. Unlike rows 49 and 56, storage.rs is a DIRECT child of the
//! directory module (manifest line 58), so no intermediate directory
//! module is involved; the line is the same write.rs:29 shape as
//! `pub mod meta;`. Storage.hs exports no submodules, so the line is the
//! whole contract.
//!
//! ROW 59'S WIRING CONTRACT — CONSUMED (row 59 shipped
//! src/database/acl_ownership.rs): a second direct child, so the same
//! one-line append (`pub mod acl_ownership;`). ACLOwnership.hs exports no
//! submodules.
//!
//! ROW 60'S WIRING CONTRACT — CONSUMED (row 60 shipped
//! src/database/data.rs): the same one-line append (`pub mod data;`).
//! Data.hs exports no submodules.
//!
//! ROW 62'S WIRING CONTRACT — CONSUMED (row 62 shipped
//! src/database/batch_location.rs): the same one-line append
//! (`pub mod batch_location;`). BatchLocation.hs exports no submodules.
//!
//! ROW 66'S WIRING CONTRACT — CONSUMED (row 66 shipped src/database/schema.rs
//! and src/database/schema/compute_ids.rs): a new directory module, so the
//! append is `pub mod schema;`; schema.rs in turn declares
//! `pub mod compute_ids;`. Both downstream appends have since landed:
//! row 89 added `pub mod types;` in schema.rs (schema.rs:519) and row 104
//! added `pub mod types;` in THIS file (database.rs:125).
//!
//! ROW 105'S WIRING CONTRACT — CONSUMED (row 105 shipped
//! src/database/write/queue.rs): a new directory module, so the append is
//! `pub mod write;`; write.rs in turn declares `pub mod queue;`. The Haskell
//! Write/ namespace has no root module (glean/db/Glean/Database/Write/
//! holds Queue.hs and Batch.hs only), so write.rs is Rust-only scaffolding
//! at that level, owned by row 105 — its area's first shipped file (the
//! backup.rs precedent).
//!
//! ROW 116'S WIRING CONTRACT — CONSUMED (row 116 shipped
//! src/database/writes.rs): Writes.hs is a DIRECT child of Database/, so the
//! append is the one-line `pub mod writes;` (the row-58 shape, no
//! intermediate directory module) and Writes.hs exports no submodules. The
//! `writes` module is distinct from the row-105 `write` directory module
//! (Database/Write/Queue.hs): two source files, two modules, both bound
//! here.

pub mod meta;
pub mod open; // ROW 111'S WIRING CONTRACT — CONSUMED (unit 111 shipped src/database/open.rs)

pub mod catalog;

pub mod repo;

pub mod exception;

pub mod acl_config;

pub mod backup;

// glean/db/Glean/Database/Storage.hs -> src/database/storage.rs (manifest
// line 58)
pub mod storage;

// glean/db/Glean/Database/ACLOwnership.hs -> src/database/acl_ownership.rs
// (manifest line 59)
pub mod acl_ownership;

// glean/db/Glean/Database/Data.hs -> src/database/data.rs (manifest line 60)
pub mod data;

// glean/db/Glean/Database/BatchLocation.hs -> src/database/batch_location.rs
// (manifest line 62)
pub mod batch_location;

// glean/db/Glean/Database/Schema/ComputeIds.hs -> src/database/schema/
// compute_ids.rs (manifest line 66). This line binds the directory module
// src/database/schema.rs, which declares `pub mod compute_ids;`.
pub mod schema;

// glean/db/Glean/Database/Trace.hs -> src/database/trace.rs (manifest line
// 73). Row 73's append.
pub mod trace;

// glean/github/Glean/Database/AclKnobs.hs -> src/database/acl_knobs.rs
// (manifest line 76). Row 76's append — the github/ source path still maps
// into this crate's database area (manifest column 2 is authoritative).
pub mod acl_knobs;

// glean/db/Glean/Database/Config.hs -> src/database/config.rs (manifest line
// 85). Row 85's append.
pub mod config;

// glean/db/Glean/Database/Types.hs -> src/database/types.rs (manifest line
// 104). Row 104's append — the HUB module every database consumer imports
// (Env/DB/OpenDB/Writing/WriteQueue/WriteJob/WriteQueues). It also closes
// storage.rs's forward reference to the two closed existentials and the
// CanLookup/DatabaseOps forwarding impls (storage.rs:671-678).
pub mod types;

// glean/db/Glean/Database/Write/Queue.hs -> src/database/write/queue.rs
// (manifest line 105). Row 105's append — binds the directory module
// src/database/write.rs, which declares `pub mod queue;`.
pub mod write;

// glean/db/Glean/Database/Writes.hs -> src/database/writes.rs (manifest
// line 116). Row 116's append — the writer loop plus the ten other exports
// (the four enqueue entry points, two polls, the stats/delete helpers and the
// two batch-size helpers) over the row-105 queue. A DIRECT child of this
// directory module (the source is `Database/Writes.hs`, not
// `Database/Write/...`), so the line is the row-58 `pub mod storage;` shape;
// Writes.hs exports no submodules.
pub mod writes;

// Coverage: eighteen `pub mod` lines — meta.rs (row 48, the area's first
// shipped file), open.rs (row 111's port of Open.hs), catalog.rs (row 49's
// directory module, which declares
// `pub mod filter;`), repo.rs (row 52's port of Repo.hs), exception.rs
// (row 53's port of Exception.hs), acl_config.rs (row 55's port of
// ACLConfig.hs), backup.rs (row 56's directory module, which declares
// `pub mod backend;` for the Backup/Backend.hs port), storage.rs
// (row 58's port of Storage.hs), acl_ownership.rs (row 59's port of
// ACLOwnership.hs), data.rs (row 60's port of Data.hs),
// batch_location.rs (row 62's port of BatchLocation.hs), schema.rs
// (row 66's directory module, which declares `pub mod compute_ids;`),
// trace.rs (row 73's port of Trace.hs), acl_knobs.rs (row 76's port of
// github/Database/AclKnobs.hs), config.rs (row 85's port of
// Database/Config.hs), types.rs (row 104's port of Database/Types.hs),
// write.rs (row 105's directory module, which declares `pub mod queue;` for
// the Write/Queue.hs port) and writes.rs (row 116's port of Writes.hs) —
// and nothing else: no re-exports (each submodule is its own facade).
// Row 49's, row 52's, row 53's, row 55's, row 56's, row 58's, row 59's,
// row 60's, row 62's, row 66's, row 73's, row 76's, row 85's, row 104's,
// row 105's, row 111's and row 116's appends are now CONSUMED (past tense
// above).
//
// Marker breakdown (closed set — zero of every class): no port todos (the
// row-49, row-52, row-53, row-55, row-56, row-58, row-59, row-60, row-62,
// row-66, row-73, row-76, row-85, row-104, row-105, row-111 and row-116 wiring is
// complete; all eighteen `pub mod` lines exist), no source-defect
// reproductions (no
// Haskell source), no performance deferrals (the declarations are not
// runtime code), no inventory divergence (no
// inventory row can govern a file with no Haskell counterpart: the
// "Database/Catalog" grep hits across migration/inventory*.tsv all name
// Catalog.hs — its STM_GROUP rows
// (inventory.tsv:21 == inventory.stm.tsv:23), its sites.tsv rows
// (:215-232, :602-605) — or the Util/IO HandleIO row's
// Catalog/Local/Files.hs consumer evidence (inventory.tsv:111 ==
// inventory.protocol.tsv:14); none names this scaffolding, and
// "Glean.Database" finds no row at all. Row 52's source file is likewise
// zero-hit (`grep -n 'Database/Repo\.hs' migration/inventory*.tsv` exits
// 1); the lone broad-grep hit, inventory.sites.tsv:615, is Open.hs's row
// with `inRepo` as consumer evidence, not a row about repo.rs). Row 53's
// source file IS governed — inventory.tsv:24 == inventory.protocol.tsv:24
// (EXC_TAXONOMY, confirmed), plus sites rows 610 (toDBError) and 611
// (fromDBError) — but those rows govern exception.rs, not this scaffolding;
// this file remains rowless. Row 55's source file is likewise zero-hit in
// all six inventory files (`grep -c 'Database/ACLConfig\.hs'` returns 0
// everywhere), so the new line adds no governed surface. Row 58's source
// file IS governed — inventory.tsv rows 19 (Storage.hs:81 strict-reads
// comment), 125 (DB admin STM_GROUP: no new state groups), 142 (the
// generated StoredSchema module), plus inventory.sites.tsv row 444; row
// 137 names Database/Types.hs and governs Storage.hs's 'Some DatabaseOps'
// instances through its target — but those rows govern storage.rs, not
// this scaffolding.)
//
// Row 59's source file is zero-hit in all six inventory files
// (`grep -n 'ACLOwnership' migration/inventory*.tsv` exits 1).
// Row 60's source file is likewise zero-hit
// (`grep -n 'Database/Data\.hs' migration/inventory*.tsv` exits 1).
// Row 62's source file is likewise zero-hit
// (`grep -n 'BatchLocation' migration/inventory*.tsv` exits 1); its
// existential follows the construct-level row 136 ('Some c', closed enum).
// Row 73's source file is likewise zero-hit
// (`grep -n 'Database/Trace' migration/inventory*.tsv` exits 1).
// Row 76's source file is likewise zero-hit
// (`grep -n 'AclKnobs' migration/inventory*.tsv` exits 1).
//
// PORT STATUS: confidence=high todos=0
