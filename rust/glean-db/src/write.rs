// Copyright (c) Meta Platforms, Inc. and affiliates.
// All rights reserved.
//
// This source code is licensed under the BSD-style license found in the
// LICENSE file in the root directory of this source tree.

//! RUST-ONLY SCAFFOLDING: this file has NO Haskell counterpart — the
//! Haskell area has no `Glean.Write` root module
//! (glean/backend-api/Glean/Write/ contains only SendBatch.hs). It exists so
//! lib.rs's `pub mod write;` resolves to the `src/write/` directory the
//! manifest's RULE §4 naming generates (glean/backend-api/Glean/Write/
//! SendBatch.hs -> src/write/send_batch.rs, migration/manifest.tsv line 46;
//! glean/db/Glean/Write/JSON.hs -> src/write/json.rs, line 115). Owned by
//! the same unit that owns the area's first write file (row 46, src/write/
//! send_batch.rs), following the query.rs precedent (row 45, src/query.rs)
//! and the glean-typed src/query.rs precedent (unit 44): the earliest unit
//! of an area owns the area's scaffolding. Because row 46's file is a
//! DIRECT child of this directory module (unlike row 45's
//! query/thrift/internal.rs, whose parent src/query/thrift.rs waits for
//! row 47), its `pub mod send_batch;` line is declared here immediately —
//! the glean-typed src/query.rs:20 `pub mod angle;` shape.
//!
//! ROW 115'S WIRING CONTRACT (consumed): src/write/json.rs shipped with
//! this declaration's unit, which declared `pub mod json;` here (first,
//! per the alphabetical house style shared with rts/foreign.rs). That
//! declaration is what binds `crate::write::json` (row 115's file) to the
//! crate root.

pub mod json;
pub mod send_batch;

// Coverage: two `pub mod` lines wiring the area's shipped files —
// write/json.rs (row 115, declared first per the alphabetical order) and
// write/send_batch.rs (row 46, declared by this unit) — and nothing
// else: no re-exports (each submodule is its own facade).
//
// Marker breakdown (closed set — zero of every class): no port todos (the
// row-115 append is now code, not prose, and its unit owns any markers in
// ITS file), no source-defect reproductions (no Haskell source), no
// performance deferrals (the two declarations are not runtime code), no
// inventory divergence (no inventory row can govern a file with no Haskell
// counterpart — grep "SendBatch" across migration/inventory*.tsv finds
// nothing, and grep "Write/JSON" finds only inventory.tsv:43 ==
// inventory.stm.tsv:30, the JSON FactBuilder row, which governs row 115's
// file, not this one).
//
// PORT STATUS: confidence=high todos=0
