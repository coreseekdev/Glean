// Copyright (c) Meta Platforms, Inc. and affiliates.
// All rights reserved.
//
// This source code is licensed under the BSD-style license found in the
// LICENSE file in the root directory of this source tree.

// Ported from: glean/db/Glean/Database/Write/Batch.hs (346 lines).
// Manifest unit: rust/glean-db/src/database/write/batch.rs
// (migration/manifest.tsv line 112, crate glean-db). RULE §4: one source
// file -> one target file; the manifest path is authoritative.
//
// WHAT THIS FILE IS: the CONSUMER half of the server-side write pipeline —
// the three exports of Batch.hs (`syncWriteDatabase`, the batch-shaped entry
// point; `syncWriteContentDatabase`, the tick-initialising wrapper;
// `writeDatabase`, the real body: materialize after the DB is confirmed open
// and writable, validate, then either take the write lock and rename+commit
// directly or fall into the de-duplicating path) plus the private
// `makeDefineOwnership` / `checkWritable` / `validateWriteContent` /
// `reallyWriteBatch` / `deDupBatch` / `withLookupCache` /
// `substDependencies` / `batchSize` / `tick`. The PRODUCER half is row 105's
// queue.rs; the writer thread that calls `writeContentIO` and hands the
// result here is row 116 (src/database/writes.rs).
//
// THE PROTOCOL THIS FILE OWNS (Batch.hs:226-251, the source's own comment):
// the storage commit runs OUTSIDE the write lock so the next batch can start
// renaming meanwhile, and the in-flight commit's `FactSet` is published in
// `wrCommit` so the next rename can de-duplicate against it. `reallyWriteBatch`
// therefore returns an ACTION (`IO (IO Subst)` in the source) rather than
// performing the commit itself.
//
// ---------------------------------------------------------------------------
// INVENTORY (RULE §5; migration/inventory*.tsv)
// ---------------------------------------------------------------------------
//
// The governing row (migration/inventory.tsv line 34, byte-identical to
// migration/inventory.stm.tsv line 26):
//
//   glean/db/Glean/Database/Write/Batch.hs | Writing reserve/commit |
//   wrNextId IORef fact-ID allocation + wrCommit TVar (Maybe (Fid, FactSet))
//   two-phase commit (Writing fields declared in Types.hs, covered by
//   inventory.tsv row 8) | STM_GROUP | struct Writing { Mutex<WriteState
//   { next_id: Fid, pending: Option<(Fid, FactSet)> }> } — merge wrNextId +
//   wrCommit into ONE lock: source reads wrCommit and conditionally writes
//   it in a single txn (Batch.hs:237-245), then bumps wrNextId separately
//   (249) — but finish (Finish.hs:83 odbWriting=Nothing) and the
//   commit-check must not interleave. LOCK ORDER: DB lifecycle lock ->
//   Writing lock (Close.hs:49 reads wrCommit under db decision).
//   Batch.hs:187/267 readTVarIO wrCommit = non-blocking peek -> try_lock or
//   a mirrored AtomicBool flag. Batch.hs:181/272 readIORef wrNextId under
//   the same lock | Batch.hs:181 readIORef wrNextId; :187 readTVarIO
//   wrCommit; :237-245 atomically readTVar wrCommit + writeTVar wrCommit
//   (Just (next_id, facts)) if None; :245-249 writeTVar wrCommit Nothing +
//   atomicWriteIORef wrNextId new_next_id; :267-272 read wrCommit/wrNextId
//   for response. Finish.hs:40-99 finishWriting txn ... | confirmed
//
// The three STM sites the row's evidence names are also their own rows
// (migration/inventory.sites.tsv:332-334):
//
//   332  stm  .../Write/Batch.hs  101  STM transaction group
//        meta <- atomically $ Catalog.readMeta (envCatalog env) repo
//   333  stm  .../Write/Batch.hs  237  STM transaction group
//        atomically $ do
//   334  stm  .../Write/Batch.hs  245  STM transaction group
//        do atomically $ writeTVar (wrCommit writing) Nothing
//
// Disposition, clause by clause:
//
//   * "merge wrNextId + wrCommit into ONE lock" — FOLLOWED, and the lock
//     itself is row 104's (types.rs:1105-1149: `Writing.wr_state:
//     Mutex<WriteState>` with `wr_next_id`/`wr_commit`). This unit consumes
//     that shape unchanged; it adds no state. The row's `next_id`/`pending`
//     field names are the shipped `wr_next_id`/`wr_commit` (types.rs's
//     naming-only divergence note, types.rs:150-160).
//   * "then bumps wrNextId separately (249)" — FOLLOWED WITH A MERGE STEP:
//     the store of `wr_commit` (Batch.hs:237-245) and the `wrNextId` bump
//     (Batch.hs:249) happen in ONE hold of `wr_state` here (see
//     [`store_commit`]). The row's own target is one `Mutex<WriteState>`;
//     the source's two separate writes become one atomic step. Observable
//     difference: none — `wrNextId` is only read by the two peeks the row
//     names (:181/:272) and by nothing else.
//   * "LOCK ORDER: DB lifecycle lock -> Writing lock" — FOLLOWED, and
//     extended (see LOCK ORDER below): this file's only new edge is
//     `WR_LOCK -> ENV_ACTIVE -> DB -> WRITING`, which does not close a
//     cycle.
//   * "Batch.hs:187/267 readTVarIO wrCommit = non-blocking peek -> try_lock
//     or a mirrored AtomicBool flag" — DIVERGED, FLAGGED.
//     INVENTORY-BUG-CANDIDATE row 34: the port uses BLOCKING
//     `Mutex<WriteState>` acquisitions at both peeks (and holds the guard
//     across the rename, see [`with_base`]). Reasons: (a) a failed
//     `try_lock` cannot be treated as `None` — a commit in flight would be
//     silently ignored and `renameFacts` would allocate ids that collide
//     with the in-flight batch, which is exactly what `wr_commit` exists to
//     prevent (Batch.hs:226-231); (b) the de-duplicating rename must BORROW
//     the committing `FactSet` (`FactSet` is deliberately `!Send`/`!Sync`
//     and not `Clone`, fact_set.rs:395-424), so the guard has to be held
//     anyway; (c) a mirrored `AtomicBool` cannot protect the `FactSet`
//     payload. The cost is latency, not deadlock: every waiter's hold is
//     finite and the `wr_state` guard is NEVER held while `wr_lock` is
//     acquired (see LOCK ORDER).
//   * "Batch.hs:181/272 readIORef wrNextId under the same lock" — FOLLOWED:
//     both read `wr_next_id` under one `wr_state` hold and drop the guard
//     ([`really_write_batch`]'s `next_id`, [`de_dup_batch`]'s snapshot
//     boundary).
//   * The three STM-site rows are all inside row 34's transaction group and
//     need no separate handling: :101 is a Catalog read (RULEBOOK §2's STM
//     row -> `Catalog::read_meta`, catalog.rs:1522, which is its own
//     critical section); :237 and :245 are the `wr_state` store and clear
//     covered above. `:245`'s clear runs in [`CommitReleaseGuard::drop`].
//
// ---------------------------------------------------------------------------
// DEPENDENCY TRUTH (Batch.hs:15-57 import line -> shipped Rust path)
// ---------------------------------------------------------------------------
//
//   Batch.hs:15 Control.Exception (bracket/finally)
//     -> std RAII: [`CommitReleaseGuard`] is the `finally` of Batch.hs:244-246
//        (a Drop guard, so it also runs when `commit` panics — see BUG rule
//        note below); `bracket` (:273-296) is an owned `FactSet` whose drop
//        is made explicit at the end of the body (`drop(deduped_facts)`).
//   :16 Control.Monad.Extra (forM_, ifM-style guards)
//     -> `if let` / `Option::map` / plain iteration.
//   :17 Control.Trace (traceMsg)
//     -> crate::database::config::trace_msg — implemented by THIS unit
//        (config.rs:411-570's Tracer image: `Tracer` config.rs:486,
//        `ExitCase` :440, `EndTrace` :460, `trace_msg` :559; see
//        SIBLING-UNIT CONTRACTS).
//   :18 Data.ByteString (BS.length)
//     -> `<glean_thrift::Batch>::facts: Vec<u8>` + `len()` ([`batch_size`]).
//   :19-20 Data.HashMap.Strict (HashMap, HashMap.null/toList)
//     -> `std::collections::HashMap` (`is_empty`/iteration);
//        `Thrift.batch_owned`/`batch_dependencies` are the generated maps.
//   :21 Data.Default (def)
//     -> glean_core::rts::foreign::define::DefineFlags::default()
//        (define.rs:405-411: trust_refs = false, ignore_redef = false).
//   :22 Data.Int (Int64) -> i64 (the thrift `Id`; glean.thrift:31).
//   :23 Data.IORef (readIORef/atomicWriteIORef)
//     -> the row-34 `wr_state` lock (types.rs:1105-1149), not an IORef.
//   :24 Data.Maybe (isNothing/forM) -> `Option`.
//   :25 Data.Word (Word64) -> u64.
//   :27 Util.Control.Exception (logExceptions)
//     -> [`log_exceptions`] + glean_util::log::log_error (the pinned direct
//        form; DECISIONS 2026-10-18, queue.rs:328-330 precedent).
//   :28 Util.STM (atomically/retry)
//     -> RULEBOOK §2's STM row: `Mutex<WriteState>` + the `wr_state_changed`
//        Condvar pair added to types.rs by this unit (the retry image).
//   :30 Glean.Database.Catalog as Catalog (readMeta)
//     -> crate::database::catalog::Catalog::read_meta (catalog.rs:1522).
//   :31 Glean.Database.Open (readDatabase, OpenDB, updateLookupCacheStats)
//     -> crate::database::open::{read_database (open.rs:1321),
//        read_database_with_db (this unit's seam, open.rs),
//        update_lookup_cache_stats (open.rs:2486)}; `OpenDB` from types.rs.
//   :32 Glean.Database.Exception (dbError)
//     -> crate::database::exception::{db_error, DbError} (exception.rs:201,
//        :261).
//   :33 Glean.Database.Meta (isACLEnabled)
//     -> crate::database::meta::is_acl_enabled (meta.rs:968-970).
//   :34 Glean.Database.Repo (inRepo)
//     -> crate::database::repo::in_repo (repo.rs:139-141).
//   :35 Glean.Database.Storage as Storage
//        (WriteLock, addOwnership, addDefineOwnership, commit)
//     -> crate::database::storage::{WriteLock, AxiomOwnership, DatabaseOps}
//        (storage.rs:492 alias, :497 token, :592 commit, :595-599
//        add_ownership, :643-647 add_define_ownership; the methods are
//        reached through `impl DatabaseOps for SomeDatabaseOps`,
//        types.rs:852).
//   :36 Glean.Database.Schema (schemaInventory)
//     -> `OpenDB.odb_schema: DbSchema` + `DbSchema.schema_inventory:
//        Inventory` (schema/types.rs:586).
//   :37 Glean.Database.Trace (GleanTrace(..), WriteTraceEvent(..))
//     -> crate::database::trace (trace.rs:120-145); the payload is built as
//        `GleanTrace::GleanTraceWrite(repo.clone(), event, value)`
//        (trace.rs:57-63 pins the owned `Repo`).
//   :38 Glean.Database.Types (Env, Writing, WriteContent, OpenDB)
//     -> crate::database::types (Env types.rs:1555, Writing types.rs:1105,
//        WriteContent types.rs:1266, OpenDB types.rs:1157, DB types.rs:1238).
//   :39 Glean.Database.Write.Queue (writeContentFromBatch)
//     -> crate::database::write::queue::write_content_from_batch
//        (queue.rs:952-957).
//   :40 Glean.FFI (release)
//     -> Rust ownership: `release = finalizeForeignPtr . unwrap`
//        (glean/hs/Glean/FFI.hs:84-85) is `drop` on the owned `FactSet`
//        (fact_set.rs:426-441 is `glean_factset_free`).
//   :41 Glean.Internal.Types as Thrift (Batch, FactDependencies)
//     -> glean_thrift (ASSUMED-IMPORT below).
//   :42 Glean.RTS.Foreign.Define (trustRefs)
//     -> `DefineFlags.trust_refs` (define.rs:389-408).
//   :43 Glean.RTS.Foreign.FactSet as FactSet
//        (renameFacts, factCount, serialize, firstFreeId)
//     -> glean_core::rts::foreign::fact_set::{rename_facts
//        (fact_set.rs:939-948), FactSet::{fact_count (:578),
//        serialize (:725), first_free_id (:641), Drop (:426)}.
//   :44 Glean.RTS.Foreign.Lookup (Lookup, withCanLookup)
//     -> glean_core::rts::foreign::lookup::{Lookup, with_can_lookup
//        (lookup.rs:246-252)}.
//   :45 qualified Glean.RTS.Foreign.Lookup (withSnapshot)
//     -> lookup::with_snapshot (lookup.rs:201-227).
//   :46 Glean.RTS.Foreign.LookupCache (withCache, FIFO)
//     -> lookup_cache::{with_cache (lookup_cache.rs:379-419),
//        ReplacementPolicy::Fifo (lookup_cache.rs:269-275)}.
//   :47 Glean.RTS.Foreign.Ownership
//        (newDefineOwnership, addDerivedOwners, substDefineOwnership)
//     -> ownership::{new_define_ownership (ownership.rs:689-708),
//        add_derived_owners (ownership.rs:726-…), subst_define_ownership
//        (ownership.rs:711-719)}; `DefineOwnership` ownership.rs:440-466.
//   :48 Glean.RTS.Foreign.Stacked (stacked) -> stacked.rs:145-148.
//   :49-50 Glean.RTS.Foreign.Subst (Subst, unsafeSubstIntervalsAndRelease,
//        substVector, `<>` = Semigroup composition)
//     -> subst::{Subst, unsafe_subst_intervals_and_release (subst.rs:544),
//        subst_vector (subst.rs:472), compose (subst.rs:399)} — `<>` is the
//        explicit `compose` method (subst.rs:388-398, inventory row 74).
//   :51 Glean.RTS.Types (Pid(..), Fid(..))
//     -> glean_core::rts::types::{Fid(pub i64) (:155), Pid(pub i64) (:122)}.
//   :52-53 Glean.Types (Repo) / qualified as Thrift
//     -> glean_thrift::{Repo, Batch, FactDependencies, Exception}.
//   :54 Glean.Util.Metric (beginTick, endTick, Point, Tick)
//     -> glean_util::util::metric::{begin_tick (:328), end_tick (:336),
//        Point (:322), Tick (:292)}.
//   :55 Glean.Util.Mutex (withMutexSafe, tryWithMutexSafe)
//     -> `std::sync::Mutex`: blocking `lock` ([`lock`]) and `try_lock`
//        (Mutex.hs:22-23 `withMutex` / :25-26 `withMutexSafe`; :31-36
//        `tryWithMutex` / :38-39 `tryWithMutexSafe` = a `tryTake` bracket
//        whose failure is `Nothing`).
//   :56 Glean.Util.Vector (unsafeCoerceVector) -> [`as_fids`] (PERF note).
//   :57 Glean.Write.Stats as Stats -> glean_core::write::stats (bump,
//        tick, the eight Bump constants: write/stats.rs:564-620).
//
// ---------------------------------------------------------------------------
// ASSUMED IMPORTS (RULE §4 B4 — sketched elsewhere, consumed here)
// ---------------------------------------------------------------------------
//
//   * `glean_thrift::{Batch, FactDependencies, Exception, Repo}` —
//     generated by build.rs from glean/if/glean.thrift, never hand-written
//     (RULE §1 thrift row / A10). The shapes this file leans on:
//       Batch           glean.thrift:159-214 —
//                       `first_id: Id`, `count: i64`, `facts: Vec<u8>`,
//                       `ids: Option<Vec<i64>>`, `owned:
//                       HashMap<Vec<u8>, Vec<i64>>` (glue for
//                       `map<UnitName, listOfIds>`; UnitName = bytestring,
//                       glean.thrift:74), `dependencies:
//                       HashMap<i64, Vec<FactDependencies>>`,
//                       `schema_id: Option<SchemaId>`.
//                       Field spellings pinned by fact_set.rs:181-197 and
//                       define.rs:208-226 (the first sketches).
//       FactDependencies glean.thrift:153-156 —
//                       `{ facts: Vec<i64>, dependencies: Vec<i64> }`
//                       (pinned at ownership.rs:266, which takes the type
//                       this file passes).
//       Exception        glean.thrift:225-227 — `{ message: String }`,
//                       carrying Display + std::error::Error + Send + Sync +
//                       'static (Step-4 generator obligations pinned by
//                       batch_location.rs:66-69; the Send/Sync/'static leg
//                       is queue.rs:239-248's extension, re-cross-referenced
//                       here because [`thrift_exception`] boxes it).
//       Repo             glean.thrift:106-109 — `{ name: String, hash:
//                       String }` (repo.rs:45-47, row 51).
//   * `glean_util::log::log_error(impl FnOnce() -> String)` — the pinned
//     direct final-call-site form (DECISIONS 2026-10-18; the log module has
//     no manifest unit and is an assumed seam for now, queue.rs:327-330 +
//     write/stats.rs:154-160 are the shipped consumers).
//   * `Control.Trace` (Tracer/traceMsg/ExitCase) — external hsthrift
//     (hsthrift/common/util/Control/Trace/Core.hs:44-50, :52-70), NO
//     manifest unit. Its Rust image lives in database/config.rs
//     (config.rs:391-570); this file consumes `trace_msg` only. See the
//     SIBLING-UNIT CONTRACTS entry and config.rs's DIVERGENCES for the
//     erased-success-payload decision.
//
// ---------------------------------------------------------------------------
// SIBLING-UNIT CONTRACTS (the exact sibling APIs this file calls)
// ---------------------------------------------------------------------------
//
//   * crate::database::open (row 111, SHIPPED): `OpenError` (open.rs:597)
//     with `From<CatalogError>` (:644), `From<DbError>` (:653),
//     `From<FfiError>` (:660); `read_database` (:1321); `OpenDB` accessors;
//     `update_lookup_cache_stats` (:2486). THREE SEAMS THIS UNIT OPENED, all
//     additive and documented at their sites in open.rs:
//       (a) `read_database_with_db` — `read_database` hands the callback
//           `(&OpenDB, &Lookup)` only, but Batch.hs:137-138 needs
//           `odbWriting` (row 26 moved it behind the DB lock,
//           types.rs:1218-1232). The seam exposes the `Arc<DB>` inside the
//           SAME `readDatabase` bracket (one acquire/release, one lookup
//           stack); the `check_writable` clone is a second `db_lifecycle`
//           hold, because `with_open_database` releases that lock before the
//           action. NARROW DIVERGENCE (row-26 consequence, documented at
//           the seam): the source's single STM read snapshots `odbWriting`;
//           a concurrent `Finish` clearing it between the port's open
//           snapshot and the clone is seen as read-only here. Splitting the
//           check from the read would widen the window to the whole
//           materialize/validate prefix, so the check stays adjacent to the
//           acquire.
//       (b) `impl From<DefineBatchError> for OpenError` — required so
//           `FactSet::rename_facts::<OpenError>` (fact_set.rs:939, whose
//           `E: From<FfiError> + From<DefineBatchError>` bound is
//           load-bearing) can be instantiated with this module's single
//           error channel.
//     Nothing else in open.rs changes; the third seam this unit needed is a
//     FIELD, the `types.rs` Condvar below.
//   * crate::database::types (row 104, SHIPPED): `Env` fields `env_catalog`,
//     `env_mock_writes`, `env_stats`, `env_tracer` (types.rs:1555-1730);
//     `WriteContent { write_batch, write_ownership }` (:1266-1273);
//     `Writing { wr_lock: Mutex<WriteLock<()>>, wr_state: Mutex<WriteState>,
//     wr_state_changed: Condvar, wr_lookup_cache,
//     wr_lookup_cache_anchor_name, wr_queue }` (:1105-1130);
//     `WriteState { wr_next_id: Fid, wr_commit: Option<(Fid, FactSet)> }`
//     (:1142-1149); `DbLifecycle::odb_writing: Option<Arc<Writing>>`
//     (:1231); `DB { db_repo, db_lifecycle }` (:1238-1244). This unit
//     extended `Writing` with the Rust-only `wr_state_changed: Condvar`
//     companion (the RULEBOOK §2 STM-retry image, documented there).
//   * crate::database::config (row 85, SHIPPED): `Tracer<A>`,
//     `Tracer::combine`, `Tracer::default`, and (this unit) `trace_msg` +
//     `ExitCase` + `EndTrace` + the trace half of `Tracer`.
//   * crate::database::trace (row 73): `GleanTrace::GleanTraceWrite`,
//     `WriteTraceEvent::{WriteTraceInput, WriteTraceRename, WriteTraceCommit}`.
//   * crate::database::storage (row 58): `AxiomOwnership =
//     HashMap<Vec<u8>, Vec<Fid>>` (storage.rs:492), `WriteLock<W>(pub W)`
//     (:497), `DatabaseOps::{commit, add_ownership, add_define_ownership}`
//     (:592-647).
//   * crate::database::schema::types (row 89): `DbSchema.schema_inventory:
//     Inventory` (schema/types.rs:586) — the `&Inventory` argument of
//     `rename_facts`.
//   * crate::database::meta (row 48): `is_acl_enabled(&DatabaseProperties)
//     -> bool` (meta.rs:968).
//   * crate::database::catalog (row 54): `Catalog::read_meta(&Repo) ->
//     Result<Meta, CatalogError>` (catalog.rs:1522); `Meta.meta_properties`
//     / `Meta.meta_axiom_complete` (meta.rs:255-258, crate::internal::types).
//   * crate::database::write::queue (row 105): `write_content_from_batch`
//     (queue.rs:952).
//   * crate::database::exception (row 53): `db_error`, `DbError`.
//   * crate::database::repo (row 52): `in_repo`.
//   * glean-core: `FactSet`, `rename_facts`, `DefineFlags`, `Lookup`,
//     `with_can_lookup`, `with_snapshot`, `LookupCache`, `with_cache`,
//     `ReplacementPolicy`, `Subst`, `Subst::{compose, subst_vector,
//     unsafe_subst_intervals_and_release}`, `FactSet::{fact_count,
//     serialize, first_free_id}`, `Ownership` helpers, `Fid`, `Pid`.
//   * glean-util: `util::metric::{begin_tick, end_tick, Point, Tick}`;
//     `log::log_error` (assumed seam above).
//   * glean-core write stats: `stats::{bump, tick, Bump}` and the six Bump
//     constants this file bumps (write/stats.rs:564-620).
//
// ---------------------------------------------------------------------------
// LOCK ORDER (extends types.rs's TOTAL LOCK ORDER, types.rs:443-455)
// ---------------------------------------------------------------------------
//
//   WR_LOCK (Writing.wr_lock) -> ENV_ACTIVE -> DB -> WRITING (wr_state)
//   -> OWNERSHIP
//
//   * WR_LOCK is the OUTERMOST level this file introduces. Its holders run
//     [`really_write_batch`], which nests `read_database` (via
//     [`make_define_ownership`], Batch.hs:216/:81) and therefore does take
//     ENV_ACTIVE -> DB while holding WR_LOCK. Nothing anywhere takes WR_LOCK
//     while holding ENV_ACTIVE, DB or WRITING, so the extended order is
//     acyclic: [`de_dup_batch`] takes WR_LOCK with no guard held, and
//     [`CommitReleaseGuard`] takes WR_LOCK only after its WRITING guard has
//     been dropped.
//   * The `wr_state` guard is held across the rename ([`with_base`], the
//     `FactSet` borrow) and across the storage commit (the `&FactSet`
//     borrow in the returned continuation). Both holds take NO other lock,
//     in particular never WR_LOCK.
//   * NEVER hold the `wr_state` guard while acquiring WR_LOCK. The commit
//     cleanup must drop the state guard before re-taking WR_LOCK: the next
//     batch holds WR_LOCK and waits on WRITING (its `retry`), so the reverse
//     nesting deadlocks. [`CommitReleaseGuard::drop`] is written in exactly
//     that order (clear under `wr_state`, drop the guard, then WR_LOCK).
//   * DB -> OWNERSHIP is types.rs's existing edge; [`make_define_ownership`]
//     clones the `Arc<Ownership>` out of `odb_ownership` and drops the guard
//     before any FFI call (types.rs:428-436's SHARED HANDLES rule).
//
// ---------------------------------------------------------------------------
// TRANSLATION NOTES
// ---------------------------------------------------------------------------
//
//   * `IO (IO Subst)` (Batch.hs:170) -> `Result<Commit<'a>, OpenError>` with
//     `Commit<'a> = Box<dyn FnOnce() -> Result<Subst, OpenError> + 'a>`. The
//     continuation BORROWS (env, repo, odb handle, writing) because the
//     source's continuation closes over the same shared records; it is run
//     by the caller immediately ([`write_database`], [`de_dup_batch`]), so a
//     borrow-scoped box is enough (`+ 'a`).
//   * `release facts` (Batch.hs:234/:246/:286) -> `drop(FactSet)`
//     (fact_set.rs:426-441, `glean_factset_free`).
//   * `unsafeCoerceVector` (Util/Vector.hs) is a zero-cost `Vector Int64` /
//     `Vector Fid` pun; Rust maps element-wise in [`as_fids`] (PERF note
//     there).
//   * `def { trustRefs = deduped }` (Batch.hs:198) -> `DefineFlags {
//     trust_refs: deduped, ignore_redef: false }`; plain `def`
//     (Batch.hs:284) -> `DefineFlags::default()` (define.rs:405-411).
//   * The Haskell's `HashMap.toList` iteration order is unspecified and so
//     is the Rust `HashMap` iteration in [`make_define_ownership`]: no
//     observable requirement exists (each predicate's owners are added
//     independently).
//   * `logExceptions` (Util.Control.Exception:147-149) catches only the
//     SYNCHRONOUS exception channel (`onSomeException`); the Rust image
//     ([`log_exceptions`]) covers the `Result` channel only. Rust panics are
//     NOT caught and converted here — there is no `catch_unwind` in this
//     module (the writer's tryAll image, row 116, is where a panic becomes a
//     job failure).
//   * SOURCE ASYMMETRY PRESERVED: in `reallyWriteBatch` the "commit error: "
//     wrapper (Batch.hs:200) covers the BLOCK that builds the continuation,
//     not the continuation itself — a `Storage.commit` failure in the direct
//     path escapes unlogged at this level and surfaces to the caller. In
//     `deDupBatch` the continuation is INSIDE the "dedup error: " wrapper
//     (Batch.hs:316-317), so the same failure IS logged there. Both are
//     reproduced as written; no cleanup is attempted (a fix would be a
//     flagged post-parity change).
//   * `Purity note`: `Point`/`Tick`/`Bump` arithmetic is not repeated here;
//     [`tick`] is Batch.hs:342-346 verbatim.
//
// ---------------------------------------------------------------------------
// DIVERGENCES (deliberate; each flagged at its site)
// ---------------------------------------------------------------------------
//
//   1. Blocking `wr_state` acquisitions where the source peeked
//      (`readTVarIO`/`readIORef`) — the row-34 inventory flag, argued in the
//      INVENTORY block above and at [`with_base`] / [`de_dup_batch`].
//   2. `wr_commit` store + `wr_next_id` bump in ONE hold (row 34's merge);
//      the source writes them in two steps (Batch.hs:241, :249).
//   3. The materializer's failure channel is explicit: `FnOnce() ->
//      Result<WriteContent, OpenError>` (the source's `IO WriteContent`
//      throws). The pinned `WriteJob.write_content_io` image
//      (types.rs:1291) is infallible, so row 116's writer wraps it
//      (`|| Ok((job.write_content_io)())`); the queue's interim
//      `panic_any` protocol for the materializer (queue.rs:557-572) is
//      unchanged and lives on the queue side.
//   4. `thrift::Exception` boxed into `OpenError::Other` ([`thrift_exception`])
//      — the source's `throwIO $ Thrift.Exception` is one of the
//      `SomeException` children `OpenError::Other` models (open.rs:608-610).
//   5. [`as_fids`] copies where the source punned (PERF).
//   6. The mock-mode use-after-free (BUG, [`really_write_batch`]).
//   7. The commit holds `wr_state` across `Storage::commit` so the
//      unclonable `&FactSet` stays published; the source's rename/commit
//      overlap (Batch.hs:226-231) is therefore lost (PERF at that site; the
//      fast version stores an `Arc<FactSet>`, a row-34/types.rs change).
//
// ---------------------------------------------------------------------------
// EXPORT MAPPING (Batch.hs:9-13 -> this file)
// ---------------------------------------------------------------------------
//
//   syncWriteDatabase          -> pub fn sync_write_database
//   syncWriteContentDatabase   -> pub fn sync_write_content_database
//   writeDatabase              -> pub fn write_database
//
// NOT exported in the source, hence private here: makeDefineOwnership ->
// make_define_ownership, checkWritable -> check_writable, validateWriteContent
// -> validate_write_content, reallyWriteBatch -> really_write_batch,
// deDupBatch -> de_dup_batch, withLookupCache -> with_lookup_cache,
// substDependencies -> subst_dependencies, batchSize -> batch_size, tick ->
// tick. Rust-only private helpers (no source counterpart, each documented at
// its definition): `lock`, `Commit`, `CommitReleaseGuard`, `store_commit`,
// `commit_ownership`, `with_base`, `as_fids`, `subst_ids`,
// `subst_owned_intervals`, `subst_owned`, `subst_owned_batch`,
// `subst_dependencies_map`, `log_exceptions`, `thrift_exception`.
//
// MARKERS: zero port todos; one source-defect reproduction (the mock-mode
// use-after-free at the `env_mock_writes` branch of [`really_write_batch`],
// reproduced as a corrected next-id and flagged for the record); two
// performance deferrals (the `unsafeCoerceVector` pun in [`as_fids`], and the
// lost rename/commit overlap from holding `wr_state` across the storage
// commit); one inventory-bug candidate, recorded at three sites (the
// INVENTORY disposition above, [`with_base`] and [`de_dup_batch`] — one flag
// line per occurrence, all for row 34's non-blocking-peek clause); zero
// SAFETY notes (no `unsafe` in this file — every FFI handle is used through a
// safe glean-core API).

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::{Arc, MutexGuard, PoisonError, TryLockError};

use glean_core::rts::foreign::define::DefineFlags;
use glean_core::rts::foreign::fact_set::{rename_facts, FactSet};
use glean_core::rts::foreign::lookup::{with_can_lookup, with_snapshot, Lookup};
use glean_core::rts::foreign::lookup_cache::{with_cache, ReplacementPolicy};
use glean_core::rts::foreign::ownership::{
    add_derived_owners, new_define_ownership, subst_define_ownership, DefineOwnership,
};
use glean_core::rts::foreign::stacked::stacked;
use glean_core::rts::foreign::subst::Subst;
use glean_core::rts::types::{Fid, Pid};
use glean_core::write::stats::{
    self, Bump, COMMIT_THROUGHPUT, MUTATOR_DEDUPED_THROUGHPUT, MUTATOR_DUP_THROUGHPUT,
    MUTATOR_INPUT, MUTATOR_LATENCY, MUTATOR_THROUGHPUT, RENAME_THROUGHPUT,
};
use glean_thrift as thrift;
use glean_util::log::log_error;
use glean_util::util::metric::{begin_tick, end_tick, Point, Tick};

use crate::database::config::trace_msg;
use crate::database::exception::db_error;
use crate::database::meta::is_acl_enabled;
use crate::database::open::{
    read_database, read_database_with_db, update_lookup_cache_stats, OpenError,
};
use crate::database::repo::in_repo;
use crate::database::storage::{AxiomOwnership, DatabaseOps, WriteLock};
use crate::database::trace::{GleanTrace, WriteTraceEvent};
use crate::database::types::{DB, Env, OpenDB, WriteContent, Writing};
use crate::database::write::queue::write_content_from_batch;

/// The crate's poison policy (open.rs:561-568, catalog.rs:252-254): a
/// poisoned lock still exposes its data; recover rather than propagate.
fn lock<T>(m: &std::sync::Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The action `reallyWriteBatch` returns (Batch.hs:170 `IO (IO Subst)`).
///
/// The source's outer `IO` is this `Result`: the continuation is built under
/// the write lock and run after it is released (Batch.hs:226-231/:250-251).
/// `'a` is the borrow scope of the records the continuation closes over
/// (`env`, `repo`, `odb`, `writing`) — it never outlives the caller's frame.
type Commit<'a> = Box<dyn FnOnce() -> Result<Subst, OpenError> + 'a>;

// ---------------------------------------------------------------------------
// The three exports (Batch.hs:59-70, :123-157)
// ---------------------------------------------------------------------------

/// 'syncWriteDatabase' (Batch.hs:59-65) — `syncWriteContentDatabase env repo
/// (writeContentFromBatch batch)`.
pub fn sync_write_database(
    env: &Env,
    repo: &thrift::Repo,
    batch: thrift::Batch,
) -> Result<Subst, OpenError> {
    sync_write_content_database(env, repo, write_content_from_batch(batch))
}

/// 'syncWriteContentDatabase' (Batch.hs:67-70) — `tick <- beginTick 1;
/// writeDatabase env repo (pure content) tick`.
///
/// `pure content` is the total materializer `|| Ok(content)`. The source's
/// local `tick` shadows the module function of the same name (Batch.hs:69
/// binding vs :342 definition); the port names the binding `point` to keep
/// both visible.
pub fn sync_write_content_database(
    env: &Env,
    repo: &thrift::Repo,
    content: WriteContent,
) -> Result<Subst, OpenError> {
    let point = begin_tick(1);
    write_database(env, repo, || Ok(content), point)
}

/// 'writeDatabase' (Batch.hs:123-157) — "Write a batch of facts to the
/// database, returning a substitution".
///
/// The materializer doc (Batch.hs:128-132) is the ordering contract the port
/// keeps: `readDatabase` first, so a queued write to a DB that was deleted
/// before it was dequeued fails fast in `readDatabase`
/// (`OpenError::UnknownDatabase`) without paying the materialization cost.
///
/// The materializer is `FnOnce` (the source's `IO WriteContent` runs once)
/// but `read_database_with_db`'s callback is `Fn`, so it is parked in a
/// `RefCell<Option<_>>` and taken once inside — `readDatabase` runs its
/// action exactly once per call (it is a bracket, `with_open_database` +
/// `with_open_db_lookup`, neither of which retries the action).
pub fn write_database<F>(
    env: &Env,
    repo: &thrift::Repo,
    materialize_content: F,
    latency: Point,
) -> Result<Subst, OpenError>
where
    F: FnOnce() -> Result<WriteContent, OpenError>,
{
    let materialize = RefCell::new(Some(materialize_content));
    read_database_with_db(env, repo, |db, odb, lookup| {
        // `writing <- checkWritable repo odb` (:137).
        let writing = check_writable(repo, db)?;
        // `content@WriteContent{..} <- materializeContent` (:138).
        let materialize_content = materialize
            .take()
            .expect("readDatabase runs its action exactly once");
        let content = materialize_content()?;
        // `validateWriteContent env repo content` (:139).
        validate_write_content(env, repo, &content)?;
        // `Stats.bump (envStats env) Stats.mutatorLatency =<< endTick latency`
        // (:140) — the `=<<` order: `endTick` first, then the bump.
        stats::bump(&env.env_stats, &MUTATOR_LATENCY, &end_tick(latency));
        // `let !size = batchSize writeBatch` (:141).
        let size = batch_size(&content.write_batch);

        // `tick env repo WriteTraceInput Stats.mutatorInput size $ do ...`
        // (:143-157).
        tick(
            env,
            repo,
            WriteTraceEvent::WriteTraceInput,
            &MUTATOR_INPUT,
            size,
            || {
                let WriteContent {
                    write_batch,
                    write_ownership,
                } = content;
                // `tryWithMutexSafe (wrLock writing)` (:148; Mutex.hs:31-39:
                // a failed TRY-TAKE is the `Nothing` that selects the dedup
                // path — it never blocks and never waits).
                let held = match writing.wr_lock.try_lock() {
                    Ok(guard) => Some(guard),
                    // "Somebody is already writing to the DB" (:155).
                    Err(TryLockError::WouldBlock) => None,
                    // The house poison policy: a poisoned lock still exposes
                    // its data (open.rs:561-568).
                    Err(TryLockError::Poisoned(poisoned)) => Some(poisoned.into_inner()),
                };
                let commit: Commit<'_> = match held {
                    Some(guard) => {
                        // The rename + ownership + `wr_commit` store run under
                        // the write lock; the returned continuation runs AFTER
                        // it is released (:226-231).
                        let commit = really_write_batch(
                            env,
                            repo,
                            odb,
                            &guard,
                            lookup,
                            &writing,
                            size,
                            false,
                            write_batch,
                            write_ownership,
                        )?;
                        drop(guard);
                        commit
                    }
                    None => {
                        // `deDupBatch env repo odb lookup writing size
                        // writeBatch writeOwnership` (:156-157).
                        return de_dup_batch(
                            env,
                            repo,
                            odb,
                            lookup,
                            &writing,
                            size,
                            write_batch,
                            write_ownership,
                        );
                    }
                };
                // `case r of Just cont -> cont` (:152-153).
                commit()
            },
        )
    })
}

// ---------------------------------------------------------------------------
// Private helpers, in source order (Batch.hs:72-121)
// ---------------------------------------------------------------------------

/// 'makeDefineOwnership' (Batch.hs:72-87) — build the derived-owners batch
/// for `next_id`, `Nothing` when there is nothing to do or no ownership
/// object.
///
/// `readDatabase env repo $ \odb lookup -> ...` (:81) really does nest a
/// fresh `readDatabase` here (the caller already holds WR_LOCK, and
/// `read_database` acquires ENV_ACTIVE -> DB; see LOCK ORDER).
///
/// `readTVarIO (odbOwnership odb)` (:82) -> the `Arc` clone under the
/// `odb_ownership` mutex with the guard DROPPED before any FFI call
/// (types.rs:428-436's SHARED HANDLES rule; DB -> OWNERSHIP is that edge).
/// `forM maybeOwnership` returns `Nothing` when the DB has no ownership
/// object (a read-only/lazy DB), which is the `Ok(None)` arm below.
fn make_define_ownership(
    env: &Env,
    repo: &thrift::Repo,
    next_id: Fid,
    deps: &HashMap<i64, Vec<thrift::FactDependencies>>,
) -> Result<Option<DefineOwnership>, OpenError> {
    // `| HashMap.null deps = return Nothing` (:79).
    if deps.is_empty() {
        return Ok(None);
    }
    read_database(env, repo, |odb, lookup| {
        let maybe_ownership = { lock(&odb.odb_ownership).clone() };
        let Some(ownership) = maybe_ownership else {
            return Ok(None);
        };
        // `define <- Ownership.newDefineOwnership ownership nextId` (:84).
        let define = new_define_ownership(&ownership, next_id)?;
        // `forM_ (HashMap.toList deps) $ \(pid, ownerMap) ->
        //    Ownership.addDerivedOwners lookup define (Pid pid) ownerMap`
        // (:85-86).
        for (pid, owner_map) in deps {
            add_derived_owners(lookup, &define, Pid(*pid), owner_map)?;
        }
        Ok(Some(define))
    })
}

/// 'checkWritable' (Batch.hs:89-93) — `case odbWriting of Nothing -> dbError
/// repo "can't write to a read only database"; Just writing -> return
/// writing`.
///
/// `odbWriting` moved into `DbLifecycle` (row 26, types.rs:1218-1232), so the
/// read is one DB-lock hold; the `Arc<Writing>` clone outlives it (the same
/// shape as `with_writable_database`, open.rs:1300-1312). The message keeps
/// the source's spelling — "read only", NOT the "read-only" of
/// Open.hs:210.
fn check_writable(repo: &thrift::Repo, db: &DB) -> Result<Arc<Writing>, OpenError> {
    let writing = { lock(&db.db_lifecycle).odb_writing.clone() };
    match writing {
        Some(writing) => Ok(writing),
        None => db_error(repo, "can't write to a read only database").map_err(OpenError::from),
    }
}

/// `Thrift.Exception { message }` as the crate's exception channel
/// (Batch.hs:105-106, :111-112, :119-121).
///
/// The source throws the generated exception directly; `OpenError::Other` is
/// the `SomeException` leg that models it (open.rs:608-610), and the boxed
/// conversion needs `thrift::Exception: std::error::Error + Send + Sync`
/// (the ASSUMED-IMPORT pin, batch_location.rs:66-69 / queue.rs:239-248).
fn thrift_exception(message: &str) -> OpenError {
    OpenError::Other(Box::new(thrift::Exception {
        message: message.to_string(),
    }))
}

/// 'validateWriteContent' (Batch.hs:95-122) — "Enforce phase constraints on
/// ownership fields and reject non-empty ACL writes that provide no explicit,
/// computed, or dependency-based ownership."
///
/// Order and text are the source's, byte for byte:
///   1. `not (HashMap.null batch_owned) && metaAxiomComplete meta`
///      -> "Attempting to write facts with ownership after 'glean complete'"
///      (:103-106);
///   2. `not (HashMap.null batch_dependencies) && not (metaAxiomComplete
///      meta)` -> "Attempting to write facts with dependencies before
///      'glean complete'" (:107-112) — the source's own TODO at :108-109
///      ("enforce that not only the axiom predicates be complete but that
///      every predicate depended upon be complete") is NOT ported as a
///      marker because it is a comment on missing validation, not a
///      translation unknown;
///   3. `dbAclEnabled && batch_count > 0 && not hasOwnership` -> the
///      concatenated ACL message (:118-121).
///
/// `meta <- atomically $ Catalog.readMeta (envCatalog env) repo` (:101) is
/// the shipped `Catalog::read_meta` (catalog.rs:1522), which takes the
/// catalog's own lock — the row-34 sites table's row 332.
fn validate_write_content(
    env: &Env,
    repo: &thrift::Repo,
    content: &WriteContent,
) -> Result<(), OpenError> {
    // `meta <- atomically $ Catalog.readMeta (envCatalog env) repo` (:101).
    let meta = env.env_catalog.read_meta(repo)?;
    // `let dbAclEnabled = isACLEnabled (metaProperties meta)` (:102).
    let db_acl_enabled = is_acl_enabled(&meta.meta_properties);
    if !content.write_batch.owned.is_empty() && meta.meta_axiom_complete {
        return Err(thrift_exception(
            "Attempting to write facts with ownership after 'glean complete'",
        ));
    }
    if !content.write_batch.dependencies.is_empty() && !meta.meta_axiom_complete {
        return Err(thrift_exception(
            "Attempting to write facts with dependencies before 'glean complete'",
        ));
    }
    // `let hasOwnership = not (HashMap.null batch_owned) || isJust
    // writeOwnership || not (HashMap.null batch_dependencies)` (:114-117).
    let has_ownership = !content.write_batch.owned.is_empty()
        || content.write_ownership.is_some()
        || !content.write_batch.dependencies.is_empty();
    if db_acl_enabled && content.write_batch.count > 0 && !has_ownership {
        return Err(thrift_exception(
            "ACLs are enabled for this database but batch contains no ownership \
             data. Indexer must be run with --ownership to emit ownership \
             information.",
        ));
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// reallyWriteBatch (Batch.hs:159-251)
// ---------------------------------------------------------------------------

/// 'reallyWriteBatch' (Batch.hs:159-251) — rename, take ownership, publish
/// the in-flight `FactSet` in `wr_commit`, and return the commit action.
///
/// Called with WR_LOCK held ([`write_database`]'s direct path,
/// [`de_dup_batch`]); the returned continuation must be run AFTER the caller
/// releases WR_LOCK (`IO (IO Subst)`, Batch.hs:226-231).
#[allow(clippy::too_many_arguments)]
fn really_write_batch<'a, W>(
    env: &'a Env,
    repo: &'a thrift::Repo,
    odb: &'a OpenDB,
    lock_token: &WriteLock<W>,
    lookup: &Lookup,
    writing: &'a Writing,
    original_size: u64,
    deduped: bool,
    batch: thrift::Batch,
    maybe_own: Option<DefineOwnership>,
) -> Result<Commit<'a>, OpenError> {
    // `let !real_size = batchSize batch` (:173).
    let real_size = batch_size(&batch);
    // `Stats.tick (envStats env) Stats.mutatorThroughput original_size $
    //    Stats.tick (envStats env) (if deduped then mutatorDedupedThroughput
    //    else mutatorDupThroughput) real_size $ do ...` (:174-179) — the
    // inner tick is nested INSIDE the outer one, so `original_size` spans the
    // deduped `real_size` span plus everything after it.
    stats::tick(
        &env.env_stats,
        &MUTATOR_THROUGHPUT,
        original_size,
        || {
            let throughput = if deduped {
                &MUTATOR_DEDUPED_THROUGHPUT
            } else {
                &MUTATOR_DUP_THROUGHPUT
            };
            stats::tick(&env.env_stats, throughput, real_size, || {
                // `next_id <- readIORef (wrNextId writing)` (:181) — one
                // `wr_state` hold, dropped immediately (the row-34 clause
                // "readIORef wrNextId under the same lock").
                let next_id = { lock(&writing.wr_state).wr_next_id };

                // `(facts, subst) <- logExceptions (\s -> inRepo repo $
                //    "rename error: " ++ s) $ tick env repo WriteTraceRename
                //    Stats.renameThroughput real_size $ do ...` (:183-198).
                let (facts, subst) = log_exceptions(repo, "rename", || {
                    tick(
                        env,
                        repo,
                        WriteTraceEvent::WriteTraceRename,
                        &RENAME_THROUGHPUT,
                        real_size,
                        || {
                            // `let withBase f = do r <- readTVarIO (wrCommit
                            // writing); case r of Nothing -> f lookup; Just
                            // (_, facts) -> withCanLookup (stacked lookup
                            // facts) f` (:186-190).
                            with_base(writing, lookup, |base| {
                                // `withLookupCache writing base $ \cache ->
                                // FactSet.renameFacts (schemaInventory
                                // odbSchema) cache next_id batch
                                // def { trustRefs = deduped }` (:191-198).
                                with_lookup_cache(writing, base, |cache| {
                                    let flags = DefineFlags {
                                        trust_refs: deduped,
                                        ignore_redef: false,
                                    };
                                    rename_facts::<OpenError>(
                                        &odb.odb_schema.schema_inventory,
                                        cache,
                                        next_id,
                                        &batch,
                                        &flags,
                                    )
                                })
                            })
                        },
                    )
                })?;

                // `logExceptions (\s -> inRepo repo $ "commit error: " ++ s)
                //    $ do updateLookupCacheStats env; ...` (:200-251). NOTE:
                // the continuation built below ESCAPES this wrapper (see
                // TRANSLATION NOTES) — reproduced as written.
                log_exceptions(repo, "commit", || {
                    // `updateLookupCacheStats env` (:201).
                    update_lookup_cache_stats(env);

                    // `commit <- if envMockWrites env then do release facts;
                    // return (return ()) else do commitOwnership; atomically
                    // {...}; return $ doCommit `finally` ...` (:232-246).
                    let commit: Commit<'a> = if env.env_mock_writes {
                        // BUG(port): Batch.hs:232-234 releases `facts`
                        // (`release = finalizeForeignPtr . unwrap`,
                        // glean/hs/Glean/FFI.hs:84-85) BEFORE Batch.hs:249
                        // reads `Lookup.firstFreeId facts` (FactSet.hs:79-80
                        // -> `withLookup facts`, Lookup.hs:54-55). In the
                        // source's mock-write mode that is a
                        // use-after-free: the `Fid` returned at :249 is read
                        // from a finalized `FactSet`.
                        //
                        // Repro: `glean --db-writes-in-memory` style mock
                        // mode (`envMockWrites = True`, Config.hs) + any
                        // write -> :234 finalizes the FactSet, :249 reads it
                        // again. Rust cannot reproduce a UAF, so the read is
                        // hoisted BEFORE the drop; the only observable
                        // divergence is that `wr_next_id` is advanced by the
                        // CORRECT next id instead of a freed-handle read
                        // (the source's own value is garbage). Fix only as a
                        // flagged post-parity change.
                        let new_next_id = facts.first_free_id();
                        // `release facts` (:234).
                        drop(facts);
                        // `atomicWriteIORef (wrNextId writing) new_next_id`
                        // (:249) — the merged `wr_state` step. No `wr_commit`
                        // is published in mock mode, so this is a solo write
                        // with no `retry` wait (the source's store is
                        // independent of `wrCommit`).
                        lock(&writing.wr_state).wr_next_id = new_next_id;
                        // `return (return ())` (:234): a no-op commit that
                        // still yields the substitution.
                        Box::new(move || Ok(subst))
                    } else {
                        // `commitOwnership -- must be done under the write
                        // lock` (:236).
                        commit_ownership(
                            env,
                            repo,
                            odb,
                            lock_token,
                            &subst,
                            &batch,
                            maybe_own.as_ref(),
                            next_id,
                        )?;
                        // `new_next_id <- Lookup.firstFreeId facts` (:248) —
                        // computed BEFORE `facts` moves into `wr_commit`
                        // (Rust ownership; the source's read after the store
                        // is the same value).
                        let new_next_id = facts.first_free_id();
                        // `atomically $ do m <- readTVar (wrCommit writing);
                        // case m of Just{} -> retry; Nothing -> writeTVar
                        // (wrCommit writing) (Just (next_id, facts))`
                        // (:237-241) + `atomicWriteIORef (wrNextId writing)
                        // new_next_id` (:249), merged into one hold (row 34).
                        store_commit(writing, next_id, new_next_id, facts);
                        let odb_handle = &odb.odb_handle;
                        // `return $ doCommit \`finally\` do atomically $
                        // writeTVar (wrCommit writing) Nothing;
                        // withMutexSafe (wrLock writing) $ const $ release
                        // facts` (:242-246). The `finally` is a Drop guard so
                        // that a panic out of `doCommit` cannot leave
                        // `wr_commit = Some` (every later write would park in
                        // the `retry` wait forever). `commit >> return subst`
                        // (:250) -> `?` then `Ok(subst)`.
                        Box::new(move || {
                            let _release = CommitReleaseGuard { writing };
                            // `doCommit = tick env repo WriteTraceCommit
                            // Stats.commitThroughput real_size $ do
                            // Storage.commit odbHandle facts` (:221-224).
                            tick(
                                env,
                                repo,
                                WriteTraceEvent::WriteTraceCommit,
                                &COMMIT_THROUGHPUT,
                                real_size,
                                || {
                                    // PERF(port): the `wr_state` guard is
                                    // held across `Storage::commit` (the
                                    // source reads its captured `FactSet`
                                    // with no lock). Consequence: a next
                                    // batch that already holds WR_LOCK parks
                                    // in `with_base` until this commit ends,
                                    // so the source's rename/commit overlap
                                    // (Batch.hs:226-231) is lost. Slow but
                                    // faithful ordering; fast version: store
                                    // an `Arc<FactSet>` in `WriteState` (a
                                    // row-34/types.rs change) so the guard
                                    // can drop before the commit.
                                    let state = lock(&writing.wr_state);
                                    let (_, facts) = state.wr_commit.as_ref().expect(
                                        "wr_commit is Some for the whole commit: \
                                         really_write_batch published it before \
                                         returning the continuation (Batch.hs:240-246)",
                                    );
                                    odb_handle.commit(facts).map_err(OpenError::from)
                                },
                            )?;
                            Ok(subst)
                        })
                    };
                    Ok(commit)
                })
            })
        },
    )
}

/// The `atomically $ ... writeTVar (wrCommit writing) (Just (next_id, facts))`
/// store (Batch.hs:237-241) together with the row-34 merged `wrNextId` bump
/// (Batch.hs:249).
///
/// `Just{} -> retry` (:240) is the Condvar wait: `wr_commit` is `Some` only
/// while a commit is in flight (at most one at a time, :229-231), and
/// [`CommitReleaseGuard::drop`] clears it and notifies. This is the RULEBOOK
/// §2 STM-retry image — "the guarding Mutex group gets a Condvar; blocking
/// re-check mirrors the retry predicate" — and the reason this unit added
/// `Writing.wr_state_changed` (types.rs).
fn store_commit(writing: &Writing, next_id: Fid, new_next_id: Fid, facts: FactSet) {
    let mut state = lock(&writing.wr_state);
    while state.wr_commit.is_some() {
        state = writing
            .wr_state_changed
            .wait(state)
            .unwrap_or_else(PoisonError::into_inner);
    }
    state.wr_commit = Some((next_id, facts));
    state.wr_next_id = new_next_id;
    drop(state);
    writing.wr_state_changed.notify_all();
}

/// The `finally` half of Batch.hs:244-246 as a Drop guard.
///
/// Drop order is load-bearing and mirrors the source exactly:
///   1. `atomically $ writeTVar (wrCommit writing) Nothing` (:245) — one
///      `wr_state` hold; the guard is DROPPED before step 2 (holding both
///      `wr_state` and then `wr_lock` deadlocks against the next batch, which
///      holds `wr_lock` and waits on `wr_state`; see LOCK ORDER);
///   2. `withMutexSafe (wrLock writing) $ const $ release facts` (:246) —
///      take WR_LOCK (blocking), then drop the `FactSet` under it.
///
/// The guard runs on the normal path, on an `Err` return and during a panic
/// unwinding out of the storage commit — the source's `finally` covers all
/// three, and a stuck `wr_commit = Some` would park every later write in
/// [`store_commit`]'s wait.
struct CommitReleaseGuard<'a> {
    writing: &'a Writing,
}

impl Drop for CommitReleaseGuard<'_> {
    fn drop(&mut self) {
        // `do atomically $ writeTVar (wrCommit writing) Nothing` (:245).
        let facts = {
            let mut state = lock(&self.writing.wr_state);
            state.wr_commit.take()
        };
        if facts.is_some() {
            // The Rust-only Condvar companion: the clear is the transition
            // waiters in `store_commit` need.
            self.writing.wr_state_changed.notify_all();
        }
        // `withMutexSafe (wrLock writing) $ const $ release facts` (:246).
        let _write_lock = lock(&self.writing.wr_lock);
        drop(facts);
    }
}

/// 'commitOwnership' (Batch.hs:204-219) — "must be done under the write lock"
/// (:236).
///
/// Order preserved exactly: substitute the `owned` intervals
/// (`unsafeSubstIntervalsAndRelease`, :205-208) -> `Storage.addOwnership`
/// (:209) -> substitute the dependency vectors (:210) -> derived owners
/// (:211-217) -> `Storage.addDefineOwnership` when there are derived owners
/// (:218-219).
///
/// The `if | Just owners <- maybeOwn -> ... | not (HashMap.null deps) -> ...`
/// guard chain (:211-217) is a `match`; both arms end in the SAME
/// `forM_ derivedOwners addDefineOwnership` (:218-219), so the `Some` arm adds
/// directly (the value is borrowed here, not owned — the caller owns it and
/// drops it after this function, like the source's ForeignPtr).
fn commit_ownership<W>(
    env: &Env,
    repo: &thrift::Repo,
    odb: &OpenDB,
    lock_token: &WriteLock<W>,
    subst: &Subst,
    batch: &thrift::Batch,
    maybe_own: Option<&DefineOwnership>,
    next_id: Fid,
) -> Result<(), OpenError> {
    // `let apply v = unsafeCoerceVector <$>
    //  Subst.unsafeSubstIntervalsAndRelease subst (unsafeCoerceVector v);
    //  owned <- mapM apply batch_owned` (:205-208).
    let owned = subst_owned(subst, &batch.owned)?;
    // `Storage.addOwnership odbHandle lock owned` (:209) — takes the map BY
    // VALUE (storage.rs:595-599).
    odb.odb_handle.add_ownership(lock_token, owned)?;
    // `deps <- mapM (substDependencies subst) batch_dependencies` (:210).
    let deps = subst_dependencies_map(subst, &batch.dependencies)?;
    match maybe_own {
        // `| Just owners <- maybeOwn -> do Ownership.substDefineOwnership
        // owners subst; return $ Just owners` (:212-214).
        Some(owners) => {
            subst_define_ownership(owners, subst)?;
            // `forM_ derivedOwners $ \ownBatch ->
            //  Storage.addDefineOwnership odbHandle lock ownBatch` (:218-219).
            odb.odb_handle.add_define_ownership(lock_token, owners)?;
        }
        // `| not $ HashMap.null deps -> makeDefineOwnership env repo next_id
        // deps | otherwise -> return Nothing` (:215-217).
        None => {
            if !deps.is_empty() {
                if let Some(own_batch) = make_define_ownership(env, repo, next_id, &deps)? {
                    odb.odb_handle.add_define_ownership(lock_token, &own_batch)?;
                }
            }
        }
    }
    Ok(())
}

/// The `withBase` let-binding (Batch.hs:186-190).
///
/// `withBase f = do r <- readTVarIO (wrCommit writing); case r of Nothing ->
/// f lookup; Just (_, facts) -> withCanLookup (stacked lookup facts) f`.
///
/// The `wr_state` guard is held across `f` (the rename): `facts` is borrowed
/// out of `wr_commit`, and `FactSet` is neither `Clone` nor `Send`/`Sync`
/// (fact_set.rs:395-424), so there is no owned snapshot to hand out. The
/// guard is dropped when this function returns — before
/// [`commit_ownership`] (which needs only WR_LOCK) and before the storage
/// commit (which takes `wr_state` again).
///
/// INVENTORY-BUG-CANDIDATE row 34: the source's peek is `readTVarIO`
/// (non-blocking); this acquisition BLOCKS while another thread holds
/// `wr_state`, and holding it across the rename blocks a concurrent dedup
/// peek for the rename's duration. The row's suggested `try_lock` is not
/// usable — a failed try-lock would have to be reported as `None`, silently
/// dropping the in-flight commit from the dedup base and letting
/// `renameFacts` mint ids that collide with it (Batch.hs:226-231 is the
/// correctness argument). See the INVENTORY block for the full argument.
fn with_base<T>(
    writing: &Writing,
    lookup: &Lookup,
    f: impl FnOnce(&Lookup) -> Result<T, OpenError>,
) -> Result<T, OpenError> {
    let state = lock(&writing.wr_state);
    match &state.wr_commit {
        None => f(lookup),
        // `withCanLookup (stacked lookup facts) f` — `&Lookup` and
        // `&FactSet` are both `CanLookup` through the blanket
        // `impl<L: CanLookup> CanLookup for &L` (fact_set.rs:515-527), so the
        // stacked view borrows both handles without moving them.
        Some((_, facts)) => with_can_lookup(&stacked(lookup, facts), f),
    }
}

// ---------------------------------------------------------------------------
// deDupBatch (Batch.hs:253-317)
// ---------------------------------------------------------------------------

/// 'deDupBatch' (Batch.hs:253-317) — "Somebody is already writing to the DB -
/// deduplicate the batch" (Batch.hs:155-157).
///
/// The snapshot boundary is the commit id of the in-flight commit when there
/// is one, else `wr_next_id` (:266-272): "if there is a commit in progress,
/// we use the ID boundary before that commit for the snapshot". One
/// `wr_state` hold, a copy, dropped — INVENTORY-BUG-CANDIDATE row 34 (the
/// source's `readTVarIO` is a non-blocking peek; see [`with_base`]'s note).
#[allow(clippy::too_many_arguments)]
fn de_dup_batch(
    env: &Env,
    repo: &thrift::Repo,
    odb: &OpenDB,
    lookup: &Lookup,
    writing: &Writing,
    original_size: u64,
    batch: thrift::Batch,
    maybe_own: Option<DefineOwnership>,
) -> Result<Subst, OpenError> {
    log_exceptions(repo, "dedup", || {
        // `next_id <- do r <- readTVarIO (wrCommit writing); case r of
        // Just (commit_id, _) -> return commit_id; _otherwise -> readIORef $
        // wrNextId writing` (:266-272).
        let next_id = {
            let state = lock(&writing.wr_state);
            match &state.wr_commit {
                Some((commit_id, _)) => *commit_id,
                None => state.wr_next_id,
            }
        };

        // `bracket (withLookupCache writing lookup $ \cache ->
        //    Lookup.withSnapshot cache next_id $ \snapshot ->
        //    FactSet.renameFacts (schemaInventory (odbSchema odb)) snapshot
        //    next_id batch def)
        //  (\(deduped_facts, _) -> release deduped_facts) ...` (:273-296).
        // The acquire:
        let (deduped_facts, dsubst) = with_lookup_cache(writing, lookup, |cache| {
            // "We need a snapshot here because we don't want lookups to
            // return fact ids which conflict with ids in the renamed batch"
            // (:276-277).
            with_snapshot(cache, next_id, |snapshot| {
                rename_facts::<OpenError>(
                    &odb.odb_schema.schema_inventory,
                    snapshot,
                    next_id,
                    &batch,
                    &DefineFlags::default(),
                )
            })
        })?;

        // The bracket body (:289-296): `factCount <- FactSet.factCount
        // deduped_facts; if factCount == 0 && isNothing maybeOwn then
        // return Nothing else Just <$> FactSet.serialize deduped_facts`.
        let maybe_deduped_batch = {
            let fact_count = deduped_facts.fact_count();
            if fact_count == 0 && maybe_own.is_none() {
                Ok(None)
            } else {
                deduped_facts.serialize().map(Some)
            }
        };
        // The bracket's release: "release the FactSet now that we're done
        // with it, don't wait for the GC to free it" (:286-288) — run on the
        // body's error path too (the `?` below happens after the drop).
        drop(deduped_facts);
        // `case maybe_deduped_batch of Nothing -> return dsubst` (:298-299).
        let Some(mut deduped_batch) = maybe_deduped_batch? else {
            return Ok(dsubst);
        };

        // `let apply v = unsafeCoerceVector <$>
        //    Subst.unsafeSubstIntervalsAndRelease dsubst (unsafeCoerceVector v);
        //  is <- mapM apply batch_owned;
        //  deps <- mapM (substDependencies dsubst) batch_dependencies;
        //  forM_ maybeOwn $ \ownBatch -> Ownership.substDefineOwnership
        //    ownBatch dsubst` (:301-307). `is` stays in the thrift `Id`
        // domain: it is stored back into `Thrift.batch_owned` (:312).
        deduped_batch.owned = subst_owned_batch(&dsubst, &batch.owned)?;
        deduped_batch.dependencies = subst_dependencies_map(&dsubst, &batch.dependencies)?;
        if let Some(own_batch) = &maybe_own {
            subst_define_ownership(own_batch, &dsubst)?;
        }

        // `cont <- withMutexSafe (wrLock writing) $ \lock ->
        //    reallyWriteBatch env repo odb lock lookup writing original_size
        //    True deduped_batch{ batch_owned = is, batch_dependencies = deps }
        //    maybeOwn; wsubst <- cont` (:309-316). The blocking acquisition is
        // `withMutexSafe` (Mutex.hs:25-26), and the continuation runs AFTER
        // the guard is released.
        let wsubst = {
            let write_lock = lock(&writing.wr_lock);
            let commit = really_write_batch(
                env,
                repo,
                odb,
                &write_lock,
                lookup,
                writing,
                original_size,
                true,
                deduped_batch,
                maybe_own,
            )?;
            drop(write_lock);
            commit()?
        };
        // `return $ dsubst <> wsubst` (:317) — `<>` is `Subst.compose`
        // (subst.rs:399-409).
        Ok(dsubst.compose(&wsubst)?)
    })
}

// ---------------------------------------------------------------------------
// withLookupCache / substDependencies / batchSize / tick (Batch.hs:319-346)
// ---------------------------------------------------------------------------

/// 'withLookupCache' (Batch.hs:319-325) — `LookupCache.withCache lookup
/// wrLookupCache LookupCache.FIFO f`.
fn with_lookup_cache<T>(
    writing: &Writing,
    lookup: &Lookup,
    f: impl FnOnce(&Lookup) -> Result<T, OpenError>,
) -> Result<T, OpenError> {
    with_cache(
        lookup,
        &writing.wr_lookup_cache,
        ReplacementPolicy::Fifo,
        f,
    )
}

/// 'substDependencies' (Batch.hs:327-337) — map each `FactDependencies`
/// through `Subst.substVector` (`apply` at :335-337).
fn subst_dependencies(
    subst: &Subst,
    dmap: &[thrift::FactDependencies],
) -> Result<Vec<thrift::FactDependencies>, OpenError> {
    dmap.iter()
        .map(|dep| {
            Ok(thrift::FactDependencies {
                // `Thrift.FactDependencies <$> apply facts <*> apply deps`
                // (:334).
                facts: subst_ids(subst, &dep.facts)?,
                dependencies: subst_ids(subst, &dep.dependencies)?,
            })
        })
        .collect()
}

/// `deps <- mapM (substDependencies subst) batch_dependencies`
/// (Batch.hs:210/:305) — the map-level reader over [`subst_dependencies`].
fn subst_dependencies_map(
    subst: &Subst,
    deps: &HashMap<i64, Vec<thrift::FactDependencies>>,
) -> Result<HashMap<i64, Vec<thrift::FactDependencies>>, OpenError> {
    deps.iter()
        .map(|(pid, owner_map)| Ok((*pid, subst_dependencies(subst, owner_map)?)))
        .collect()
}

/// `apply v = unsafeCoerceVector <$>
///    Subst.unsafeSubstIntervalsAndRelease subst (unsafeCoerceVector v)`
/// (Batch.hs:205-207) — one `owned` interval vector substituted in the
/// `Fid` domain.
///
/// `unsafeSubstIntervalsAndRelease` takes the `Vec<Fid>` BY VALUE, which is
/// the Rust image of the source's "the input vector must never be used
/// again" contract (subst.rs:533-543). The source's TWO puns are `as_fids`
/// (up) and, where the caller needs the thrift domain back, the
/// `Fid -> i64` mapping in [`subst_owned_batch`] / [`subst_ids`] (down) — see
/// the [`as_fids`] note.
fn subst_owned_intervals(subst: &Subst, intervals: &[i64]) -> Result<Vec<Fid>, OpenError> {
    Ok(subst.unsafe_subst_intervals_and_release(as_fids(intervals))?)
}

/// `owned <- mapM apply batch_owned` (Batch.hs:208) — the map-level form fed
/// to `Storage.addOwnership`, whose `AxiomOwnership` really is
/// `HashMap ByteString (Vector Fid)` (storage.rs:492), so here the source's
/// outer pun is the identity.
fn subst_owned(
    subst: &Subst,
    owned: &HashMap<Vec<u8>, Vec<i64>>,
) -> Result<AxiomOwnership, OpenError> {
    owned
        .iter()
        .map(|(unit, intervals)| Ok((unit.clone(), subst_owned_intervals(subst, intervals)?)))
        .collect()
}

/// The de-duplicating path's `is <- mapM apply batch_owned` (Batch.hs:301-304)
/// — the SAME `apply`, but the outer `unsafeCoerceVector` converts the
/// substituted `Fid`s BACK to the thrift `Id` domain, because the values are
/// stored in `Thrift.batch_owned` (a `map<UnitName, listOfIds>`, i.e.
/// `HashMap<Vec<u8>, Vec<i64>>`, glean.thrift:193-199) rather than handed to
/// `addOwnership`.
fn subst_owned_batch(
    subst: &Subst,
    owned: &HashMap<Vec<u8>, Vec<i64>>,
) -> Result<HashMap<Vec<u8>, Vec<i64>>, OpenError> {
    owned
        .iter()
        .map(|(unit, intervals)| {
            let out = subst_owned_intervals(subst, intervals)?;
            Ok((unit.clone(), out.into_iter().map(|fid| fid.0).collect()))
        })
        .collect()
}

/// `apply v = unsafeCoerceVector <$> Subst.substVector subst
/// (unsafeCoerceVector v)` (Batch.hs:335-337) — one id vector through the
/// substitution. As in [`subst_owned_batch`], the OUTER pun converts the
/// substituted `Fid`s back to the thrift `Id` domain, so the result can be
/// stored in a `Thrift.FactDependencies` field (`listOfIds`, i64).
fn subst_ids(subst: &Subst, ids: &[i64]) -> Result<Vec<i64>, OpenError> {
    let out = subst.subst_vector(&as_fids(ids))?;
    Ok(out.into_iter().map(|fid| fid.0).collect())
}

/// `unsafeCoerceVector :: VS.Vector a -> VS.Vector b` (Util/Vector.hs), used
/// at Batch.hs:206-207, :302-303 and :336-337 to pun `Vector Int64` and
/// `Vector Fid` (both are `i64` at the FFI boundary; Types.hs:73-75). The
/// Haskell puns in BOTH directions: up to the `Fid` domain before each
/// substitution call, and back down where the result re-enters a thrift
/// record (`subst_owned_batch`, `subst_ids`) — the Rust images are this
/// function and the `.0` mappings at those two sites.
// PERF(port): the source's pun is zero-cost; Rust maps element-wise, so each
// interval/id vector is copied on the way in and (for `subst_ids` /
// `subst_owned_batch`) on the way out, and both map-level helpers clone each
// unit-name key. Faithful but slow.
// Fast version: a `#[repr(transparent)]` `Fid` buffer adoption
// (`Vec::from_raw_parts` over the same allocation), which needs an `unsafe`
// block this file may not add (RULE §3 confines `unsafe` to the glean-core
// FFI wrappers) — or an `Id`-typed `subst_vector`/`subst_intervals` pair in
// glean-core.
fn as_fids(ids: &[i64]) -> Vec<Fid> {
    ids.iter().map(|id| Fid(*id)).collect()
}

/// 'batchSize' (Batch.hs:339-340) — `fromIntegral . BS.length .
/// Thrift.batch_facts`; `Vec<u8>::len()` is the byte length (RULE §2's
/// numeric row: `usize -> u64`).
fn batch_size(batch: &thrift::Batch) -> u64 {
    batch.facts.len() as u64
}

/// 'tick' (Batch.hs:342-346):
///
/// * tick env repo event ticker value cont =
/// *   traceMsg (envTracer env) (GleanTraceWrite repo event value)
/// *   $ Stats.tick (envStats env) ticker value cont
///
/// The trace OUTER, the stats tick INNER — so `traceMsg` acquires before the
/// tick starts and releases after it ends. `trace_msg` takes the action as a
/// thunk and runs it between acquire and release (config.rs:559-583's
/// `trace_msg`, the Control.Trace `bracketM` image).
fn tick<T>(
    env: &Env,
    repo: &thrift::Repo,
    event: WriteTraceEvent,
    ticker: &Bump<Tick>,
    value: u64,
    cont: impl FnOnce() -> Result<T, OpenError>,
) -> Result<T, OpenError> {
    // `GleanTraceWrite repo event value` (:345) — the payload owns the repo
    // (trace.rs's ASSUMED-IMPORT note: `!Thrift.Repo` is a strict field).
    let msg = GleanTrace::GleanTraceWrite(repo.clone(), event, value);
    trace_msg(&env.env_tracer, &msg, || {
        stats::tick(&env.env_stats, ticker, value, cont)
    })
}

/// 'logExceptions' (Util.Control.Exception:147-149) — "Log and rethrow all
/// synchronous exceptions arising from an IO computation":
///
/// * logExceptions f io = io `onSomeException` (logError . f . show)
///
/// The three call sites are the source's prefixes: "rename error: "
/// (Batch.hs:184), "commit error: " (:200) and "dedup error: " (:265). The
/// rethrow keeps the SAME error value (`Err(e)`), as the source rethrows the
/// same exception; only the `Result` channel is seen (see TRANSLATION NOTES
/// on panics).
fn log_exceptions<T>(
    repo: &thrift::Repo,
    what: &str,
    action: impl FnOnce() -> Result<T, OpenError>,
) -> Result<T, OpenError> {
    match action() {
        Ok(value) => Ok(value),
        Err(e) => {
            log_error(|| in_repo(repo, &format!("{} error: {}", what, e)));
            Err(e)
        }
    }
}

// PORT STATUS: confidence=medium todos=0
