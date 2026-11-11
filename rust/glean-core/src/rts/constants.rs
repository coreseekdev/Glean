// Ported from: glean/hs/Glean/RTS/Constants.hs (17 lines; module
// Glean.RTS.Constants).
// Manifest unit: rust/glean-core/src/rts/constants.rs
// (migration/manifest.tsv line 113, crate glean-core). RULE §4: one
// source file -> one target file; the manifest path is authoritative.
//
// WHAT THIS FILE IS: the migration's smallest unit — ONE exported `Int64`
// constant. `firstAnonId` (Constants.hs:16-17) is the fact-ID floor for
// ANONYMOUS facts, i.e. the ids a JSON batch mints for facts the caller did
// not name. The source's own trailing comment (:17) fixes the arithmetic:
// 0x4000000000000000 = 2^62, "50% of the positive Id range" (the
// non-negative i64 range is [0, 2^63), so 2^62 is its midpoint). There is
// no function, no type and no FFI in the source; nothing else is ported.
//
// ---------------------------------------------------------------------------
// INVENTORY (RULE §5; migration/inventory*.tsv) — exact commands, run at
// the repo root
// ---------------------------------------------------------------------------
//
//   $ grep -n 'Constants.hs' migration/inventory*.tsv
//     (no output; exit status 1)
//   $ grep -n 'firstAnonId' migration/inventory*.tsv
//     migration/inventory.stm.tsv:30 and migration/inventory.tsv:43 — the
//     SAME row (the Write/JSON.hs `FactBuilder` row; its target struct is
//     named `JsonImporter` in the inventory's target column), whose
//     evidence column cites "JSON.hs:157-159 newIORef firstAnonId".
//
// So NO row governs this file: a plain constant carries no ownership,
// effect-order, laziness, STM or JSON-parity decision to look up. The two
// name hits belong to the CONSUMER's row (manifest line 115's unit), and
// that row's target_translation is about the IORef trio
// (`next_id: Fid, ids: Vec<_>, owned: HashMap<_,_>`) — it constrains the
// importer's state struct, not this constant's value or type. No
// inventory-bug-candidate arises either, because no row is diverged from.
//
// ---------------------------------------------------------------------------
// DEPENDENCY TRUTH (migration/depmap/edges.tsv, checked not assumed)
// ---------------------------------------------------------------------------
//
//   * The source's whole import list is `import Data.Int` (:13) — base, no
//     manifest unit, no depmap node. `Data.Int (Int64)` -> `i64`: the
//     width-identical signed 64-bit integer. No other import is
//     translated, and this file imports nothing at all.
//   * OUTBOUND edges: none
//     (`awk -F'\t' '$1=="glean/hs/Glean/RTS/Constants.hs"'
//     migration/depmap/edges.tsv` -> 0 lines).
//   * INBOUND edges (2), both consumers still UNshipped:
//       - edges.tsv:727 glean/db/Glean/Write/JSON.hs (manifest line 115);
//       - edges.tsv:1873 glean/write/Glean/Write/SendAndRebaseQueue.hs
//         (manifest line 159).
//     migration/depmap/order.txt:112 puts this source two rows before its
//     Write/JSON.hs consumer (order.txt:114; RTS/Foreign/JSON.hs sits
//     between them at :113), i.e. the constant is that unit's last
//     non-JSON dependency.
//
// ---------------------------------------------------------------------------
// EXPORT MAPPING (1/1 — the source's entire export list, :9-11)
// ---------------------------------------------------------------------------
//
//   firstAnonId -> FIRST_ANON_ID
//
// House constant naming (SCREAMING_SNAKE_CASE), matching the shipped
// precedents this crate already uses for constants: `MUTATOR_LATENCY` /
// `MUTATOR_THROUGHPUT` / `RENAME_THROUGHPUT` (write/stats.rs:564 etc.,
// ported from Write/Stats.hs's `mutatorLatency` family), `FIRST_USET_ID`
// (rts/foreign/ownership.rs:321) and `STAT_COUNT`/`LAST_COUNTER`
// (rts/foreign/lookup_cache.rs:588/:593).
//
// TYPE CHOICE (recorded because it is the only translation decision in the
// file): the constant stays a bare `i64`. The source declares
// `firstAnonId :: Int64` (:16) — NOT a `Fid`/`Pid` newtype — and BOTH
// consumers convert explicitly at their own use sites (JSON.hs:185
// `fromFid fid >= firstAnonId` unwraps the Fid; SendAndRebaseQueue.hs:302
// wraps `Fid` around `firstAnonId div 2`). RULE §2's "Word64 IDs are newtypes"
// row governs glean-core's id wrappers (rts/types.rs), not a bare Int64
// constant, so introducing a newtype or a conversion helper here would be
// an invented second mapping. Value literal is the source's, underscored
// Rust-style: 0x4000_0000_0000_0000 == 0x4000000000000000 == 4611686018427387904.
//
// ---------------------------------------------------------------------------
// SIBLING-UNIT CONTRACTS (RULE §4 — forward contracts; both consumers are
// manifest rows NOT yet shipped, so these lines are the interface promise
// this unit makes. Cross-crate import style is `use glean_core::…`.)
// ---------------------------------------------------------------------------
//
//   * rust/glean-db/src/write/json.rs (Glean/Write/JSON.hs, manifest line
//     115) uses the constant three times:
//       - :157 `nextId <- newIORef firstAnonId` — the importer's initial
//         id. That row's target struct carries `next_id: Fid`, so the
//         initializer is `Fid(FIRST_ANON_ID)` (the row's own conversion,
//         not this file's).
//       - :166 the first field of the returned `Thrift.Batch` (the batch's
//         `firstId`) — passes through as the raw i64.
//       - :185 `when (fromFid fid >= firstAnonId)` — the named-fact
//         ceiling before a fact is pushed: `fid.0 >= FIRST_ANON_ID` throws
//         `"id too high: " <> showt (fromFid fid)`.
//   * rust/glean-client/src/write/send_and_rebase_queue.rs
//     (Glean/Write/SendAndRebaseQueue.hs, manifest line 159):
//       - :302 `firstLocalId = Fid (firstAnonId div 2)` — deliberately HALF
//         the anonymous floor: higher than remote-db ids, lower than every
//         JSON-batch id (source comment :298-301). It becomes the rebase
//         `baseId` only when `sendAndRebaseQueueAllowRemoteReferences` is
//         on; otherwise `baseId = Fid Thrift.fIRST_FREE_ID` (:294-296).
//         `Fid(FIRST_ANON_ID / 2)` = 0x2000_0000_0000_0000; the division is
//         exact (the value is even), and Haskell's `div` and Rust's `/`
//         agree on every non-negative dividend — this constant is one.
//   * glean-core itself has NO consumer: `grep -rn
//     'FIRST_ANON_ID\|first_anon_id\|rts::constants' rust/` returned no
//     hits before this file existed, and nothing in this crate refers to
//     the constant (both depmap inbound edges point at other crates, which
//     is legal: glean-core -> nothing, glean-db/glean-client ->
//     glean-core).
//
// ---------------------------------------------------------------------------
// STEP-4 WIRING CONTRACT (rts/foreign.rs, repo.rs and write.rs precedents)
// ---------------------------------------------------------------------------
//
// glean-core has NO lib.rs and NO Cargo.toml — Step 4 owns the crate
// scaffold — and this crate's rts.rs declares NO child modules at all
// (grep-verified: its only `mod` is the INLINE `pub mod sys {` at
// rts.rs:207; not even `pub mod foreign;` hangs off it yet). The Step-4
// consolidation therefore owns two one-line additions, neither of which
// this unit creates or edits:
//
//     // crate root (lib.rs):            pub mod rts;
//     // rust/glean-core/src/rts.rs:     pub mod constants;
//
// With those in place this file is reachable as `crate::rts::constants`
// inside glean-core — the exact path the sibling contracts above assume —
// and as `glean_core::rts::constants` from glean-db/glean-client. This unit
// delivers rust/glean-core/src/rts/constants.rs only: it does not create
// lib.rs/Cargo.toml and does not edit rts.rs (there is no child declaration
// there to append to, unlike the `pub mod query;` case recorded in
// rts/foreign.rs's provenance note).
//
// ---------------------------------------------------------------------------
// COVERAGE AND MARKER TALLY
// ---------------------------------------------------------------------------
//
// Coverage (1/1): the module's single export `firstAnonId` has its Rust
// counterpart `FIRST_ANON_ID` below; the module has no unexported
// declarations to keep private.
//
// Marker tally (closed set — zero of every class, and the tally is spelled
// without the literal marker tokens so a grep of the marker set over this
// file returns zero, as the trailer claims):
//   * 0 port todos — nothing is deferred; the constant is complete.
//   * 0 performance deferrals — a `const` is already the compile-time form;
//     there is no fast version to defer to.
//   * 0 source-defect reproductions — the source has no defect to carry.
//   * 0 SAFETY blocks — no `unsafe`, no FFI, no pointer, no allocation.
//   * 0 inventory-bug-candidates — no inventory row governs the file.
//   * No tests added: RULE §4 / DECISIONS §4 (tests are not translated; the
//     judge is the referee) and a single-valued const has no behaviour to
//     re-express.

/// `firstAnonId` — "Fact IDs used for anonymous facts, see
/// Glean.Write.JSON" (source doc comment, Constants.hs:15), the exported
/// value `firstAnonId = 0x4000000000000000` (:17).
///
/// "50% of the positive Id range" (:17's trailing comment): 2^62, i.e. half
/// of the non-negative range `[0, 2^63)`. Anonymous ids are minted upward
/// from it, so the top half `[2^62, 2^63)` is their headroom; it is above
/// every id a caller hands out and (when remote references are enabled) above
/// the local db's floor `FIRST_ANON_ID / 2` = 2^61. Plain `i64` per the
/// source's `Int64` signature — the `Fid` wrapping belongs to the consumers
/// (see EXPORT MAPPING's TYPE CHOICE and SIBLING-UNIT CONTRACTS above).
pub const FIRST_ANON_ID: i64 = 0x4000_0000_0000_0000; // 50% of the positive Id range

// PORT STATUS: confidence=high todos=0
