// Copyright (c) Meta Platforms, Inc. and affiliates.
// All rights reserved.
//
// This source code is licensed under the BSD-style license found in the
// LICENSE file in the root directory of this source tree.

// Ported from: glean/db/Glean/Database/Writes.hs (452 lines).
// Manifest unit: rust/glean-db/src/database/writes.rs
// (migration/manifest.tsv line 116, crate glean-db). RULE §4: one source
// file -> one target file; the manifest path is authoritative.
//
// WHAT THIS FILE IS: the CONSUMER half of the server-side write pipeline —
// the eleven exports of Writes.hs plus the writer loop. The writer thread
// drains the per-repo write queues round-robin (`writer_thread`), runs each
// job through Batch.hs's `write_database` (row 112) or a checkpoint action,
// and either completes the caller's wait slot (`done`) or parks on the
// shutdown flag (`dequeue`). The PRODUCER half is Queue.hs (row 105,
// src/database/write/queue.rs); the enqueue entry points here
// (`enqueue_batch`, `enqueue_json_batch`, `enqueue_batch_descriptor`,
// `enqueue_checkpoint`) all funnel through its `enqueue_write` /
// `enqueue_batch_descriptor_with_result_handling` primitives.
//
// ---------------------------------------------------------------------------
// INVENTORY (RULE §5; migration/inventory.tsv rows 36 and 118)
// ---------------------------------------------------------------------------
//
//   $ sed -n '36p' migration/inventory.tsv
//   glean/db/Glean/Database/Writes.hs  writerThread + writeQueue counters
//   Writer-pool threads draining envWriteQueues ... STM_GROUP ...
//   Counter updates 128-132 (4 TVars in sequence) -> fold into the
//   WriteQueue's single Mutex<QueueStats>; the ordering constraint at 134-136
//   ... -> update stats BEFORE signaling the mpsc oneshot. dequeueLoop
//   152-179 (envShuttingDown check + readTQueue + tryReadTQueue) -> Condvar
//   wait on queues-closed flag + channel drain   confirmed
//   (identical row: migration/inventory.stm.tsv:27)
//
// Disposition, clause by clause:
//
//   * "fold [the counter updates] into the WriteQueue's single
//     Mutex<QueueStats>" — FOLLOWED, via rows 35/36's shipped image in
//     types.rs: `WriteQueueState` holds the queue AND the four per-queue
//     counters under ONE `Mutex`, and `WriteQueuesState` holds the
//     round-robin plus `writeQueuesSize`. `done` takes WRITE_QUEUES then
//     WRITE_QUEUE_STATE for the one transaction of Writes.hs:127-133
//     (types.rs's CROSS-GROUP ATOMICITY contract).
//   * "update stats BEFORE signaling the mpsc oneshot" — FOLLOWED with the
//     port's slot: the counters are updated, the guards dropped, the stats
//     reported, and only THEN `try_put(write_done)` (:134-137's own race
//     note; types.rs's `WriteJob.write_done` SIGNAL ORDER contract).
//   * "writer pool = config_db_writer_threads std::threads over ONE
//     mpsc<Repo> work notifier + per-WriteQueue Mutex state" — NOT
//     FOLLOWED (the mpsc half). INVENTORY-BUG-CANDIDATE row 36: an
//     mpsc<Repo> work notifier cannot express the STM retry SET. The
//     source's `dequeue` transaction (:152, `dequeueLoop`) reads four
//     mutable cells and re-runs on ANY of them changing —
//     `envShuttingDown` (:169), the `writeQueues` TQueue (:171), the
//     per-queue TQueue (:172) and `writeQueueActive` (:187) — and its
//     comment at :160-161 pins the semantics ("if there are only queues
//     with checkpoints that aren't ready, we will block and not
//     busy-wait"). A one-token channel carries no data a round-robin
//     re-scan needs: the writer would have to re-derive the ready set, and
//     a `done` that makes a checkpoint ready (the `active` decrement)
//     has no token to send — the pool would park forever on a queue that
//     only awaits `active == 0`. The shipped image in types.rs is the
//     faithful one: `WriteQueues.write_queues_changed` is the Condvar
//     paired with the round-robin's `Mutex` (notified by
//     `add_write_job_to_queue` on an empty->non-empty registration, and by
//     `done` after the counter update — the Rust-only wake image of the
//     `active` read in the retry set), and
//     `env_shutting_down_changed` pairs the shutdown flag. Row 35's port
//     raised the same class of flag against its own "mpsc channel" clause
//     (queue.rs carries that flag at its row-35 disposition); this is the
//     consumer half of the same correction. The `config_db_writer_threads` fan-out itself is
//     Env.hs's (row 110's file — `writer_thread` is a synchronous loop, and
//     spawning it is the Env-side `Warden.spawn_` call, Env.hs:232-234).
//     `dequeueLoop`'s "Condvar wait on queues-closed flag + channel drain" —
//     the Condvar half FOLLOWED (`env_shutting_down_changed`); there is no
//     channel to drain (no drain exists in the source either: ":166-168
//     Best-effort only: we don't drain").
//
// Row 118 (`glean/write/Glean/Write/Async.hs`, "Writer + flush protocol")
// does NOT govern this file: it is the CLIENT-side write-accumulation
// writer (its own `Writer`/`Facts`/per-flush `TMVar`), which is a different
// pipeline (glean-client's SendQueue feeds it). Its substantive clauses —
// "Flush completion TMVar -> std mpsc oneshot (tryPutTMVar = try_send;
// readTMVar blocking = recv)" and the maybeFlush stall — constrain THAT
// writer's completion slot, not `env_writes` (which is a plain
// `Mutex<HashMap>` with the row-104 MVar slot); it was read for the
// Send/ownership notes only, nothing here consumes it, and no row-118
// decision applies. The other rows naming this source are the deterministic
// site sweep (migration/inventory.sites.tsv): `:336` dequeue atomically
// (:152 — `dequeue` here), `:337` enqueueCheckpoint's transaction (:210 —
// `enqueue_checkpoint` here), `:338` pollWaitForWrites' read (:327 — here),
// `:339` the envWrites delete (:345 — `poll_batch` here), `:340` the
// writeTimeout adjust (:361 — `poll_batch` here), `:341` rememberWrite's
// insert (:428 — `remember_write` here) and `:626` exc-classify on
// `MVar (Either SomeException Subst.Subst)` (:424 — the completion-slot
// type, whose image is the SIBLING-UNIT SEAM below). All seven are
// implemented at the sites named.
//
// ---------------------------------------------------------------------------
// DEPENDENCY TRUTH (source import line -> shipped Rust path)
// ---------------------------------------------------------------------------
//
//   :46 Control.Concurrent (MVar, tryPutMVar, readMVar, tryReadMVar, ...)
//                                       -> crate::database::types::MVar
//                                          (row 104's A3 slot image:
//                                          `try_put`, `read_timeout`,
//                                          `try_read`)
//   :47 Control.Exception (mask/forever/try/tryAll/fromException/throwIO)
//                                       -> Result channels + the typed
//                                          `WritesError` below (RULE §2
//                                          dynamic-exceptions row); the ONE
//                                          catch-all boundary is
//                                          `std::panic::catch_unwind` in
//                                          `writer_thread` (the `tryAll`
//                                          image — see DIVERGENCES 2)
//   :48 Control.Monad (forever, void, foldM)
//                                       -> `loop`, `let _ =`, `fold`
//   :49 Control.Monad.Extra (whenM)     -> `if`/`match`
//   :50 Control.Trace (traceMsg)        -> crate::database::config::
//                                          trace_msg (config.rs:561, the
//                                          `bracketM` image shipped by
//                                          row 112)
//   :51 qualified Data.ByteString as ByteString
//                                       -> `[u8]`/`Vec<u8>` + `.len()` (RULE
//                                          §1 strings row)
//   :52 Data.Default (`def`)            -> `..Default::default()` on the
//                                          generated response structs
//                                          (ASSUMED-IMPORT)
//   :53 Data.Either (isLeft)            -> `Result::is_err`
//   :54 Data.HashMap.Strict (HashMap)   -> `std::collections::HashMap`
//   :56 Data.Monoid (Sum, getSum)       -> `.map(..).sum()` (the Sum monoid
//                                          is integer addition)
//   :57-58 Data.UUID / Data.UUID.V4 (nextRandom, toText)
//                                       -> the private `next_random_uuid`
//                                          (ASSUMED-IMPORT; external
//                                          package, no manifest unit)
//   :59 qualified Data.Vector.Storable as VS
//                                       -> `&[i64]` (`Vec<Id>`, the
//                                          storable-vector image)
//   :60 Foreign.Storable (sizeOf)       -> the `storable_size` width
//                                          constant 8 (Id/Fid are i64, LP64)
//   :61 System.Clock (getTime, Monotonic)
//                                       -> std::time::Instant (RULE §1 B3;
//                                          `Point.point_start` is the
//                                          already-taken monotonic read)
//   :62 System.Timeout (timeout)        -> `MVar::read_timeout` (the
//                                          100 ms poll, Writes.hs:342)
//   :64-65 ServiceData.GlobalStats (addStatValueType, setCounter) and
//     ServiceData.Types (ExportType)
//                                       -> glean_fb303::service_data::
//                                          global_stats::{add_stat_value_type,
//                                          set_counter} and
//                                          glean_fb303::service_data::types::
//                                          ExportType ({Sum, Avg})
//   :66 Util.Control.Exception (tryAll, tryBracket)
//                                       -> the `catch_unwind` boundary +
//                                          the explicit bracket order in
//                                          `run_one_job` (tryBracket's
//                                          pinned semantics live in
//                                          backend/types.rs:725-745; its
//                                          panic leg is the TODO there,
//                                          which THIS file's catch boundary
//                                          is the consumer-side answer to —
//                                          see DIVERGENCES 2)
//   :67 Util.Defer (immediately, now, later)
//                                       -> one critical section for the
//                                          `now`s and a post-commit block for
//                                          the `later` (`done`), the same
//                                          dissolution queue.rs documents
//   :68 Util.Log (logError, logWarning)
//                                       -> glean_util::log::{log_error,
//                                          log_warning} (the pinned A10
//                                          seam: `impl FnOnce() -> String`)
//   :69 Util.STM                        -> std::sync Mutex/Condvar images
//                                          (RULEBOOK §2's STM row)
//   :71 Glean.Database.Open (withOpenDatabase, withWritableDatabase)
//                                       -> crate::database::open::
//                                          {with_open_database,
//                                          with_writable_database} +
//                                          OpenError (row 111's file)
//   :72 qualified Glean.Database.Storage as Storage
//     (isBatchDescriptorStored, addBatchDescriptor)
//                                       -> crate::database::storage::
//                                          DatabaseOps::{is_batch_descriptor_
//                                          stored, add_batch_descriptor}
//                                          dispatched on `SomeDatabaseOps`
//                                          (types.rs:859-901)
//   :73 Glean.Database.Trace (GleanTrace, EnqueueTraceEvent)
//                                       -> crate::database::trace (row 73):
//                                          `GleanTrace::GleanTraceEnqueue` +
//                                          `EnqueueTraceEvent::{EnqueueBatch,
//                                          EnqueueJsonBatch,
//                                          EnqueueBatchDescriptor}`
//   :74 Glean.Database.Write.Batch (writeDatabase)
//                                       -> crate::database::write::batch::
//                                          write_database (row 112)
//   :75 Glean.Database.Write.Queue (enqueueWrite,
//     enqueueBatchDescriptorWithResultHandling, addWriteJobToQueue,
//     reportQueueSizes, writeContentFromBatch)
//                                       -> crate::database::write::queue
//                                          (row 105) — same five names in
//                                          snake_case, plus `EnqueueWriteError`
//   :76 Glean.Database.Types (Env, WriteQueues, WriteQueue, WriteJob,
//     Write, Handle, ServerConfig)
//                                       -> crate::database::types (row 104);
//                                          `ServerConfig` is
//                                          `glean_thrift::Config` and
//                                          `Handle` is `thrift::Handle`
//   :77 qualified Glean.RTS.Foreign.Subst as Subst (serialize, empty)
//                                       -> glean_core::rts::foreign::subst::
//                                          Subst (`serialize`, and the owned
//                                          empty built at `execute` below)
//   :78 Glean.RTS.Foreign.Ownership (DefineOwnership)
//                                       -> glean_core::rts::foreign::
//                                          ownership::DefineOwnership (row
//                                          28's FFI wrapper; `Send` via
//                                          `ForeignPtr`'s `unsafe impl`,
//                                          ffi.rs:455-463)
//   :79 qualified Glean.ServerConfig.Types as ServerConfig
//                                       -> glean_thrift::Config (the
//                                          `config_db_writes_keep: i32` field,
//                                          server_config.thrift:231-232)
//   :80 Glean.Types as Thrift (SendResponse, FinishResponse,
//     SendJsonBatchResponse, EnqueueBatch{Response,WaitPolicy}, Batch,
//     ComputedBatch, SendJsonBatch, Handle, Subst, exceptions)
//                                       -> glean_thrift (ASSUMED-IMPORTS)
//   :81 Glean.Write.JSON (writeJsonBatch)
//                                       -> crate::write::json::
//                                          write_json_batch (row 115;
//                                          `Result<WriteContent,
//                                          WriteJsonError>`)
//   :82 Glean.Util.Metric (addStatValueType's Sum/Avg taxonomy lives here in
//     the source) -> glean_util::util::metric::Point (the `writeStart`
//                                          anchor) + `end_tick`'s shape
//   :83 Glean.Util.Observed as Observed (get)
//                                       -> glean_util::util::observed::
//                                          Observed (`get` returns A by
//                                          value)
//   :84 Util.Time (TimePoint, getTimePoint, addToTimePoint, seconds)
//                                       -> std::time::{Instant, Duration}
//                                          (RULE §1 B3: `get_time_point` =
//                                          Instant::now, `add_to_time_point`
//                                          = Instant + Duration, `seconds n`
//                                          = Duration::from_secs(n as u64))
//
// ---------------------------------------------------------------------------
// ASSUMED-IMPORTS (RULE §4 B4) — generated thrift shapes pinned to the IDL,
// first sketched in rust/glean-db/src/write/send_batch.rs:220-300 and
// rust/glean-db/src/database/write/batch.rs:228-250; this unit EXTENDS both
// sketches and cross-references them here
// ---------------------------------------------------------------------------
//
//   * `glean_thrift::ComputedBatch { repo: Repo, remember: bool, batch:
//     Batch }` — glean.thrift:354-363. (`remember` defaults to false.)
//   * `glean_thrift::Handle = String` — glean.thrift:351 (`typedef string
//     Handle`), first sketched in write/send_batch.rs:168; the `handle`
//     field of `SendResponse::Handle`, the response structs and
//     `env_writes`'s map key.
//   * `glean_thrift::SendResponse::{Empty, Handle(String), Retry(BatchRetry)}`
//     — glean.thrift:369-372 `(hs.nonempty)`; the `Empty` arm is fbthrift's
//     Rust union image of an unset union (send_batch.rs:228-233). Only
//     `Handle`/`Retry` are constructed here.
//   * `glean_thrift::FinishResponse::{Empty, Subst(Subst), Retry(BatchRetry)}`
//     — glean.thrift:374-377 (send_batch.rs:237-241).
//   * `glean_thrift::BatchRetry { seconds: f64 }` — glean.thrift:365-367
//     (send_batch.rs:244-245).
//   * `glean_thrift::BatchAlreadyProcessed { location: Option<String> }` —
//     glean.thrift:257-259 (send_batch.rs:249-254). Needs Display + Debug +
//     Error + Send + Sync (exception box obligations) and carries no
//     `#[non_exhaustive]` fields we touch beyond `location`.
//   * `glean_thrift::UnknownBatchHandle {}` — glean.thrift:254, a fieldless
//     exception; constructed as `thrift::UnknownBatchHandle {}`.
//   * `glean_thrift::EnqueueBatch::{Empty, Descriptor(BatchDescriptor)}` —
//     glean.thrift:920-922 (send_batch.rs:257-261). The generated Haskell
//     union carries `EnqueueBatch_EMPTY` (:299 `case enqueueBatch of
//     Thrift.EnqueueBatch_descriptor ... ; Thrift.EnqueueBatch_EMPTY ->
//     throwIO`), so the Rust `Empty` arm exists and is mapped to the same
//     `Thrift.Exception "empty batch"`.
//   * `glean_thrift::EnqueueBatchWaitPolicy::{None, Remember}` —
//     glean.thrift:924-931; `PartialEq` is required by the source's
//     `waitPolicy == Thrift.EnqueueBatchWaitPolicy_Remember` (:300).
//   * `glean_thrift::EnqueueBatchResponse { handle: String, .. }` and
//     `glean_thrift::SendJsonBatchResponse { handle: String, .. }` —
//     glean.thrift:933-938 / :902-907; both are built as
//     `{ handle, ..Default::default() }` (the source's `def { .. = handle }`,
//     :318 / :285), so BOTH must carry `Default` (send_batch.rs:276-280 /
//     :223-227 pin the derive list).
//   * `glean_thrift::WaitForWritesResponse { pending_writes_count: i64, .. }`
//     — glean.thrift:1069-1075 (row-116 assumption: `Default` for the
//     auth_status/auth_message siblings, the `def` image at :328-330).
//   * `glean_thrift::Subst { first_id: i64, ids: Vec<i64> }` —
//     glean.thrift:216-219 (`1: Id firstId; 2: list_i64 ids`), the payload
//     of `FinishResponse::Subst` (send_batch.rs:208-210).
//   * `glean_thrift::{Batch, FactDependencies, JsonFactBatch, SendJsonBatch,
//     SendJsonBatchOptions}` — pinned by row 112 (batch.rs:232-244) and row
//     115 (json.rs). The shapes this file measures:
//       Batch            `facts: Vec<u8>`, `owned: HashMap<Vec<u8>,
//                        Vec<i64>>`, `dependencies: HashMap<i64,
//                        Vec<FactDependencies>>`, `schema_id:
//                        Option<SchemaId>`;
//       FactDependencies `{ facts: Vec<i64>, dependencies: Vec<i64> }`;
//       JsonFactBatch    `{ facts: Vec<Vec<u8>>, unit: Option<Vec<u8>>, .. }`;
//       SendJsonBatch    `{ batches: Vec<JsonFactBatch>, options:
//                        Option<SendJsonBatchOptions>, remember: bool }`;
//       SendJsonBatchOptions `{ schema_id: Option<SchemaId>, .. }`.
//     `SchemaId = String` (glean.thrift:91, `(hs.newtype)`; the generated
//     Rust image is the bare alias/`String`).
//   * EXCEPTION IMPLS (the Step-4 generator obligation pinned for
//     `thrift::Exception` by batch_location.rs:66-69 and for
//     `BatchAlreadyProcessed` by send_batch.rs:262-266, EXTENDED here):
//     every exception this file names — `Exception`, `Retry`,
//     `BatchAlreadyProcessed`, `UnknownBatchHandle` — must implement
//     Display (the derived-Show image) + Debug + `std::error::Error` +
//     `Send + Sync + 'static`. `Retry`'s `Error` impl is what makes
//     `poll_batch`'s `downcast_ref::<thrift::Retry>()` compile (the
//     `fromException` image); if the generator ships it without `Error`,
//     that downcast is the single line that fails — a compile error, never
//     silent behavior (the send_batch.rs:296 Step-4 fallback rule).
//   * `MVar`, `TMVar` — NOT assumed: shipped in types.rs (row 104).
//   * UUID (below): `Data.UUID.V4.nextRandom` + `Data.UUID.toText`
//     (:225/:277/:296) are an external package (uuid) with no manifest
//     unit; implemented as `next_random_uuid`, see DIVERGENCES 5.

// ---------------------------------------------------------------------------
// SIBLING-UNIT CONTRACTS (consumed, never re-declared)
// ---------------------------------------------------------------------------
//
//   * crate::database::types (row 104, SHIPPED) — `Env`, the
//     `WriteQueues`/`WriteQueue` lock groups, the `MVar` A3 slot, `Write`,
//     `WriteJob`, `WriteContent` and `Writing`. The TOTAL LOCK
//     ORDER is that file's (ENV_ACTIVE -> DB -> WRITING -> WRITE_QUEUES ->
//     WRITE_QUEUE_STATE); this file takes WRITE_QUEUES -> WRITE_QUEUE_STATE
//     in `done` and in `delete_write_queues`, and `env_shutting_down` FIRST
//     in `dequeue` (the same prefix queue.rs takes:
//     `env_shutting_down` -> WRITE_QUEUES -> WRITE_QUEUE_STATE). No cycle:
//     no queue-lock holder ever waits for `env_shutting_down`.
//   * crate::database::write::queue (row 105, SHIPPED) — `enqueue_write`,
//     `enqueue_batch_descriptor_with_result_handling`,
//     `add_write_job_to_queue`, `report_queue_sizes`,
//     `write_content_from_batch` and `EnqueueWriteError`. `done` calls
//     `report_queue_sizes(repo, count, size, total, Some(latency))` with the
//     exact argument order the writer's transaction produces.
//   * crate::database::write::batch (row 112, SHIPPED) — `write_database`
//     takes the MATERIALIZER (`FnOnce() -> Result<WriteContent, OpenError>`)
//     and runs it only after confirming the DB is open and writable, which
//     is exactly the ordering the source's comment at :193-196 pins.
//   * crate::write::json (row 115, SHIPPED) — `write_json_batch(env, repo,
//     batch) -> Result<WriteContent, WriteJsonError>`; the materializer's
//     failure channel is the `panic_any` image (DIVERGENCES 2).
//   * crate::database::open (row 111, SHIPPED) — `with_open_database` hands
//     `(&Arc<DB>, &Arc<OpenDB>)`; `with_writable_database` hands
//     `(&Arc<WriteQueue>, &DbSchema, &SomeDatabaseOps)` and fails with
//     `OpenError::Other` for a read-only DB (`dbError repo "can't write to a
//     read-only database"`).
//   * SIBLING-UNIT SEAM (row 116) — THE COMPLETION PAYLOAD. The source's
//     completion value is ONE immutable `Either SomeException Subst` shared
//     by `writeOnComplete` (:126), the `writeDone` MVar (:137) and — via
//     that MVar — `pollBatch`'s rethrow (:358). Rust cannot move it twice,
//     so this unit amended BOTH siblings:
//       - types.rs `Write.write_wait` and `WriteJob.write_done` are
//         `MVar<Result<Subst, Arc<dyn Error + Send + Sync>>>`;
//       - types.rs `WriteJob.write_on_complete` is
//         `Box<dyn FnOnce(&Result<Subst, Arc<dyn Error + Send + Sync>>) +
//         Send>` — it BORROWS the shared result;
//       - queue.rs `enqueue_write`'s `on_complete` parameter and the
//         descriptor-path closure take `&Result<Subst, Arc<...>>`.
//     `Arc` (not `Box`) because `done` puts the value in the slot while
//     `poll_batch` may later read it and rethrow it (`WritesError::Job`),
//     and because `reportEnvWritesStats` inspects the slot without
//     consuming it (sites sweep row :626, `MVar (Either SomeException
//     Subst.Subst)`). Display/debug parity is unchanged: the `Err` leg only
//     ever formats (`format!("{}", exc)`), never moves.
//   * DEQUEUE CONDVAR CONTRACT (row 116's, consumed by rows 35/105's
//     producers): `done` notifies `WriteQueues.write_queues_changed` AFTER
//     the counter update while holding the paired `Mutex` — the Rust-only
//     wake image of the STM retry set's `writeQueueActive` read (:187): a
//     decremented `active` can make a checkpoint ready. Every notify in this
//     file is issued with the paired guard held (types.rs's MVar/Condvar
//     contract).
//   * crate::database::trace / config (rows 73 / 112, SHIPPED) — the
//     `traceMsg` bracket. The three enqueue sites pass the source's sizes:
//     `GleanTraceEnqueue repo EnqueueBatch`, the trace-size binding at :211
//     (`ByteString.length batch_facts`), `EnqueueJsonBatch`, the summed JSON
//     byte count at :271-275, and `EnqueueBatchDescriptor` with 0 (:295).
//   * SEND-BOUND REALITY (rows 71/104 own the decision; this file records
//     the seams, adds no `unsafe impl`). `enqueue_write`'s two callbacks are
//     `+ Send` because the job crosses the queue to the writer thread:
//       - `enqueue_batch`'s materializer captures only OWNED values (the
//         `WriteContent`) — `thrift::Batch` and `DefineOwnership` are both
//         `Send` (the latter via `ForeignPtr`'s `unsafe impl`, ffi.rs:455-463),
//         so this site needs no seam (DIVERGENCES 10: the unit brief assumed
//         otherwise);
//       - `enqueue_json_batch`'s materializer captures `&Env`, and `Env` is
//         `!Send` (types.rs's Env TODO), so `&Env` is `!Send`: the seam is
//         flagged at that closure;
//       - `enqueue_batch_descriptor` inherits queue.rs's own marker: the
//         descriptor path's materializer and `on_complete` capture `&Env` and
//         `&SomeDatabaseOps` inside `enqueue_batch_descriptor_with_result_
//         handling` (queue.rs's TODO at that function).
//     The writer itself is a synchronous loop over `&Env`; the thread
//     fan-out (`replicateM_ config_db_writer_threads $ Warden.spawn_ ...
//     writerThread`, Env.hs:232-234) is Env.hs's unit, and it inherits the
//     same `Env: !Send` decision.
//
// ---------------------------------------------------------------------------
// DIVERGENCES (deliberate Rust images; no inventory row governs them)
// ---------------------------------------------------------------------------
//
//   1. The job value is SPLIT. Haskell passes ONE `(job, repo, queue)`
//      record to both `done` (:115/:118) and `execute` (:116/:192) because
//      values are shared. Rust's `FnOnce` fields cannot be called from two
//      owners, so `run_one_job` destructures the `WriteJob` variant into the
//      part `execute` consumes (`write_content_io`, `write_start` — `Point`
//      is `Copy`) and the part `done` consumes (`write_size`,
//      `write_on_complete`, `write_done`). The two halves are DISJOINT
//      fields of the source record; nothing is duplicated.
//   2. The catch boundary. `tryAll`/`tryBracket` (:141/:113) catch every
//      synchronous exception including pure `error` calls. The pinned
//      `try_bracket` (backend/types.rs:725-745) deliberately does not pay
//      for a panic boundary (its TODO), so THIS file owns the one
//      `catch_unwind` that the writer needs — which is also exactly what
//      queue.rs's materializer TODO asked row 116 to settle ("or a catch
//      protocol at the writer"). The materializer's `throwIO` image is
//      `panic_any(Box<dyn Error + Send + Sync>)` (queue.rs), so the payload
//      is downcast back to that box and `Arc::from`'d into the completion
//      value; any other payload (a plain `panic!` string, or an opaque
//      payload) becomes `OpenError::Other` around the message-only
//      [`PanicMessage`]. `AssertUnwindSafe` is the image of `mask`'s
//      uninterruptible bookkeeping: the shared state is behind this crate's
//      poison-tolerant locks and the source's own exception path is what we
//      reproduce (the `done`-skips-the-counters BUG that queue.rs flags).
//   3. The bracket image is written out (before -> action -> after) instead
//      of calling `try_bracket`, because `after` (`done`) must run for the
//      PANIC leg too — the leg `try_bracket`'s Result-only signature cannot
//      see (DIVERGENCES 2). The order is the pinned one: `done` runs, then
//      the exception is logged by the handler.
//   4. `writer_thread` returns `!`: the source's `forever` never returns and
//      the handler swallows every exception, so no value is ever produced.
//   5. `next_random_uuid` replaces `Data.UUID.V4.nextRandom` +
//      `Data.UUID.toText` (external `uuid` package; no manifest unit). 16
//      bytes from `/dev/urandom` via `std::fs` (NO `unsafe`, no libc — the
//      repo targets Linux), v4 version nibble and RFC-4122 variant set,
//      canonical lowercase `8-4-4-4-12`. If the device cannot be opened the
//      bytes are mixed from `SystemTime` + pid + a process-wide counter:
//      only UNIQUENESS matters here (the handles are opaque
//      restart-collision-avoiders, :222-225's own rationale), never
//      unguessability.
//   6. `delete_write_queues` takes `Option<&Arc<Writing>>`, not the source's
//      `OpenDB`. Row 26 moved `odbWriting` OFF `OpenDB` and into the
//      row-26 lifecycle lock (`DbLifecycle::odb_writing`), and the only
//      caller (Close.hs:82, inside closeDatabase's transaction) already has
//      the DB; passing the writing handle is what the `odbWriting = Just
//      Writing{..}` pattern-match destructures to. `None` is the source's
//      second clause (`deleteWriteQueues _ _ = return ()`).
//   7. `poll_batch`'s pending branch REPLACES the `Arc<Write>` in
//      `env_writes` (`HashMap::insert`) where the source's `HashMap.adjust`
//      stores a new record. Same semantics: the record is rebuilt with the
//      same `write_wait` slot (an `MVar` handle — `Clone` copies the handle,
//      not the slot) and the new `write_timeout`; `adjust` on a missing
//      handle is a no-op and the `get`-guarded insert is too.
//   8. `env_writes`'s `write_timeout` is read under the map lock and never
//      mutated in place (`Instant` behind `Arc<Write>`), so
//      `report_env_writes_stats` snapshots the `Arc`s and reads the field
//      without the lock — the source's `readTVarIO` snapshot, exactly.
//   9. Private helpers with no source counterpart (each documented at its
//      definition): `lock`, `wait`, `run_one_job`, `execute`'s [`JobWork`],
//      `job_result`, `handler_log`, `panic_error`, [`PanicMessage`],
//      `show_text`, `json_fact_batch_size`, `next_random_uuid`,
//      [`EnvWritesStats`], [`PollRead`], `Completion`. `storable_size` IS
//      the source's private `storableSize` (:262-263); `k` (:451) is the
//      private `K` const.
//  10. The unit brief predicted a `Send` seam at `enqueue_batch` because its
//      materializer captures a `DefineOwnership`. It does not need one:
//      `DefineOwnership` is `Send` (ownership.rs:440-442 holds only a
//      `ForeignPtr<T>`, and ffi.rs:455-463 is the crate's manual
//      `unsafe impl<T: Object> Send for ForeignPtr<T>`), so the closure
//      satisfies `enqueue_write`'s bound as written. Recorded rather than
//      silently dropped: the marker tally is ONE port todo, not two.
//  11. The descriptor path's storage failures (`isBatchDescriptorStored`,
//      `addBatchDescriptor`, Writes.hs:310/:312) are raised inside
//      `withWritableDatabase`'s callback, whose error channel is `OpenError`;
//      they surface as `WritesError::Open(OpenError::Other(DbError))`, not
//      `WritesError::Db`. Display is identical (both delegate to `DbError`);
//      only a variant-matching consumer can tell. The bracket's channel is
//      open.rs's fixed `F: ... -> Result<_, OpenError>` signature.
//
// ---------------------------------------------------------------------------
// EXPORT MAPPING (source export list :32-44 — 11 names, 11 exports)
// ---------------------------------------------------------------------------
//
//   :33 enqueueBatch            -> pub fn enqueue_batch(env, computed,
//                                  ownership) -> Result<SendResponse,
//                                  WritesError>
//   :34 enqueueJsonBatch        -> pub fn enqueue_json_batch(env, repo, batch)
//                                  -> Result<SendJsonBatchResponse, WritesError>
//   :35 enqueueBatchDescriptor  -> pub fn enqueue_batch_descriptor(env, repo,
//                                  enqueue_batch, wait_policy)
//                                  -> Result<EnqueueBatchResponse, WritesError>
//   :36 enqueueCheckpoint       -> pub fn enqueue_checkpoint(env, repo, io)
//                                  -> Result<(), WritesError>   (`IO ()` ->
//                                  `Result`; the caller's action is the
//                                  `FnOnce` staged as the checkpoint job)
//   :37 pollBatch               -> pub fn poll_batch(env, handle)
//                                  -> Result<FinishResponse, WritesError>
//   :38 pollWaitForWrites       -> pub fn poll_wait_for_writes(env, repo)
//                                  -> Result<WaitForWritesResponse, OpenError>
//                                  (the source's only error channel here is
//                                  `withOpenDatabase`'s, so the channel stays
//                                  `OpenError`)
//   :39 writerThread            -> pub fn writer_thread(env, write_queues) -> !
//   :40 reportEnvWritesStats    -> pub fn report_env_writes_stats(env)
//   :41 deleteWriteQueues       -> pub fn delete_write_queues(env,
//                                  writing: Option<&Arc<Writing>>)  (no
//                                  `Result`: the source's `STM ()` cannot
//                                  fail, DIVERGENCES 6)
//   :42 batchOwnedSize          -> pub fn batch_owned_size(owned) -> i64
//   :43 batchDependenciesSize   -> pub fn batch_dependencies_size(deps) -> i64
//
// Private in the source, private here: `done`, `handler` (`handler_log`),
// `dequeue`, `dequeueLoop` (the body of `dequeue`'s loop), `execute`,
// `batchSize` (`batch_size`), `storableSize` (`storable_size`),
// `emptyEnvWritesStats` (`EnvWritesStats::empty`), `getWriteTimeout`
// (`get_write_timeout`), `rememberWrite` (`remember_write`), `k` (`K`).
// The source's private `EnvWritesStats` record is this file's
// [`EnvWritesStats`].
//
// ---------------------------------------------------------------------------
// MARKERS: one port todo (the JSON materializer's `&Env` Send seam, rows
// 71/104), one inventory-bug candidate (row 36's mpsc clause, above), ONE
// source-defect flag (enqueue_batch's non-retry `Left` arm: the source's
// non-exhaustive `case` is a PatternMatchFail; the port returns the typed
// Db error — a flagged post-parity fix), zero performance deferrals, zero
// safety notes (no `unsafe` in this file: `/dev/urandom` is read through
// `std::fs`). The two queue.rs source defects this file's `done` must NOT
// paper over (the onComplete-throw counter leak and the enqueue
// over-report) are referenced, not re-flagged. The tally avoids repeating
// the literal marker spellings.
// ---------------------------------------------------------------------------

use std::any::Any;
use std::collections::HashMap;
use std::error::Error;
use std::fmt;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use glean_core::ffi::FfiError;
use glean_core::rts::foreign::ownership::DefineOwnership;
use glean_core::rts::foreign::subst::Subst;
use glean_core::rts::types::{lowest_fid, Fid};
use glean_fb303::service_data::global_stats::{add_stat_value_type, set_counter};
use glean_fb303::service_data::types::ExportType;
use glean_thrift as thrift;
use glean_util::log::{log_error, log_warning};
use glean_util::util::metric::Point;

use crate::database::config::trace_msg;
use crate::database::exception::DbError;
use crate::database::open::{with_open_database, with_writable_database, OpenError};
use crate::database::storage::DatabaseOps;
use crate::database::trace::{EnqueueTraceEvent, GleanTrace};
use crate::database::types::{
    Env, MVar, Write, WriteContent, WriteJob, WriteQueue, WriteQueues, Writing,
};
use crate::database::write::batch::write_database;
use crate::database::write::queue::{
    add_write_job_to_queue, enqueue_batch_descriptor_with_result_handling, enqueue_write,
    report_queue_sizes, write_content_from_batch, EnqueueWriteError,
};
use crate::write::json::write_json_batch;

/// `k = 1024` (:451-452). `Int` -> `i64` (LP64 standing fact, types.rs
/// TRANSLATION NOTES 4).
const K: i64 = 1024;

/// `timeout 100000` (:342) — microseconds, i.e. 100 ms: "for tiny writes
/// that will complete in a few ms, we would like to wait synchronously"
/// (:338-341).
const POLL_READ_TIMEOUT: Duration = Duration::from_micros(100_000);

/// The completion value — the source's `Either SomeException Subst`, shared
/// by `writeOnComplete`, `writeDone` and `pollBatch`'s rethrow (:126/:137/
/// :358). Spelled once: `Result<Subst, Arc<dyn Error + Send + Sync>>` is the
/// types.rs field type (SIBLING-UNIT SEAM, row 116); `Subst` is not `Clone`,
/// so the `Arc` is what makes the value readable after `done` stored it.
type Completion = Result<Subst, Arc<dyn Error + Send + Sync>>;

/// The crate's poison policy (types.rs:2110-2116, citing catalog.rs:252-254): a
/// poisoned lock still exposes its data; recover rather than propagate.
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// One blocking wait on a lock group's Condvar, with the same poison policy.
///
/// The guard is RE-ACQUIRED before returning (that is `Condvar::wait`), so
/// the caller's predicate re-check happens under the lock — no lost wakeup,
/// because every notifier in this file (and in queue.rs) notifies while
/// holding the paired `Mutex`.
fn wait<'a, T>(condvar: &Condvar, guard: MutexGuard<'a, T>) -> MutexGuard<'a, T> {
    condvar.wait(guard).unwrap_or_else(PoisonError::into_inner)
}

// ---------------------------------------------------------------------------
// The exception channel (:140-150's `tryAll`, the entry points' throws)
// ---------------------------------------------------------------------------

/// Every exception escaping this module, one variant per throw site (RULE
/// §2's dynamic-exceptions row: a typed error per frame). Each entry point
/// returns `Result<_, WritesError>`; Display delegates to the leg's own
/// Display so log text and the thrift boundary see the source's `show`.
pub enum WritesError {
    /// `throwIO $ Thrift.Exception "empty batch"` (:299).
    Thrift(thrift::Exception),
    /// An `EnqueueWriteError::Retry` leg re-raised as an error rather than
    /// mapped to `SendResponse::Retry` (the `enqueue_json_batch` /
    /// `enqueue_batch_descriptor` propagation, :282/:315).
    Retry(thrift::Retry),
    /// `throwIO $ Thrift.BatchAlreadyProcessed (Just location)` (:313).
    BatchAlreadyProcessed(thrift::BatchAlreadyProcessed),
    /// `throwIO Thrift.UnknownBatchHandle` (:372).
    UnknownBatchHandle(thrift::UnknownBatchHandle),
    /// A `DBError` leg of `enqueue_write` (Queue.hs:94-99), which the source's
    /// `try` does not catch (:231) and which therefore propagates.
    Db(DbError),
    /// The `Glean.Database.Open` channel (`withOpenDatabase` /
    /// `withWritableDatabase` / `write_database`).
    Open(OpenError),
    /// The FFI channel — `Subst::serialize`'s `FfiError` (:347).
    Ffi(FfiError),
    /// The shared completion error, rethrown by `poll_batch` (:358). The
    /// `Arc` is the SAME value the caller's `writeDone` slot holds.
    Job(Arc<dyn Error + Send + Sync>),
}

impl fmt::Display for WritesError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            // The generated exceptions' Display is the derived-Show image
            // (ASSUMED-IMPORTS); delegating keeps `show (exc ::
            // SomeException)` text identical.
            WritesError::Thrift(e) => fmt::Display::fmt(e, f),
            WritesError::Retry(e) => fmt::Display::fmt(e, f),
            WritesError::BatchAlreadyProcessed(e) => fmt::Display::fmt(e, f),
            WritesError::UnknownBatchHandle(e) => fmt::Display::fmt(e, f),
            // `show (DBError s) = s` (exception.rs:206-215).
            WritesError::Db(e) => fmt::Display::fmt(e, f),
            WritesError::Open(e) => fmt::Display::fmt(e, f),
            // `show (FFIError msg) = msg` (ffi.rs:318-320).
            WritesError::Ffi(e) => fmt::Display::fmt(e, f),
            WritesError::Job(e) => fmt::Display::fmt(e, f),
        }
    }
}

/// The exception.rs / open.rs convention: Debug delegates to Display so a
/// `{:?}` (and the panic message) is the `show` text, never a structural
/// derive.
impl fmt::Debug for WritesError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

impl Error for WritesError {}

impl From<thrift::Exception> for WritesError {
    fn from(e: thrift::Exception) -> Self {
        WritesError::Thrift(e)
    }
}

impl From<thrift::Retry> for WritesError {
    fn from(e: thrift::Retry) -> Self {
        WritesError::Retry(e)
    }
}

impl From<thrift::BatchAlreadyProcessed> for WritesError {
    fn from(e: thrift::BatchAlreadyProcessed) -> Self {
        WritesError::BatchAlreadyProcessed(e)
    }
}

impl From<thrift::UnknownBatchHandle> for WritesError {
    fn from(e: thrift::UnknownBatchHandle) -> Self {
        WritesError::UnknownBatchHandle(e)
    }
}

impl From<DbError> for WritesError {
    fn from(e: DbError) -> Self {
        WritesError::Db(e)
    }
}

impl From<OpenError> for WritesError {
    fn from(e: OpenError) -> Self {
        WritesError::Open(e)
    }
}

impl From<FfiError> for WritesError {
    fn from(e: FfiError) -> Self {
        WritesError::Ffi(e)
    }
}

/// The two legs of [`EnqueueWriteError`], re-raised in this module's channel.
/// `enqueue_batch` catches the `Retry` leg itself (:231-239) and only the
/// `Db` leg reaches this conversion there; the other two enqueue sites let
/// both legs through.
impl From<EnqueueWriteError> for WritesError {
    fn from(e: EnqueueWriteError) -> Self {
        match e {
            EnqueueWriteError::Db(e) => WritesError::Db(e),
            EnqueueWriteError::Retry(e) => WritesError::Retry(e),
        }
    }
}

impl From<Arc<dyn Error + Send + Sync>> for WritesError {
    fn from(e: Arc<dyn Error + Send + Sync>) -> Self {
        WritesError::Job(e)
    }
}

/// The message-only carrier for a panic payload that is not already a boxed
/// error (DIVERGENCES 2): `panic!("...")` / `panic!("{}", ...)` payloads are
/// `&'static str` / `String`, and the source's `SomeException` would hold the
/// `error` call's `ErrorCall` — message text only, which is all the handler
/// logs (:149).
#[derive(Debug)]
struct PanicMessage(String);

impl fmt::Display for PanicMessage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl Error for PanicMessage {}

/// `show :: Text -> String` for the two `logWarning` messages (:353-355,
/// :370-371). GHC's `Data.Text` Show is the quoted string literal; the quote
/// and backslash escapes are reproduced (queue.rs's private `quote_text`
/// image at its DIVERGENCES 4 — duplicated here because row 105 does not
/// export it and this unit may not widen that surface). Control-character
/// escapes are not reproduced: the values are UUID handles
/// (`next_random_uuid`) in the common case; extend this helper if a
/// non-printable ever appears.
fn show_text(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            _ => out.push(c),
        }
    }
    out.push('"');
    out
}

// ---------------------------------------------------------------------------
// writerThread (:109-150)
// ---------------------------------------------------------------------------

/// 'Create threads to process the write queues' (:109).
///
/// `mask $ \restore -> forever $ handler restore $ void $ tryBracket dequeue
/// done execute` (:111-116). The port's shape:
///
///   * `forever` -> `loop`;
///   * `mask`/`restore` guard only the bracket bookkeeping and have no async
///     exception to mask in a `std::thread` (RULE §1's Async row: core is
///     thread-based), so the bracket edge is the plain sequential order
///     [`run_one_job`] writes out;
///   * `tryAll` -> the `catch_unwind` around the whole body, which is the
///     `handler` call site: it catches `dequeue`'s, `execute`'s (rethrown
///     after `done`) and `done`'s own exceptions, in that order of
///     likelihood.
///
/// The `WriteQueues` parameter is the source's second argument
/// (Env.hs:234 passes `envWriteQueues env`); it is a shared handle to the
/// same lock group `Env` holds, so passing it keeps the source's use of the
/// unpacked record (`writeQueuesSize` at :132) visible.
pub fn writer_thread(env: &Env, write_queues: &WriteQueues) -> ! {
    loop {
        let outcome = catch_unwind(AssertUnwindSafe(|| run_one_job(env, write_queues)));
        if let Err(payload) = outcome {
            // `handler`'s `Left e | otherwise -> logError (show e)` (:149).
            handler_log(&panic_error(payload));
        }
    }
}

/// One turn of the source's `forever` body: `tryBracket dequeue done
/// execute` (:113-116). Rust-only helper (DIVERGENCES 1/3): the bracket's
/// three positions are written out so that `done` runs for BOTH outcomes,
/// including the materializer's panic — which the Result-only `try_bracket`
/// (backend/types.rs:725-745) cannot see.
fn run_one_job(env: &Env, write_queues: &WriteQueues) {
    // `dequeue` (:114/:152). The source's `Nothing` arm (a popped queue
    // with no job, :173-174) is absorbed by the scan's `continue` inside
    // [`dequeue`], so the loop yields only `Some`; the `let … else` below is
    // the source-shape guard for that arm (it would make the bracket a
    // no-op: `execute _ = return Subst.empty`, `done _ _ = return ()`,
    // :138/:199).
    let Some((repo, queue, job)) = dequeue(env, write_queues) else {
        return;
    };
    match job {
        WriteJob::WriteJob {
            write_size,
            write_content_io,
            write_done,
            write_start,
            write_on_complete,
        } => {
            // `execute` (:192-197) under the catch boundary.
            let outcome = catch_unwind(AssertUnwindSafe(|| {
                execute(
                    env,
                    &repo,
                    JobWork::Write {
                        write_content_io,
                        write_start,
                    },
                )
            }));
            let result = job_result(outcome);
            // The handler logs the exception `tryBracket` RETHROWS after
            // `after` ran (:141-149). `Arc::clone` keeps the shared value for
            // that log while `done` consumes its copy into the slot — the
            // source rethrows the one immutable value.
            let handler_error = result.as_ref().err().map(Arc::clone);
            done(
                &repo,
                write_queues,
                &queue,
                write_size,
                write_start,
                write_on_complete,
                write_done,
                result,
            );
            if let Some(exc) = handler_error {
                handler_log(&exc);
            }
        }
        WriteJob::WriteCheckpoint { write_checkpoint } => {
            // `execute (Just (WriteCheckpoint io, _, _)) = do io; return
            // Subst.empty` (:198) and `done _ _ = return ()` (:138): a
            // checkpoint has no counters and no wait slot, so only the
            // handler's log can observe anything.
            match catch_unwind(AssertUnwindSafe(|| {
                execute(env, &repo, JobWork::Checkpoint(write_checkpoint))
            })) {
                // The Subst is discarded: `done` is a no-op for checkpoints,
                // so the value is never observed (see `execute`).
                Ok(Ok(_empty)) => {}
                Ok(Err(e)) => handler_log(&(Arc::new(e) as Arc<dyn Error + Send + Sync>)),
                Err(payload) => handler_log(&panic_error(payload)),
            }
        }
    }
}

/// `handler restore action` (:140-150) — 'Log and swallow every exception,
/// except the expected `UnknownDatabase` drop'.
fn handler_log(exc: &Arc<dyn Error + Send + Sync>) {
    // `| Just Thrift.UnknownDatabase{} <- fromException e -> return ()`
    // (:143-148): "A queued write fails with UnknownDatabase when its DB was
    // deleted before it was dequeued (the write is dropped, see
    // writeDatabase). This is expected". The port's exception value is an
    // `Arc<dyn Error ...>`; the UnknownDatabase leg is
    // `OpenError::UnknownDatabase` (write_database's `?`), recovered by the
    // Arc downcast — the `fromException` image.
    if let Some(OpenError::UnknownDatabase(_)) = exc.downcast_ref::<OpenError>() {
        return;
    }
    // `otherwise -> logError (show e)` (:149).
    log_error(|| format!("{}", exc));
}

/// `execute` (:192-199) — the action half of a dequeued job.
///
/// [`JobWork`] is the "what `execute` consumes" half of the source's shared
/// job value (DIVERGENCES 1); `done`'s half stays in [`run_one_job`].
enum JobWork {
    /// `WriteJob{..}` (:192-197).
    Write {
        write_content_io: Box<dyn FnOnce() -> WriteContent + Send>,
        write_start: Point,
    },
    /// `WriteCheckpoint io` (:198).
    Checkpoint(Box<dyn FnOnce() + Send>),
}

/// `execute` (:192-199).
fn execute(env: &Env, repo: &thrift::Repo, work: JobWork) -> Result<Subst, OpenError> {
    match work {
        JobWork::Write {
            write_content_io,
            write_start,
        } => {
            // :193-196 + :197 — "Pass the materializer, not the materialized
            // content: writeDatabase runs writeContentIO only after confirming
            // the DB still exists and is writable, so a queued write to a
            // deleted DB is dropped without downloading or decoding its
            // batch." THAT ordering is `write_database`'s (row 112): it calls
            // `readDatabase`/`checkWritable` before invoking the materializer.
            write_database(
                env,
                repo,
                move || Ok::<WriteContent, OpenError>(write_content_io()),
                write_start,
            )
        }
        JobWork::Checkpoint(write_checkpoint) => {
            // :198 — `do io; return Subst.empty`.
            write_checkpoint();
            // `Subst.empty` is a shared CAF (`&'static Subst` in the port,
            // subst.rs:369) and `Subst` is not `Clone`, while this slot is
            // OWNED (handed to `done`, then dropped). The shipped public
            // constructor rebuilds exactly what the CAF wraps —
            // `glean_new_subst(lowest_fid(), 0)`: base `lowest_fid`, zero ids
            // — as a fresh handle, so no `empty_owned` seam is needed. The
            // `?` maps the allocation-only `FfiError` into the job's error
            // channel; the value is never observed (`done` is a no-op for
            // checkpoints).
            Subst::deserialize(lowest_fid(), &[]).map_err(OpenError::from)
        }
    }
}

/// The job's completion value: `execute`'s `Result`, with a panic payload
/// folded into the same one error channel (`Either SomeException Subst` has
/// exactly one).
fn job_result(outcome: Result<Result<Subst, OpenError>, Box<dyn Any + Send>>) -> Completion {
    match outcome {
        Ok(Ok(subst)) => Ok(subst),
        Ok(Err(e)) => Err(Arc::new(e)),
        Err(payload) => Err(panic_error(payload)),
    }
}

/// Recover the source's `Left SomeException` from a `catch_unwind` payload
/// (DIVERGENCES 2). The materializer's `throwIO` image is
/// `panic_any(Box<dyn Error + Send + Sync>)` (queue.rs), so that box is the
/// payload we expect; a plain `panic!` message becomes a message-only
/// `OpenError::Other`.
fn panic_error(payload: Box<dyn Any + Send>) -> Arc<dyn Error + Send + Sync> {
    let payload = match payload.downcast::<Box<dyn Error + Send + Sync>>() {
        Ok(boxed) => return Arc::from(*boxed),
        Err(payload) => payload,
    };
    let payload = match payload.downcast::<String>() {
        Ok(message) => return Arc::new(OpenError::Other(Box::new(PanicMessage(*message)))),
        Err(payload) => payload,
    };
    let message = match payload.downcast::<&'static str>() {
        Ok(message) => (*message).to_string(),
        // An opaque payload (a non-error value panicked with): the identity of
        // the value is unobservable in the source's `show e` beyond its type
        // name; the message says so rather than inventing text.
        Err(_) => "panic payload was not an Error".to_string(),
    };
    Arc::new(OpenError::Other(Box::new(PanicMessage(message))))
}

// ---------------------------------------------------------------------------
// dequeue (:145-190) — the STM `dequeueLoop` image
// ---------------------------------------------------------------------------

/// `dequeue = atomically $ dequeueLoop (pure ())` (:152).
///
/// 'Round-robin processing of write queues.
///  * If we take a job from a queue, and it has other jobs left, we put it to
///    the back of writeQueues
///  * If we hit a checkpoint that's not ready, we keep looking and put the
///    queue with the checkpoint to the back of writeQueues
///  * But if there are only queues with checkpoints that aren't ready, we
///    will block and not busy-wait.
///
/// This is an O(n) transaction which could be bad, but in practice the number
/// of queues with checkpoints will be small.' (:154-164)
///
/// The transaction is ONE pass per outer-loop turn (RULEBOOK §2's STM row:
/// the retry set gets Condvars and the blocking re-check mirrors the
/// predicate). The source's recursive `dequeueLoop requeueCheckpoints`
/// accumulates a chained `requeue` action across the queues it skips — in the
/// port that accumulation is the `skipped` vector, flushed in pop order
/// BEFORE the found queue (the source's `requeue` runs
/// `requeueCheckpoints` first, :177-180). When the whole round-robin holds
/// nothing runnable the source's next `readTQueue writeQueues` finds the
/// deque empty and RETRIES, which rolls the transaction back and blocks on
/// the read set; the port restores the skipped queues (the rollback's state)
/// and parks on `write_queues_changed`, whose notifiers are every write that
/// makes progress possible: a job pushed into an empty queue
/// (`add_write_job_to_queue`) and a decremented `active` (`done`).
///
/// The source's `Nothing` — a popped queue with no job (:173-174), dropped
/// and deliberately NOT re-registered ("it will get removed by the next
/// write thread to encounter it") — is the scan's `continue`: the STM
/// transaction's `return Nothing` and the `forever` re-entry are the same
/// turn boundary, so this loop absorbs it and only ever returns `Some`
/// (the caller's `Option` is the source-shape guard; see `run_one_job`).
fn dequeue(
    env: &Env,
    write_queues: &WriteQueues,
) -> Option<(thrift::Repo, Arc<WriteQueue>, WriteJob)> {
    loop {
        // (1) `shuttingDown <- readTVar (envShuttingDown env); when
        // shuttingDown retry` (:169-170). LOCK ORDER: the shutdown flag is
        // taken BEFORE WRITE_QUEUES (queue.rs's prefix). The Condvar is the
        // types.rs companion of `env_shutting_down` (the setter must notify,
        // Server/Sharding.hs:237); the loop is the retry re-check (a
        // spurious wakeup must not proceed while the flag is set).
        {
            let mut shutting_down = lock(&env.env_shutting_down);
            while *shutting_down {
                shutting_down = wait(&env.env_shutting_down_changed, shutting_down);
            }
        }
        let mut write_queues_guard = lock(&write_queues.write_queues_state);
        // (2) The round-robin as of entry: the source re-reads
        // `readTQueue writeQueues` per level, but the whole transaction is
        // serialized against the same lock, so one scan over the entries
        // present at entry is the same sequence. `scan_len == 0` is the
        // empty-deque `retry` (:171) — handled by the park at the bottom.
        let scan_len = write_queues_guard.queues.len();
        let mut skipped: Vec<(thrift::Repo, Arc<WriteQueue>)> = Vec::new();
        let mut found: Option<(thrift::Repo, Arc<WriteQueue>, WriteJob, bool)> = None;
        for _ in 0..scan_len {
            let (repo, queue) = write_queues_guard
                .queues
                .pop_front()
                .expect("scan_len entries are present");
            let mut queue_guard = lock(&queue.write_queue_state);
            // (3) `maybeJob <- tryReadTQueue writeQueue` (:172).
            let Some(job) = queue_guard.queue.pop_front() else {
                drop(queue_guard);
                continue;
            };
            // (4) the runnable predicate (:181-190): a `WriteJob` always is;
            // a `WriteCheckpoint` only when `active == 0` ("we get to execute
            // the action").
            let runnable = match &job {
                WriteJob::WriteJob { .. } => true,
                WriteJob::WriteCheckpoint { .. } => queue_guard.active == 0,
            };
            if !runnable {
                // `unGetTQueue writeQueue job; dequeueLoop requeue` (:190) —
                // back at the FRONT of its queue; the queue is re-registered
                // iff non-empty (always true here) by the `requeue`
                // accumulator, flushed below.
                queue_guard.queue.push_front(job);
                drop(queue_guard);
                skipped.push((repo, queue));
                continue;
            }
            // `requeue` (:177-180) for the queue we take from: re-register it
            // at the BACK iff it still holds jobs. (:182-184 also bump
            // `active` for a WriteJob; a checkpoint leaves it alone.)
            let re_register = !queue_guard.queue.is_empty();
            if let WriteJob::WriteJob { .. } = &job {
                queue_guard.active += 1;
            }
            drop(queue_guard);
            found = Some((repo, queue, job, re_register));
            break;
        }
        // The `requeueCheckpoints` accumulator, in the source's chained
        // order: every skipped queue first (each non-empty, hence
        // re-registered), then the queue the job came from.
        for skipped_queue in skipped {
            write_queues_guard.queues.push_back(skipped_queue);
        }
        if let Some((repo, queue, job, re_register)) = found {
            if re_register {
                write_queues_guard
                    .queues
                    .push_back((repo.clone(), Arc::clone(&queue)));
            }
            drop(write_queues_guard);
            return Some((repo, queue, job));
        }
        // Nothing runnable anywhere: restore-and-block, the STM `retry`.
        write_queues_guard = wait(
            &write_queues.write_queues_changed,
            write_queues_guard,
        );
        drop(write_queues_guard);
    }
}

// ---------------------------------------------------------------------------
// done (:110-139)
// ---------------------------------------------------------------------------

/// `done (Just (WriteJob{..}, repo, WriteQueue{..})) result` (:118-137).
///
/// The order is load-bearing and pinned three ways:
///   1. latency, then the failed/succeeded size stat (:119-125);
///   2. `writeOnComplete result` (:126) BEFORE the counters — a throw there
///      leaks them, which is the source defect queue.rs reproduces
///      bug-for-bug (its port-bug note: the throw skips the counters and
///      the slot, and only the writer's handler sees it). Nothing in this
///      body defers work, so a panic in `write_on_complete` unwinds through
///      it exactly as the source's `throwIO` does;
///   3. ONE critical section in the TOTAL LOCK ORDER (WRITE_QUEUES ->
///      WRITE_QUEUE_STATE) for the four counters plus `writeQueuesSize`
///      (:127-133), the post-commit `reportQueueSizes` (:133), and
///      `try_put(write_done)` LAST (:137) — "don't put the MVar until we
///      have updated writeQueueActive, otherwise there is a race condition
///      with finish database which will fail because active /= 0"
///      (:134-136).
fn done(
    repo: &thrift::Repo,
    write_queues: &WriteQueues,
    queue: &Arc<WriteQueue>,
    write_size: i64,
    write_start: Point,
    write_on_complete: Box<dyn FnOnce(&Completion) + Send>,
    write_done: MVar<Completion>,
    result: Completion,
) {
    // :119-121 — `writeEnd <- getTime Monotonic; return (writeEnd -
    // pointStart writeStart)`. RULE §1 B3: the monotonic read is
    // `Instant::now`, the difference a `Duration` (the `end_tick` shape,
    // metric.rs:336-342).
    let latency = Instant::now().duration_since(write_start.point_start);

    // :122-125 — `isLeft result` selects the gauge; `writeSize div k` is
    // truncating (`div_euclid` on a positive divisor).
    let stat: &[u8] = if result.is_err() {
        b"glean.db.write.failed"
    } else {
        b"glean.db.write.succeeded"
    };
    add_stat_value_type(stat, write_size.div_euclid(K), ExportType::Sum);

    // :126 — `writeOnComplete result`. The callback BORROWS the shared value
    // (the row-116 amendment) and runs before the counters.
    write_on_complete(&result);

    let (queue_count, queue_size, total_queue_size) = {
        // :127-133's `immediately`: every `now` in ONE transaction, taken in
        // the total order — WRITE_QUEUES then WRITE_QUEUE_STATE.
        let mut write_queues_guard = lock(&write_queues.write_queues_state);
        let mut queue_guard = lock(&queue.write_queue_state);
        // `now $ writeTVar writeQueueLatency latency` (:128); the two
        // `updateTVar`s return the NEW value (:130-131), so the report below
        // sees the post-decrement counters.
        queue_guard.latency = latency;
        queue_guard.active -= 1;
        queue_guard.count -= 1;
        queue_guard.size -= write_size;
        write_queues_guard.size -= write_size;
        // RUST-ONLY WAKE (the row-116 dequeue condvar contract): the source's
        // `dequeue` transaction re-runs when `writeQueueActive` changes,
        // because a write completing is what makes a queued checkpoint
        // runnable (:187). The Condvar image of that retry-set member is this
        // notification, issued with the paired guard held.
        write_queues.write_queues_changed.notify_all();
        (queue_guard.count, queue_guard.size, write_queues_guard.size)
    };

    // :133 — `later $ reportQueueSizes repo queueCount qSize size (Just
    // latency)`: the deferred block runs after the transaction commits, i.e.
    // outside the locks (RULE §2 B1).
    report_queue_sizes(repo, queue_count, queue_size, total_queue_size, Some(latency));

    // :137 — `void $ tryPutMVar writeDone result`, LAST.
    let _ = write_done.try_put(result);
}

// ---------------------------------------------------------------------------
// enqueueCheckpoint (:202-211)
// ---------------------------------------------------------------------------

/// 'Add a checkpoint to the write queue, which will be performed when all
/// previous writes have completed.' (:200-202)
///
/// `withWritableDatabase env repo $ \(queue, _, _) -> atomically $ void $
/// addWriteJobToQueue repo queue (envWriteQueues env) (WriteCheckpoint io)`
/// (:208-211): one critical section in the total order (WRITE_QUEUES ->
/// WRITE_QUEUE_STATE) via the shipped push primitive.
pub fn enqueue_checkpoint(
    env: &Env,
    repo: &thrift::Repo,
    // `io :: IO ()` (:206) — a first-class IO action. `+ 'static` is
    // mechanical: the job field is `Box<dyn FnOnce() + Send>` (types.rs), whose
    // trait object defaults to `'static`; every source call site captures
    // owned/`Arc` handles (CompletePredicates.hs:241, Derive.hs:138).
    io: impl FnOnce() + Send + 'static,
) -> Result<(), WritesError> {
    with_writable_database(env, repo, |queue, _odb_schema, _odb_handle| {
        let mut write_queues_guard = lock(&env.env_write_queues.write_queues_state);
        let mut queue_guard = lock(&queue.write_queue_state);
        add_write_job_to_queue(
            repo,
            (queue, &mut queue_guard),
            (&env.env_write_queues, &mut write_queues_guard),
            WriteJob::WriteCheckpoint {
                write_checkpoint: Box::new(io),
            },
        );
        Ok(())
    })?;
    Ok(())
}

// ---------------------------------------------------------------------------
// enqueueBatch (:216-243)
// ---------------------------------------------------------------------------

/// `enqueueBatch env ComputedBatch{..} ownership` (:216-243).
pub fn enqueue_batch(
    env: &Env,
    computed_batch: thrift::ComputedBatch,
    ownership: Option<DefineOwnership>,
) -> Result<thrift::SendResponse, WritesError> {
    let thrift::ComputedBatch {
        repo,
        remember,
        batch,
    } = computed_batch;

    // :219 — `let size = ByteString.length (batch_facts computedBatch_batch)`.
    // This is the TRACE size only; the enqueue size below SHADOWS it (:227's
    // second `size` binding, `batchSize computedBatch_batch`).
    let trace_size = batch.facts.len() as i64;

    // :220-221 — `traceMsg (envTracer env) (GleanTraceEnqueue
    // computedBatch_repo EnqueueBatch size)`. The trace OUTER, the enqueue
    // INNER (`trace_msg`'s acquire/action/release, config.rs:561-585).
    let msg = GleanTrace::GleanTraceEnqueue(
        repo.clone(),
        EnqueueTraceEvent::EnqueueBatch,
        trace_size,
    );
    trace_msg(&env.env_tracer, &msg, || {
        // :222-225 — "NOTE: we use UUIDs here rather than, say, consecutive
        // numbers because we want to avoid conflicts when the server
        // restarts/crashes"; `handle <- UUID.toText <$> UUID.nextRandom`.
        let handle = next_random_uuid();

        // :227-229 — `let size = batchSize computedBatch_batch;
        // optSchemaId = batch_schema_id computedBatch_batch; repo =
        // computedBatch_repo`.
        let size = batch_size(&batch);
        let opt_schema_id = batch.schema_id.clone();

        // :230-235 — the `try $ enqueueWrite ...` inside the bracket. The
        // double `Result` is the image of that `try`: the OUTER leg is the
        // bracket's `OpenError`, the INNER leg the caught
        // `EnqueueWriteError`.
        let enqueued = with_writable_database(env, &repo, |queue, odb_schema, _odb_handle| {
            // `enqueueWrite env repo queue odbSchema size optSchemaId True
            // (const $ pure ()) $ pure $ (writeContentFromBatch
            // computedBatch_batch) { writeOwnership = ownership }`.
            let mut content = write_content_from_batch(batch);
            content.write_ownership = ownership;
            Ok(enqueue_write(
                env,
                &repo,
                queue,
                odb_schema,
                size,
                opt_schema_id.as_ref(),
                true,
                // `const $ pure ()`
                |_result| {},
                move || content,
            ))
        })?;

        // :236-242 — `case r of Left (Retry n) -> return $
        // Thrift.SendResponse_retry (BatchRetry n); Right write -> do when
        // computedBatch_remember $ rememberWrite env handle write; return $
        // Thrift.SendResponse_handle handle`.
        match enqueued {
            // The ONLY caught leg (`try` specialized to `Retry`,
            // :238-239).
            Err(EnqueueWriteError::Retry(retry)) => {
                Ok(thrift::SendResponse::Retry(thrift::BatchRetry {
                    seconds: retry.seconds,
                }))
            }
            // BUG(port): the source's `case r of` has NO `Left _` arm
            // (Writes.hs:236-242), so a non-Retry `EnqueueWriteError` — the
            // schema-id `dbError` from Queue.hs:94-99 — is a
            // PatternMatchFail, not a clean exception. The port returns the
            // typed `Db` error instead (a post-parity fix, flagged for the
            // record; repro: a `batch_schema_id` outside `schemaEnvs` with
            // `configCheckWriteSchemaId` on). Reproduce only as a flagged
            // post-parity change.
            Err(e) => Err(WritesError::from(e)),
            Ok(write) => {
                if remember {
                    remember_write(env, &handle, write);
                }
                Ok(thrift::SendResponse::Handle(handle))
            }
        }
    })
}

/// 'batchSize' (:244-248) — facts bytes + owned ids + dependency ids.
fn batch_size(batch: &thrift::Batch) -> i64 {
    // :245-248 — `ByteString.length batch_facts + batchOwnedSize batch_owned
    // + batchDependenciesSize batch_dependencies`.
    batch.facts.len() as i64
        + batch_owned_size(&batch.owned)
        + batch_dependencies_size(&batch.dependencies)
}

/// 'batchOwnedSize :: HashMap UnitName ListOfIds -> Int' (:250-251) —
/// `Monoid.getSum . foldMap (Monoid.Sum . storableSize)`.
pub fn batch_owned_size(owned: &HashMap<Vec<u8>, Vec<i64>>) -> i64 {
    owned.values().map(|ids| storable_size(ids)).sum()
}

/// 'batchDependenciesSize :: HashMap Id [FactDependencies] -> Int'
/// (:253-261) — `sum [storableSize f + storableSize d | FactDependencies f d
/// <- deps]` per predicate.
pub fn batch_dependencies_size(dependencies: &HashMap<i64, Vec<thrift::FactDependencies>>) -> i64 {
    dependencies
        .values()
        .flat_map(|deps| deps.iter())
        .map(|deps| storable_size(&deps.facts) + storable_size(&deps.dependencies))
        .sum()
}

/// 'storableSize :: forall a . VS.Storable a => VS.Vector a -> Int'
/// (:262-263) — `sizeOf (undefined :: a) * length`. Every vector this file
/// measures is a `Vector Id`/`Vector Fid`, and both are `int64_t` on the
/// pinned LP64 target, so the element width is 8 (the source's
/// `Foreign.Storable.sizeOf` evaluated statically).
fn storable_size(ids: &[i64]) -> i64 {
    8 * ids.len() as i64
}

// ---------------------------------------------------------------------------
// enqueueJsonBatch (:265-285)
// ---------------------------------------------------------------------------

/// `enqueueJsonBatch env repo batch` (:265-285).
pub fn enqueue_json_batch(
    env: &Env,
    repo: &thrift::Repo,
    batch: thrift::SendJsonBatch,
) -> Result<thrift::SendJsonBatchResponse, WritesError> {
    // :271-275 — `jsonFactBatchSize JsonFactBatch{..} = sum (map
    // ByteString.length jsonFactBatch_facts) + maybe 0 ByteString.length
    // jsonFactBatch_unit`, then `size = sum (map jsonFactBatchSize
    // (sendJsonBatch_batches batch))`.
    let size: i64 = batch
        .batches
        .iter()
        .map(json_fact_batch_size)
        .sum();

    // :276 — `traceMsg (envTracer env) (GleanTraceEnqueue repo
    // EnqueueJsonBatch size)`.
    let msg = GleanTrace::GleanTraceEnqueue(
        repo.clone(),
        EnqueueTraceEvent::EnqueueJsonBatch,
        size,
    );
    trace_msg(&env.env_tracer, &msg, || {
        // :277 — the UUID handle.
        let handle = next_random_uuid();

        // :278-280 — `optSchemaId = sendJsonBatch_options batch >>=
        // sendJsonBatchOptions_schema_id`; `remember =
        // sendJsonBatch_remember batch`.
        let opt_schema_id = batch
            .options
            .as_ref()
            .and_then(|options| options.schema_id.clone());
        let remember = batch.remember;

        // :281-283 — `write <- withWritableDatabase env repo $ \(queue,
        // odbSchema, _) -> enqueueWrite env repo queue odbSchema size
        // optSchemaId True (const $ pure ()) $ writeJsonBatch env repo
        // batch`. NO `try` here: a `Retry` exception propagates to the
        // caller (:281's bare bind), i.e. both `EnqueueWriteError` legs map
        // to this module's channel.
        let enqueued = with_writable_database(env, repo, |queue, odb_schema, _odb_handle| {
            Ok(enqueue_write(
                env,
                repo,
                queue,
                odb_schema,
                size,
                opt_schema_id.as_ref(),
                true,
                |_result| {},
                // `writeJsonBatch env repo batch` is the materializer; its
                // failure channel must reach the job's `Left` result, and the
                // pinned `WriteJob.write_content_io` image is infallible
                // (`Box<dyn FnOnce() -> WriteContent + Send>`), so the
                // throwIO image is `panic_any` carrying the boxed error — the
                // same interim queue.rs uses, rebuilt into an `Err` by
                // `writer_thread`'s catch boundary.
                //
                // TODO(port): SEND SEAM (rows 71/104 own the decision). This
                // closure captures `env: &Env` and `Env` is `!Send`
                // (types.rs's Env TODO: Memory's `!Send` FactSet, Writing's
                // `wr_state`, ...), so `&Env` is `!Send` too and the closure
                // does not satisfy `enqueue_write`'s `+ Send` bound. The
                // source shares `env` across every thread, so the bound is
                // the intended end state; the construction binds once rows
                // 71/104 settle the Env Send posture (Arc-carried captures or
                // a thread-local Memory). No `unsafe impl` is added (RULE §3).
                move || match write_json_batch(env, repo, batch) {
                    Ok(content) => content,
                    Err(e) => std::panic::panic_any(Box::new(e) as Box<dyn Error + Send + Sync>),
                },
            ))
        })?;
        let write = enqueued.map_err(WritesError::from)?;

        // :284-285 — `when remember $ rememberWrite env handle write; return
        // $ def { sendJsonBatchResponse_handle = handle }`.
        if remember {
            remember_write(env, &handle, write);
        }
        Ok(thrift::SendJsonBatchResponse {
            handle,
            ..Default::default()
        })
    })
}

/// `jsonFactBatchSize` (:272-274) — the sum of the batch's JSON fact byte
/// lengths plus its unit's.
fn json_fact_batch_size(batch: &thrift::JsonFactBatch) -> i64 {
    let facts: i64 = batch.facts.iter().map(|fact| fact.len() as i64).sum();
    // `maybe 0 ByteString.length jsonFactBatch_unit` — the `Maybe` of
    // `bytestring`, glean.thrift:887 (inside JsonFactBatch, :882-888).
    let unit = batch.unit.as_ref().map(|unit| unit.len() as i64).unwrap_or(0);
    facts + unit
}

// ---------------------------------------------------------------------------
// enqueueBatchDescriptor (:287-320)
// ---------------------------------------------------------------------------

/// `enqueueBatchDescriptor env repo enqueueBatch waitPolicy` (:287-320).
pub fn enqueue_batch_descriptor(
    env: &Env,
    repo: &thrift::Repo,
    enqueue_batch: thrift::EnqueueBatch,
    wait_policy: thrift::EnqueueBatchWaitPolicy,
) -> Result<thrift::EnqueueBatchResponse, WritesError> {
    // :294-295 — `traceMsg (envTracer env) (GleanTraceEnqueue repo
    // EnqueueBatchDescriptor 0)`.
    let msg = GleanTrace::GleanTraceEnqueue(
        repo.clone(),
        EnqueueTraceEvent::EnqueueBatchDescriptor,
        0,
    );
    trace_msg(&env.env_tracer, &msg, || {
        // :296 — the UUID handle.
        let handle = next_random_uuid();

        // :297-299 — `descriptor <- case enqueueBatch of
        // Thrift.EnqueueBatch_descriptor descriptor -> return descriptor;
        // Thrift.EnqueueBatch_EMPTY -> throwIO $ Thrift.Exception "empty
        // batch"`.
        let descriptor = match enqueue_batch {
            thrift::EnqueueBatch::Descriptor(descriptor) => descriptor,
            thrift::EnqueueBatch::Empty => {
                return Err(WritesError::Thrift(thrift::Exception {
                    message: "empty batch".to_string(),
                }))
            }
        };

        // :300 — `remember = waitPolicy == Thrift.EnqueueBatchWaitPolicy_
        // Remember`.
        let remember = wait_policy == thrift::EnqueueBatchWaitPolicy::Remember;

        // :301-318 — the bracket. The inner `Result` is the image of the two
        // `throwIO`s the source performs inside `withWritableDatabase`
        // (:313's `BatchAlreadyProcessed`, and the `enqueueWrite` family's
        // exceptions): the OUTER leg is the bracket's `OpenError`.
        let enqueued = with_writable_database(env, repo, |queue, odb_schema, odb_handle| {
            // :302-306 — "If we're asked to remember the write handle, the
            // clients are responsible to check the status. If not, the write
            // is asynchronous and server should store the batch descriptor in
            // persistent storage to make sure it will be written."
            let is_async = !remember; // `async = not remember` (the source's
                                      // `async` is a Rust keyword)
            let location = &descriptor.location;

            // :309-313 — "Skip duplicated writes: if this location was
            // already stored (either in-progress or completed), don't enqueue
            // it again."
            if odb_handle.is_batch_descriptor_stored(location)? {
                return Ok(Err(WritesError::from(thrift::BatchAlreadyProcessed {
                    location: Some(location.clone()),
                })));
            }
            // :314 — `when async $ Storage.addBatchDescriptor odbHandle
            // descriptor` (the `void` discards the `()`; a storage failure is
            // the `DbError` the `?` carries).
            if is_async {
                odb_handle.add_batch_descriptor(&descriptor)?;
            }
            // :315-316 — `write <- enqueueBatchDescriptorWithResultHandling
            // env repo queue odbSchema odbHandle descriptor async`.
            let write = match enqueue_batch_descriptor_with_result_handling(
                env,
                repo,
                queue,
                odb_schema,
                odb_handle,
                &descriptor,
                is_async,
            ) {
                Ok(write) => write,
                Err(e) => return Ok(Err(WritesError::from(e))),
            };
            Ok(Ok(write))
        })?;
        let write = enqueued?;

        // :317-318 — `when remember $ rememberWrite env handle write; return
        // $ def { enqueueBatchResponse_handle = handle }`.
        if remember {
            remember_write(env, &handle, write);
        }
        Ok(thrift::EnqueueBatchResponse {
            handle,
            ..Default::default()
        })
    })
}

// ---------------------------------------------------------------------------
// pollWaitForWrites (:322-331)
// ---------------------------------------------------------------------------

/// 'Check if all pending writes have completed for a repo. Returns the number
/// of pending writes so that clients can poll' (:320-322).
pub fn poll_wait_for_writes(
    env: &Env,
    repo: &thrift::Repo,
) -> Result<thrift::WaitForWritesResponse, OpenError> {
    // :324-329 — `withOpenDatabase env repo $ \OpenDB{..} -> case odbWriting
    // of Nothing -> return 0; Just writing -> atomically $ readTVar $
    // writeQueueCount $ wrQueue writing`. Row 26 moved `odbWriting` into the
    // lifecycle lock, so the handle is cloned out and the queue's counter is
    // read from its own lock (the DB -> WRITE_QUEUE_STATE edge of the total
    // order).
    let count = with_open_database(env, repo, |db, _odb| {
        let writing = lock(&db.db_lifecycle).odb_writing.clone();
        Ok(match writing {
            None => 0,
            Some(writing) => lock(&writing.wr_queue.write_queue_state).count,
        })
    })?;
    // :330-331 — `def { waitForWritesResponse_pending_writes_count =
    // fromIntegral count }`.
    Ok(thrift::WaitForWritesResponse {
        pending_writes_count: count,
        ..Default::default()
    })
}

// ---------------------------------------------------------------------------
// pollBatch (:333-381)
// ---------------------------------------------------------------------------

/// What the 100 ms read saw inside the slot. Rust-only (DIVERGENCES 9): the
/// slot's `Subst` cannot be moved out of a `readMVar`, so the value is
/// classified and — for the `Ok` leg — serialized IN PLACE (:347). The
/// serialization therefore runs while the slot's internal mutex is held (the
/// source's `readMVar` copies the value and serializes outside); the only
/// observer that can notice is `report_env_writes_stats`'s non-blocking
/// `try_read`, which counts a contended slot as "pending" for that one
/// 10-minute sample. `Subst::serialize` is a read-only FFI copy, so no
/// deadlock is possible (nothing else ever writes the slot a second time).
enum PollRead {
    /// `Right subst` (:346-348).
    Completed(Result<(Fid, Vec<i64>), FfiError>),
    /// `Left exc` (:349-357): the shared error, cloned by `Arc`.
    Failed(Arc<dyn Error + Send + Sync>),
}

/// `pollBatch env handle` (:333-381).
pub fn poll_batch(
    env: &Env,
    handle: thrift::Handle,
) -> Result<thrift::FinishResponse, WritesError> {
    // :335 — `r <- HashMap.lookup handle <$> readTVarIO envWrites`. The
    // `Arc<Write>` is cloned out of the map and used with the guard dropped
    // (types.rs TRANSLATION NOTES 9).
    let write = {
        let env_writes = lock(&env.env_writes);
        env_writes.get(&handle).cloned()
    };
    match write {
        Some(write) => {
            // :337-342 — "for tiny writes that will complete in a few ms, we
            // would like to wait synchronously ... all those one-second
            // delays make tests run slowly": `timeout 100000 $ readMVar
            // (writeWait write)`.
            let read = write
                .write_wait
                .read_timeout(POLL_READ_TIMEOUT, |value| match value {
                    Ok(subst) => PollRead::Completed(subst.serialize()),
                    Err(exc) => PollRead::Failed(Arc::clone(exc)),
                });
            match read {
                Some(poll_read) => {
                    // :345 — `atomically $ void $ updateTVar envWrites $
                    // HashMap.delete handle`. The source deletes the handle
                    // for BOTH legs, before it inspects the value.
                    {
                        let mut env_writes = lock(&env.env_writes);
                        env_writes.remove(&handle);
                    }
                    match poll_read {
                        // :346-348 — `Right subst -> return $
                        // Thrift.FinishResponse_subst $ Subst.serialize subst`
                        // (`serialize` yields the thrift `Subst`'s
                        // `(firstId, ids)` pair, subst.rs:420-431).
                        PollRead::Completed(serialized) => {
                            let (first_id, ids) = serialized?;
                            Ok(thrift::FinishResponse::Subst(thrift::Subst {
                                first_id: first_id.0,
                                ids,
                            }))
                        }
                        // :349-357 — `Left exc -> case fromException exc of
                        // Just Retry{..} -> ...; Nothing -> throwIO exc`.
                        PollRead::Failed(exc) => {
                            match exc.downcast_ref::<thrift::Retry>() {
                                Some(retry) => {
                                    // "TODO: I suspect this is dead. The
                                    // counter should be able to confirm"
                                    // (:351) — reproduced as-is.
                                    add_stat_value_type(
                                        b"glean.db.write.poll_result_retry",
                                        1,
                                        ExportType::Sum,
                                    );
                                    log_warning(|| {
                                        format!(
                                            "pollBatch: write returned Retry, \
                                             deleting handle {} retry_seconds={:?}",
                                            show_text(&handle),
                                            retry.seconds
                                        )
                                    });
                                    Ok(thrift::FinishResponse::Retry(thrift::BatchRetry {
                                        seconds: retry.seconds,
                                    }))
                                }
                                // `Nothing -> throwIO exc` — the SAME shared
                                // error value (the Arc clone).
                                None => Err(WritesError::Job(exc)),
                            }
                        }
                    }
                }
                None => {
                    // :359-368 — "Otherwise we'll return a Retry to the
                    // caller which will wait 1s before polling again": the
                    // handle's timeout is refreshed and the caller is told to
                    // retry immediately (`BatchRetry 0`).
                    let timeout = get_write_timeout(env);
                    {
                        // `atomically $ void $ updateTVar envWrites $
                        // HashMap.adjust (\w -> w { writeTimeout = timeout })
                        // handle`.
                        //
                        // DIVERGENCES 7: the record is REPLACED (the map
                        // holds `Arc<Write>`), keeping the same `write_wait`
                        // slot — an `MVar` handle clone, not a copy — and the
                        // new timeout. `adjust` on an absent handle is a
                        // no-op, and so is this `get`-guarded insert.
                        let mut env_writes = lock(&env.env_writes);
                        if let Some(write) = env_writes.get(&handle) {
                            let refreshed = Arc::new(Write {
                                write_wait: write.write_wait.clone(),
                                write_timeout: timeout,
                            });
                            env_writes.insert(handle.clone(), refreshed);
                        }
                    }
                    Ok(thrift::FinishResponse::Retry(thrift::BatchRetry {
                        seconds: 0.0,
                    }))
                }
            }
        }
        None => {
            // :369-373 — `addStatValueType "glean.db.write.unknown_handle" 1
            // Sum; logWarning ("pollBatch: UnknownBatchHandle handle=" <>
            // show handle); throwIO Thrift.UnknownBatchHandle`.
            add_stat_value_type(b"glean.db.write.unknown_handle", 1, ExportType::Sum);
            log_warning(|| format!("pollBatch: UnknownBatchHandle handle={}", show_text(&handle)));
            Err(WritesError::UnknownBatchHandle(thrift::UnknownBatchHandle {}))
        }
    }
}

// ---------------------------------------------------------------------------
// reportEnvWritesStats (:384-419)
// ---------------------------------------------------------------------------

/// 'A snapshot summary of the `envWrites` map' (source record, :374-381;
/// private there and here).
struct EnvWritesStats {
    completed_unpolled: i64,
    pending: i64,
    failed_unpolled: i64,
    expired: i64,
}

impl EnvWritesStats {
    /// 'emptyEnvWritesStats' (:383-389) — all four counters at zero.
    fn empty() -> EnvWritesStats {
        EnvWritesStats {
            completed_unpolled: 0,
            pending: 0,
            failed_unpolled: 0,
            expired: 0,
        }
    }
}

/// 'Snapshot `envWrites` and emit gauges describing how many entries are
/// pending, completed-but-unpolled (the leaked Substs), failed, and expired.'
/// (:391-393)
pub fn report_env_writes_stats(env: &Env) {
    // :395-396 — `m <- readTVarIO envWrites; now <- getTimePoint`. The map is
    // SNAPSHOTTED (Arc clones) so the per-entry slot reads happen with the
    // live handle and no map lock held — the source's `readTVarIO` snapshot
    // (DIVERGENCES 8).
    let writes: Vec<Arc<Write>> = {
        let env_writes = lock(&env.env_writes);
        env_writes.values().cloned().collect()
    };
    let now = Instant::now();
    // :397 — `foldM (accumWrite now) emptyEnvWritesStats (HashMap.elems m)`.
    let stats = writes
        .iter()
        .fold(EnvWritesStats::empty(), |stats, write| {
            accum_write(now, stats, write)
        });
    // :398-405 — the five counters; `HashMap.size m` is the number of
    // entries in the same snapshot.
    set_counter(b"glean.db.write.envwrites.count", writes.len() as i64);
    set_counter(
        b"glean.db.write.envwrites.completed_unpolled",
        stats.completed_unpolled,
    );
    set_counter(b"glean.db.write.envwrites.pending", stats.pending);
    set_counter(
        b"glean.db.write.envwrites.failed_unpolled",
        stats.failed_unpolled,
    );
    set_counter(b"glean.db.write.envwrites.expired", stats.expired);
}

/// `accumWrite now stats Write{..}` (:406-419) — classify ONE entry.
fn accum_write(now: Instant, mut stats: EnvWritesStats, write: &Write) -> EnvWritesStats {
    // :408-411 — `ewsExpired = ewsExpired stats + (if writeTimeout < now then
    // 1 else 0)`.
    if write.write_timeout < now {
        stats.expired += 1;
    }
    // :412-419 — `tryReadMVar writeWait`: `Nothing` = still pending,
    // `Just (Right _)` = completed-but-unpolled, `Just (Left _)` = failed.
    // The slot is read (never consumed) through the closure form the MVar
    // image mandates; only the leg matters.
    match write.write_wait.try_read(|value| value.is_ok()) {
        None => stats.pending += 1,
        Some(true) => stats.completed_unpolled += 1,
        Some(false) => stats.failed_unpolled += 1,
    }
    stats
}

// ---------------------------------------------------------------------------
// rememberWrite / getWriteTimeout (:421-439)
// ---------------------------------------------------------------------------

/// `rememberWrite env handle write` (:421-433) — remember the completion
/// slot under the caller's handle so `pollBatch` can find it.
fn remember_write(env: &Env, handle: &thrift::Handle, write: MVar<Completion>) {
    // :427 — `timeout <- getWriteTimeout env` BEFORE taking the map lock
    // (the source's `atomically` follows the `Observed.get`/`getTimePoint`).
    let timeout = get_write_timeout(env);
    // :429-433 — `atomically $ modifyTVar' envWrites $ HashMap.insert handle
    // Write{writeWait = write, writeTimeout = timeout}`. A re-insert
    // REPLACES an existing entry, as `HashMap.insert` does.
    let mut env_writes = lock(&env.env_writes);
    env_writes.insert(
        handle.clone(),
        Arc::new(Write {
            write_wait: write,
            write_timeout: timeout,
        }),
    );
}

/// `getWriteTimeout env` (:435-439) — `now + seconds config_db_writes_keep`.
fn get_write_timeout(env: &Env) -> Instant {
    // :437 — `ServerConfig.Config{..} <- Observed.get envServerConfig`.
    let config = env.env_server_config.get();
    // :438-439 — `now <- getTimePoint; return $ addToTimePoint now $ seconds $
    // fromIntegral config_db_writes_keep`. RULE §1 B3: the `i32` seconds field
    // (server_config.thrift:231, `9: i32 db_writes_keep = 1200`) becomes a
    // `Duration`. SIGN: `addToTimePoint` adds a DiffTime, so a NEGATIVE config
    // subtracts (an already-expired timestamp), it does not wrap to ~1.8e19 s;
    // `as u64` on the negative value would panic `Instant + Duration` in
    // `poll_batch`. `checked_sub` only guards a clock earlier than the
    // requested span (impossible for the real monotonic clock, and the source
    // would produce a negative TimePoint there).
    let now = Instant::now();
    let keep = config.config_db_writes_keep;
    if keep >= 0 {
        now + Duration::from_secs(keep as u64)
    } else {
        now.checked_sub(Duration::from_secs(keep.unsigned_abs() as u64))
            .unwrap_or(now)
    }
}

// ---------------------------------------------------------------------------
// deleteWriteQueues (:441-449)
// ---------------------------------------------------------------------------

/// `deleteWriteQueues :: Env -> OpenDB -> STM ()` (:441-449) — drop a closed
/// DB's queue and its share of the global queue size.
///
/// DIVERGENCES 6: the source takes `OpenDB` and matches `odbWriting = Just
/// Writing{..}`; row 26 moved `odbWriting` into the row-26 lifecycle lock, so
/// the port takes the (already cloned) writing handle — `None` is the
/// source's `deleteWriteQueues _ _ = return ()` clause (:449).
///
/// `STM ()` -> a plain function taking both guards in the total order
/// (WRITE_QUEUES -> WRITE_QUEUE_STATE). NOTE: the source's action composes
/// into the caller's transaction (Close.hs:82 runs it inside the close
/// transaction, i.e. under the DB lock) — the port's lock sequence is the
/// same three locks, so the order is preserved; only the transaction
/// boundary is the function's own.
pub fn delete_write_queues(env: &Env, writing: Option<&Arc<Writing>>) {
    let Some(writing) = writing else {
        return;
    };
    // `let !WriteQueue{..} = wrQueue` (:443).
    let queue = &writing.wr_queue;
    let mut write_queues_guard = lock(&env.env_write_queues.write_queues_state);
    let mut queue_guard = lock(&queue.write_queue_state);
    // :444-445 — `size <- readTVar writeQueueSize; modifyTVar'
    // (writeQueuesSize (envWriteQueues env)) (subtract size)`.
    let size = queue_guard.size;
    write_queues_guard.size -= size;
    // :446 — `void $ flushTQueue writeQueue`. The wake image per the types.rs
    // contract for a queue transition ("signal after every push"); an emptied
    // queue has nothing parked on it (the writer waits on the ROUND-ROBIN
    // Condvar), so this is belt-and-braces parity with
    // `add_write_job_to_queue`.
    queue_guard.queue.clear();
    queue.write_queue_changed.notify_all();
    // :447-448 — "This WriteQueue might still be on the writeQueues, but it
    // will get removed by the next write thread to encounter it." (The
    // element is dropped by `dequeue`'s `None` arm, which does not
    // re-register an empty queue.)
}

// ---------------------------------------------------------------------------
// The UUID handle (:225/:277/:296)
// ---------------------------------------------------------------------------

/// `UUID.toText <$> UUID.nextRandom` — a random v4 UUID in canonical
/// lowercase form (`8-4-4-4-12`).
///
/// DIVERGENCES 5: the `uuid` package is external (no manifest unit). 16 bytes
/// come from `/dev/urandom` through `std::fs` — no `unsafe`, no libc (the repo
/// targets Linux; RULE §3 keeps `unsafe` inside the FFI wrappers). The v4
/// version nibble (byte 6 high nibble = 4) and the RFC-4122 variant (byte 8
/// top two bits = 10) are set, which is what `Data.UUID.V4.nextRandom` does.
///
/// The fallback (device unopenable) mixes the wall clock and the pid with a
/// process-wide counter: the handles exist only to avoid collisions across
/// restarts/crashes (:222-225), never to be unguessable, so uniqueness is the
/// whole contract.
fn next_random_uuid() -> String {
    use std::fmt::Write as _;
    use std::io::Read;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    let mut bytes = [0u8; 16];
    let from_device = std::fs::File::open("/dev/urandom")
        .and_then(|mut device| device.read_exact(&mut bytes))
        .is_ok();
    if !from_device {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let counter = COUNTER.fetch_add(1, Ordering::Relaxed);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|since_epoch| since_epoch.as_nanos() as u64)
            .unwrap_or(0);
        let pid = std::process::id() as u64;
        bytes[..8].copy_from_slice(&(nanos ^ pid.rotate_left(32)).to_le_bytes());
        bytes[8..].copy_from_slice(&(counter ^ nanos.rotate_left(17)).to_le_bytes());
    }
    // `Data.UUID.V4`: version 4, RFC-4122 variant.
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    let mut out = String::with_capacity(36);
    for (index, byte) in bytes.iter().enumerate() {
        if matches!(index, 4 | 6 | 8 | 10) {
            out.push('-');
        }
        // `Data.UUID.toText` renders the canonical lowercase hex form.
        let _ = write!(out, "{:02x}", byte);
    }
    out
}

// PORT STATUS: confidence=medium todos=1
