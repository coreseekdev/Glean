# Glean → Rust migration handoff

**Audience**: a successor model/session (or human) taking over this migration.
No conversation context is required — everything is on disk. This file is the
entry point.

**Read order**: `migration/DECISIONS.md` (scope, gate sign-offs, adjudications)
→ **this file** (status + how to work) → `migration/RULEBOOK.md` (whole; the
constitution) → `migration/RUNBOOK.md` (unattended/scheduled-session manual) →
`migration/SUPERVISOR.md` (idle-queue automation spec). The git log on branch
`migration/rust-port` is the per-unit record of review findings + fixes.

## 1. Mission

Migrate Glean's Haskell code to Rust **file by file**, following
`migration/manifest.tsv` (386 units, one source file → one target file per
RULE §4 naming), in manifest order, skipping blocked rows. All Haskell is in
scope (including the hie-indexer); **C/C++ is NOT translated** — it stays
behind the FFI boundary. No dynamic features. Step 3 ships file-level drafts;
crate compilation is Step 4; parity testing is Step 6 (judge).

Kit: Claude Code Migration Kit, six steps. **Steps 0 (feasibility), 0b
(judge), 1 (depmap + RULEBOOK + inventory + allium spec) and 2 (stress-test)
are COMPLETE and signed off** (DECISIONS.md). Step 3 (translation fan-out) is
in flight. Step 4's `cargo check` is deliberately NOT in the transcript loop
(RULEBOOK §0); it is the batch-boundary referee.

## 2. STATUS — 2026-11-11 (after unit 112)

- Repo `Glean/`, branch `migration/rust-port`, HEAD `369cc2f`,
  183 commits, working tree clean.
- Remote: the fork `fork` (`git@github.com:coreseekdev/Glean.git`) is verified
  in sync at `9251205`; `origin` is `facebookincubator/Glean` (reference only).
  Push protocol: the user pushes the fork after batch commits on request —
  local has since advanced 126 commits from `9251205` (`git rev-list
  --count 9251205..HEAD`); sync the fork at
  the next batch gate. NOTE: the local clone is SHALLOW
  (`git rev-parse --is-shallow-repository` = true), so `git log` shows
  fewer commits than the counters below; the counters come from the
  records refreshes, not from `git rev-list`.
- **Step 3 counters: 113 unit-commits / 111 distinct target files shipped;
  273 of 386 manifest units remain.** Since the unit-104 refresh (102/100 /
  284) eleven units shipped, eleven files, no doubles: 23 (rts/traverse.rs),
  24 (rts/typecheck.rs), 105 (write/queue.rs), 107 (sys_calls.rs), 108
  (decode.rs), 109 (disassemble.rs), 111 (database/open.rs) and 112
  (write/batch.rs), 113 (rts/constants.rs), 114 (rts/foreign/json.rs), 115
  (write/json.rs). (`schema/util.rs`
  carries two commits:
  the early 352-line draft `551a3c8` + the completed 386-line rewrite
  `1f9a2fa` — the only double. Non-unit fix commits: `9354cbb`
  (dead session's hash.rs derive-attachment repair), `42117fc` (the
  unit-42 retry-surface amendment — `&RetryPolicy` + `Box<dyn Fn>`,
  DECISIONS.md 2026-10-18), `41905c2` (the unit-3 AST's ArrayPrefix
  E0072 repair — `Box<NonEmpty<…>>`, discovered at unit 44's review), and
  `981f518` (the unit-69 `readCreateProcess` text: GHC's Show appends
  ": failed", probed on the pinned GHC 9.4.7 — the earlier "rendering
  artifact, not reproduced" note was wrong).
- Units 51–67 (all committed; one records-refresh commit `e3c971c` at unit
  50): 51 repo/text.rs, 52 database/repo.rs, 53 database/exception.rs, 54
  database/catalog.rs, 55 acl_config.rs, 56 backup/backend.rs, 57
  rts/foreign/ownership.rs, 58 database/storage.rs, 59 acl_ownership.rs, 60
  data.rs, 61 backup/mock.rs, 62 batch_location.rs, 63 util/io.rs, 64
  catalog/local/files.rs, 65 catalog/local/memory.rs, 66
  schema/compute_ids.rs, 67 storage/db.rs. The Catalog/Local pair (64/65)
  closed the `CatalogStore` enum's last forward reference; `StoreError`
  gained the typed `Db(DbError)` arm at 64; 66 is the schema hasher (the
  schema-id linchpin, one TODO for old-binary parity); 67 is the RocksDB
  DatabaseOps layer (29 externs incl. the shared `database_free`); 68 is the
  OSS MemoryReader stub (the migration's first keyword-named module —
  `pub mod r#impl;`); 69 is Util/Disk's `df` shell-out (one reproduced
  shell-quoting defect, five documented divergences); 70 is the LMDB
  engine — the first `Storage` backend, reusing row 67's `DB::from_raw`
  as the single finalizer, adding the three `storage.rs` seams
  (with_temp_directory / get_file_size / call_process), and reproducing
  the `doesDirectoryExist`-on-a-file guard bug; 71 is the Memory backend
  (STM -> Mutex, FactSet's !Send propagating to a TODO(port) owned by rows
  104/85, the source's own unimplemented stubs preserved); 72 is the RocksDB
  engine — the second `Storage` backend, the `Cache` ForeignPtr that owns
  `glean_rocksdb_free_cache`, the f32 ties-to-even `cacheSize`, the
  cache-flagged container open, and the tar restore/backup pair (no
  `call_process`: `findExecutable` + `Command::output`). 73 is
  `Database/Trace.hs` (three enums, two Display impls, no derives); 74/75
  are the two logger records (`Logger/Database.hs` 14 constructors,
  `Logger/Server.hs` 41) and the Rust-only `logger.rs` area module that
  declares them — both object-safe traits, both `Box<dyn>`-permitted under
  the row-136 carve-out; 76 is `github/Database/AclKnobs.hs` (three `->
  bool` knobs, all `false`, kept as fns because the source re-runs an IO
  action); 77 is `github/TestRunner.hs` (ZERO-ITEM decision record, the
  `util/some.rs` precedent); 78 is `github/Glean/Init.hsc` (folly_init with
  the Itanium-mangled `#[link_name]` extern, folly_uninit, with_unit_test —
  the parser surface deferred as TODO #1 because THREE of its five imports
  are not in the tree, and inventory row 48's open folly question as TODO
  #2: `confidence=medium todos=2`). 79 is `Util/ConfigProvider.hs` (the
  trait with two associated types, the SomeException/Typeable/Deserializer
  images, the deferred parser method, and the always-failing Null provider
  with its two ErrorCall panics); 80 is `Util/Observed.hs` (Mutex-backed
  value + callback chain, the deferred constructor, `UpdateFn` taking
  `Option<&A>`); 81 is `Util/ThriftSource.hs` (the record of rank-2 fields
  re-expressed as two boxed closures with the rank-2 variables lifted to
  the struct's C parameter and `with_value`'s B, the acquire/cancel bracket
  as `CancelOnDrop`, the deferred Observed, and the seven divergences); 82
  is `github/DefaultConfigs.hs` (four constants, the first github straggler
  wired at the glean-db crate root). `c63bf3a` AMENDED rows 79/80 for row
  81: the deserializer became an `Arc` (the Haskell value is shared and
  ThriftSource keeps one in two closures), the subscribe callback became
  fallible (`IO ()` throws; the acquire path must fall back to the
  default), and `changing_value_deferred` was added for the source's
  `changingValue (error ...)` bottom.
- Steps 0/0b/1/2 records: see DECISIONS.md's dated entries and §7 below.
- RULEBOOK v0.3 + the §4 assumed-imports paragraph are transcribed and
  current (2026-10-16/17).
- Convention item settled 2026-10-18 (earlier refresh): the **Util.Log
  seam** — units 45/46 shipped the direct final-call-site form (`use
  glean_util::log::…` against the pinned lazy-thunk shape; no stand-in,
  no todo) as the convention going forward; unit 43's private stand-in +
  TODO in `retry_channel_exception.rs:311-324` remains that file's to
  delete when the log module lands. Recorded in DECISIONS.md 2026-10-18.
- Queued structural item (unit 70's review B): `storage/db.rs`'s
  `Container` is `Copy` and its `Static` impl is destructive, so it now
  carries two meanings — a BORROW from `with_container` and an OWNED handle
  from an engine's open path (row 70's `lmdb.rs` adoption site). The doc
  names both roles, but feeding a borrow into `using` would double free and
  the compiler cannot stop it. The fix is a distinct non-`Copy` owned
  wrapper (moving the `Static` impl to it) — do it when `db.rs` is next
  touched (row 72 will be the second owned user), not as a drive-by.
- Recent units (94–103): 94 rts/foreign/query.rs (FFI query executor), 95
  query/transform.rs (query transformation engine), 96/97
  glean-fb303 service_data/{types,global_stats}.rs (crate scaffolding),
  98 database/schema.rs (schema pipeline body), 99 util/metric.rs, 100
  util/throttle.rs, 101 write/stats.rs, 102 util/mutex.rs (the dissolved
  MVar-mutex record), 103 util/warden.rs (see below). Unit 39 was
  reworked in `e5d57e2` (service.rs completed, dual-verified).
- Recent units (23/24 + 104–112): 23/24 rts/{traverse,typecheck}.rs (the two
  previously blocked rows, shipped 2026-11-07 from the pinned build-tree
  Issue module), 104 database/types.rs (the data-model hub + the
  `Writing`/`Env` hub contract), 105 write/queue.rs (the write queue,
  reserve/commit counters, the materializer's interim panic image), 107
  bytecode/sys_calls.rs, 108 bytecode/decode.rs, 109
  bytecode/disassemble.rs (the identity gate for label-bearing units), 111
  database/open.rs (the 2698-line lifecycle state machine; review A caught
  the release_db re-acquire race and the Arc::try_unwrap schema-swap
  CANCELLED-by-already-false, plus the warden-shutdown Opening livelock),
  112 database/write/batch.rs (the rename/commit pipeline — see the unit
  commit; six-file unit because it opened the
  `read_database_with_db`/`From<DefineBatchError>` seams, added
  `Writing.wr_state_changed`, discharged config.rs's Tracer trace half,
  and fixed the Memory backend's with_lookup re-entrancy deadlock), 113
  rts/constants.rs (`FIRST_ANON_ID`; one const, zero markers).
- **Unit 112 (Write/Batch) — the write-path contract for row 116.**
  `rust/glean-db/src/database/write/batch.rs` (1427 lines) is the
  consumer half of the server write pipeline: `writeDatabase`'s
  materialize-after-check order, `validateWriteContent`'s four exact
  messages, `reallyWriteBatch`'s rename under WR_LOCK + ownership +
  `wr_commit` publication, the commit action run AFTER the lock with a
  panic-safe clear/release guard, and `deDupBatch`'s snapshot boundary +
  double `DefineOwnership` substitution. Row 34's non-blocking-peek clause
  is DIVERGED and flagged (blocking `wr_state` because the `FactSet`
  borrow cannot be dropped); the mock-mode release-before-`firstFreeId`
  UAF is a `BUG(port)` with a hoisted-read repro; the lost rename/commit
  overlap is a second `PERF(port)`. Row 116 must wrap the infallible
  `WriteJob::write_content_io` as `|| Ok(...)` (the explicit
  `Result<WriteContent, OpenError>` materializer).
- **Unit 103 (Warden) — the cancellation contract for later consumers.**
  `rust/glean-util/src/util/warden.rs` (1104 lines) ports
  `Glean.Util.Warden`; 3 port todos, one row-117 inventory flag. Haskell's
  `Async` is preemptive (`throwTo`); Rust std has none, so the port is
  COOPERATIVE: `spawn`/`spawn_` take `FnOnce(&CancelToken) -> A` and
  `spawn_daemon`'s `io` takes `&CancelToken` (a signature divergence from
  the source's argument-free `IO a`, ruled in DECISIONS 2026-11-06), and
  `shutdown` signals every task then joins. Consumers whose actions block
  must make the wait interruptible (`CancelToken::wait_timeout`, or
  `recv_timeout` + a token check); otherwise `shutdown` joins unboundedly
  (the TODO at `warden.rs:886`). `Task::wait_timeout` is the image of a
  consumer-side `timeout d $ wait a`; `TaskError::is_cancelled` is the
  `fromException` test.
- **Unit 104 (Database/Types) — the data-model hub.** All 15 exported
  types + `withStorageFor`/`withDefaultStorage`; `Env`'s 42 fields. The
  review's four CRITICALs were all ownership: the source aliases records
  across transactions, so the hub now shares them (`MVar` is an
  Arc-backed `Clone` handle; `env_active: HashMap<Repo, Arc<DB>>`;
  `DBState::Open(Arc<OpenDB>)`; `Option<Arc<Writing>>`;
  `Arc<WriteQueue>/Arc<Derivation>/Arc<Write>/Arc<JanitorRunResult>/
  Arc<Ownership>`). Later units MUST clone the `Arc` and drop the guard
  before running an action — holding `env_active` or a lifecycle guard
  across IO deadlocks the recursive opens. Multi-variable STM
  transactions collapsed to `WriteQueueState`/`WriteQueuesState` with the
  total order `ENV_ACTIVE -> DB -> WRITING -> WRITE_QUEUES ->
  WRITE_QUEUE_STATE` (DECISIONS 2026-11-06). 2 todos, 3 inventory flags
  (rows 33/35/137).
- Open doc-staleness item: `backend/types.rs:255-258`'s sibling-contract
  sentence "These paths do not exist in the tree yet" is stale for
  `crate::backend::retry` (shipped unit 43). types.rs is frozen for
  byte-identity; reword at its next touch (name it in that unit's brief).
  Same class, queued at unit 47's review: `write.rs:19-20`'s "whose parent
  src/query/thrift.rs waits for row 47" is stale (row 47 shipped); reword
  at write.rs's next touch.
- Open Step-4 architecture items (unit 48): the generated-module homes —
  `crate::internal::types` (DECISIONS 2026-10-05 pin; glean-schema's
  Gen/Main.hs is a cross-crate consumer, so the shared generated crate may
  win at Step 4 — the inventory's new internal.thrift row records both
  options) and `thrift::DBVersion` (the A10 one-crate assumption;
  server_config.thrift declares `namespace rust glean_server_config`), plus
  the first-sketched `glean_util::time_sec` seam (unit 48; home unpinned —
  the log-seam treatment). Every failure mode is a compile error, never
  silent.
- Open JSON-parity oracle (unit 48): the generated Meta's serde codec must
  reproduce hsthrift's bytes — oracle (5 sample Metas + the leniency table)
  under `/tmp/opencode/db48-probe/` (I/I2/J outputs) and
  `/tmp/opencode/db48-reviewA/`; measured divergences: U+0008/U+000C escape
  as `\u0008`/`\u000c` in aeson vs `\b`/`\f` in serde (round-trip safe
  both ways), and aeson is lenient top-level (type-skip + default-fill)
  where serde is strict. No inventory JSON_PARITY row exists yet; add one
  when the generated codec lands.
- Open unit-49 fidelity item: `database/catalog/filter.rs`'s `group_f`
  carries the one TODO for cross-group HashMap iteration order (the exact
  Data.Hashable/HAMT order is not reproduced); audit the order-sensitive
  consumers (Backup.hs:123/:132/:137 head selections; Catalog.hs:427-430
  listMostRecent) at their units / Step 6.
- Open unit-50 carry-forwards: `database/catalog/store.rs` records (a) the
  single closed-enum owner for `Some Catalog.Store` (row 54 adds it, row
  85 imports it), (b) row 53's DBError should extend `StoreError` with a
  typed arm, and (c) the `Files.get` double-join source defect
  (Files.hs:90/:94 reads `.../meta/meta`) is to be reproduced bug-for-bug
  at row 64.
- Open policy item: **DEV-006** (queued for the human) — RULEBOOK §3's
  crate-list letter allows `unsafe` only in glean-core; the shipped
  raw-pop-consumer contract (`rts.rs:123-138`) + build.rs/binary.rs RULE §3
  CRATE-SCOPE paragraphs sanction glean-typed's decoder units carrying FFI
  `unsafe` (18/18 SAFETY notes in binary.rs). Default ruling: keep the
  in-file documented exception; amend §3's list or pre-build safe pop
  wrappers in glean-core at Step 4.

### 2.1 Numbering convention (read this before trusting "unit N")

Commits since the 2026-10-16 batch cite the **manifest FILE LINE**
(1-indexed *including* the `source<TAB>target` header) as the unit number:
`unit 39/386` = `sed -n '39p' migration/manifest.tsv` = Service.hs. The
earliest batch (`bf7b43a`…`dfa9cd4`, messages "unit 1..32") used **dispatch
order**; that numbering coincides with manifest lines only through unit 11
and then diverges (e.g. dispatch-16 = `rts.rs` = manifest line 13; dispatch-12
= `bytecode/types.rs` = manifest line 20). Trust §4's file-centric inventory,
not old commit numbers. Going forward: manifest file lines only.

### 2.2 Crate dashboard (shipped / manifest rows)

| crate | shipped | remaining | notes |
|---|---|---|---|
| glean-angle | 7 | 0 | COMPLETE (hash, display, angle/types, schema/{util,types,evolve,resolve}) |
| glean-core | 24 | 5 | FFI/RTS/bytecode layer done + repo/text (51) + ownership (57) + traverse/typecheck (23/24) + disassemble (109) + constants (113) + foreign/json (114); remaining rows 139/278/279 |
| glean-bytecode | 3 | 3 | types.rs + sys_calls (107) + decode (108); generate/{instruction,cpp,haskell} remain |
| glean-typed | 9 | 0 | COMPLETE (lib.rs + Cargo.toml + query-module wiring at lib.rs per the source-shape rule; Angle DSL = unit 44) |
| glean-util | 15 | 13 | rows 27/38/39/40/42/63/68/69/77/78 + 79 config_provider, 80 observed, 81 thrift_source, 102 mutex, 103 warden — plus the crate scaffolding |
| glean-db | 43 | 47 | rows 41/43/45-50 + 52-56/58-62/64-67 + 70-76 + 86-93 + 105 write/queue + 111 database/open + 112 database/write/batch + 115 write/json (database area: exception/repo/catalog(+local files,memory)/acl_config/acl_ownership/storage(+db,+lmdb,+rocks_db)/backup(+backend,mock)/data/batch_location/schema(+compute_ids)/trace/acl_knobs + the Logger/ area + query/codegen + query/typecheck + query/prune + the write queue/batch pair; the TcPred existential collapsed to concrete SrcSpan per DECISIONS 2026-10-24); crate wired per §4.2 (comment-only anticipated deps incl. glean-bytecode) |
| glean-glass | 0 | 88 | not started |
| glean-client | 0 | 27 | not started |
| glean-cli | 0 | 26 | not started |
| glean-schema | 0 | 9 | not started |
| glean-server | 0 | 7 | not started |
| glean-fb303 | 0 | 5 | not started |
| indexers (clang 10, lsif 9, hack 7, haskell 4, angle 4, scip 2, api 2, + 11 singleton crates) | 0 | 49 | not started |
| glean-lsp / glean-storage / glean-registry | 0 | 3 / 2 / 1 | not started |

### 2.3 Blocked

None. Manifest rows 23–24 (`RTS/Traverse.hs`, `RTS/Typecheck.hs`) were
previously deferred because `Glean.RTS.Bytecode.Gen.Issue` is absent from
the surveyed tree; that module EXISTS in the pinned build tree
(`~/glean-build/Glean/glean/hs/Glean/RTS/Bytecode/Gen/Issue.hs`, generated
by Generate/Haskell.hs), so both rows SHIPPED on 2026-11-07 (`ea4b230`
traverse.rs, `24cedba` typecheck.rs) after the two-pass label work landed.
No rows are blocked now.

### 2.4 Next units and the queue

Next: **row 116** (`glean/db/Glean/Database/Writes.hs` -> `glean-db/src/
database/writes.rs`: the writer thread + poll/enqueue surface; its
dependencies 105 queue, 112 batch and 115 JSON are all shipped), then 117
(`CompletePredicates.hs`), 118 (`PredicateStats.hs`), 119 (`BuildInfo.hs`),
120 (`Create.hs`). Row 116 closes the write pipeline: `writerThread`'s
dequeue/done/execute loop, the per-queue counters and latency, the
`WriteJob` execution (wrapping the infallible `write_content_io` as
`|| Ok(...)` for row 112's materializer), `pollBatch`/`pollWaitForWrites`,
and the enqueue entry points that dispatch to `write/queue.rs`.

- Queue correction (2026-10-20, still in force): the old queue jumped from
  72 to 85, which would have forced row 85 (`Database/Config.hs`) to assume
  NINE unshipped modules. Rows 73-82 are now shipped, so the correction has
  paid off ten times.
- The queue command below is authoritative EXCEPT for rows whose file was
  created early as an anchor (110's codegen.rs is the one left; row 92's
  anchor has now been filled). Rows 23/24 have SHIPPED and §2.3 is clear.

Working style: 1–2 units per session, then a records-refresh commit.

Recompute the queue any time (manifest file-line numbers):

```sh
tail -n +2 migration/manifest.tsv | awk -F'\t' '{print NR+1"\t"$2}' |
while IFS=$'\t' read r t; do [ -f "$t" ] || echo "$r $t"; done
```

State check at session start: `git branch --show-current` (must be
`migration/rust-port`), `git status --short` (clean), `git log --oneline -5`.

## 3. How to work a unit

### 3.1 Pipeline (per unit)

1. **Implementer** — translate the one source file to the one target file.
   Header block: ported-from, manifest row, INVENTORY citation(s), dependency
   truth, assumed-imports (pinned to the real compiler/format), sibling-unit
   contracts (real APIs read, never re-declared). Terminal `PORT STATUS`
   trailer: `confidence=… todos=N`, matching actual markers.
2. **Two adversarial reviewers** (separate contexts, assume the port is
   wrong, touch nothing): **A = semantics** (against the pinned source +
   sibling APIs), **B = obedience** (RULEBOOK §2/§3/§4, markers, trailer,
   export lists, abstraction). Reviewers verify against pinned on-disk
   sources, never "verified-by-sibling".
3. **Fixer** — applies CONFIRMED findings only (re-verify each; reviewers can
   be wrong — see §5). Fully mechanical rounds may be fixed INLINE by the
   coordinator.
4. **Commit** — `migration: Step 3 unit N/386 — <target path> (+ reviews,
   inline fix round)`; the body summarizes findings/resolutions. Records
   refreshes are separate commits (`… records refresh — …`).

### 3.2 Dispatch and the fallback (DEV-001/002/003, execution windows)

- Dispatch implementer and reviewers as subagents, **foreground**, at most
  2 per message (5h rolling quota is the binding constraint; some hosts have
  no background agents). Prefer stopping early over rushing review.
- **DEV-001**: when a dispatch fails (quota, ECONNRESET, endpoint outage,
  execution-window expiry), the coordinator performs that role INLINE against
  pinned on-disk sources and logs the substitution in the commit message.
  Adjudication dispatches are covered too.
- **Window expiry**: an interrupted run resumes in a fresh window. Drafts
  persist on disk untouched; on resume re-verify git status/HEAD first;
  re-dispatch cancelled agents WHOLE (a cancelled agent produced NO report —
  never cite one). **Always check the working tree before trusting a failure
  report** — dead-session drafts have been found complete on disk twice
  (units 5, 17).
- **DEV-002**: skeptical re-review of the first batch's ships. **DEV-003**:
  depmap low-link fix (script history; no action pending).

### 3.3 RULEBOOK essentials that bite

- **§0**: never run `cargo build`/`cargo check` in the transcript loop.
  Scratch `rustc --edition 2021 --crate-type lib --emit=metadata <isolated>.rs`
  probes of isolated snippets and GHC probes ARE the sanctioned
  pinned-toolchain evidence pattern.
- Markers `TODO(port):` / `BUG(port):` / `PERF(port):` / `// SAFETY:` are
  load-bearing. Exactly ONE canonical flag line per flagged item; the tally
  block must match the actual count; tally bullets avoid the literal marker
  spellings. Inventory-row divergence gets an INVENTORY-BUG-CANDIDATE flag.
- **§4 export lists cut both ways**: tick the source's export list against
  the target's `pub` items AND check abstraction (a `Foo` exported without
  `(..)` means fields private, constructor reachable only via module fns).
- **§4 assumed imports must be pinned to the real compiler/toolchain**, never
  intuited (thrift `byte` → `Int8`, not `u8` — hsthrift GenUtils.hs:231).
- **§1 thrift row (A10)**: thrift types are generated by build.rs into the
  pinned `glean_thrift` crate; never hand-translate generated code. File-level
  drafts import it as an assumed import.
- Callback-bearing traits that merge `invoke(...)?` must state
  `E: From<FfiError>` at the TRAIT declaration (E0276/E0277 precedent).
  Boxed closure trait objects propagate `'static` (unit 15): use reusable
  `Arc<dyn for<'a> Fn(&mut DecoderEnv<'a>) -> Result<A, DecodeError>>` with
  `'static` bounds on every type param.
- Mutable-handle `Send`/`Sync`: audit every `&self` path (including trait
  impls) before adding. `PERF(port)` is mandated for slow-but-faithful
  copies. Release≡drop semantics must be documented for FFI handles.
- `glean-typed`/`glean-util` scaffolding exists; glean-angle/core/bytecode
  crate scaffolding (Cargo.toml/lib.rs) is owned by Step 4's workspace
  scaffold ("no crate in rust/ compiles yet"; third-party versions pinned at
  Step 4). New glean-util units append their own `pub mod` line to
  `rust/glean-util/src/util.rs`.
- **Direct-child wiring** (rows 46/48 precedent): when a unit creates the
  directory-module file for its area, it declares its OWN direct child
  `pub mod` line immediately (`write.rs` -> `pub mod send_batch;`,
  `database.rs` -> `pub mod meta;`; the glean-typed `query.rs:20`
  shape). Deferred prose contracts (`query.rs` row 47, `write.rs` row 115)
  are only for children whose FILES do not exist yet; when a promised line
  ships, rewrite its contract to the CONSUMED (past-tense) form.
- **Row-49 function-newtype images** (Catalog/Filter.hs): `Value a =
  Value (Item -> a)` -> a fn pointer with bound-free manual
  `Copy`/`Clone` (`Value<A>(fn(&Item) -> A)`), and `Filter a = Filter
  (S.State [Item] a)` -> `Arc<dyn Fn(Vec<Item>) -> (A, Vec<Item>)>` with
  inherent `map`/`and_then`/`pure`/`ap` (the Decoder precedent). `sortOn`
  computes keys once -> `sort_by_cached_key`; `Down` ->
  `std::cmp::Reverse`; `HashMap.fromListWith (++)` combines NEW ++ OLD
  (GHC-probed), so prepend+reverse cancels to input order. Cross-group
  HashMap order stays hash-dependent and gets the single TODO.
- **Log seam** (DECISIONS 2026-10-18; units 45/46/47/48): `glean_util::log`
  consumers write the FINAL call site at the pinned lazy-thunk shape
  (`vlog(level, || msg)`, `log_info(|| msg)`) with a direct import — no
  stand-ins, no port todo; unit 43's stand-in in
  `retry_channel_exception.rs` remains that file's to delete. `Util.Log.Text`
  is the Text-typed twin (Text -> String; laziness is vlog-only).
- **B2 `concurrently`** (first instance: row 47 `query/thrift.rs`): port
  `Async.concurrently` as real `std::thread::scope` pipelining, let-drain
  default, with the mandated `TODO(port): async-cancellation divergence`
  marker at the site (the marker text documents the error preference and
  the drain property); `B: Sync` bounds are the Rust-only price.
- **Generated modules beyond `glean_thrift`**: `Glean.Internal.Types`
  (gen-hs2 of `glean/if/internal.thrift`; NO manifest row) -> assumed
  `crate::internal::types` per DECISIONS 2026-10-05 + the inventory row;
  `Glean.ServerConfig.Types` -> assumed `thrift::DBVersion` (A10 default;
  home open at Step 4); `Util.TimeSec` -> first-sketched
  `glean_util::time_sec` (`Time` + `to_utc_time` consumed; wider surface
  owed). Never hand-write generated code; document assumed shapes in-file
  (RULE §4 B4) with the Step-4 compile-error fallback.
- **Class with IO methods + a shared existential** (row 50): a Haskell
  class whose methods are `a -> … IO` becomes a `&self` trait with
  `Result<_, <Area>Error>` (area-local enum, constructor-shaped
  `Display`/`Error` — the RunQueryError precedent; never rename another
  owner's error type). When one existential value flows across consumers
  (`Some Catalog.Store` -> `Catalog.open` -> `catLocal`), use ONE closed
  enum owned by the trait's module (the SomeBackend placement), added by
  the first consumer with forward references — never one enum per use
  site.

### 3.4 Records discipline

After each batch: a `records refresh` commit covering `migration/cost-log.tsv`
(new row: step, timestamp, wall clock, tokens, subagents, model),
this file's STATUS block, and any supervisor bookkeeping. The supervisor
automation edits `migration/SUPERVISOR.md` in-flight — verify the edit
(CronList), commit it verbatim at records time, and expect the Edit tool's
staleness check to fire on files it touched (re-read and continue).

## 4. Shipped inventory (authoritative — from the git log)

### 4.1 Shipped units

**glean-angle — 7/7 COMPLETE**
- `angle/hash.rs` — `bf7b43a` (dispatch 1; hash linchpin)
- `display.rs` — `5fdf8ec` (dispatch 2)
- `angle/types.rs` — `ac935a1` (dispatch 3; + cross-unit fix `7179c3e`)
- `schema/util.rs` — `551a3c8` draft + `1f9a2fa` completed (manifest line 5; 386 ln)
- `schema/types.rs` — `0ed4aa1` (dispatch 5)
- `schema/evolve.rs` — `669d6c5` (dispatch 6)
- `schema/resolve.rs` — `0159681` (dispatch 7; batch 1 complete)

**glean-core — 24/29**
- `ffi.rs` + `rts/builder.rs` — `fcbca85` (dispatch 8–9); builder allocation
  wording aligned `20c59d4`
- `rts/types.rs` — `6abba13` (dispatch 10)
- `rts/term.rs` — `7179c3e` (dispatch 11)
- `rts/bytecode/supply.rs` + `glean-bytecode/types.rs` — `d8d37d9` (dispatch 12–13)
- `rts/bytecode/code.rs` — `c42f29a` (dispatch 14)
- `rts/foreign/bytecode.rs` — `5784ca8` (dispatch 15)
- `rts.rs` — `4911a6e` (dispatch 16)
- `rts/set.rs` — `ace571d` (dispatch 17)
- `rts/foreign/lookup.rs` — `466f7be` (dispatch 18) + addendum `3083c34`
- `rts/foreign/inventory.rs` + `rts/foreign/subst.rs` — `7f6c2ca` (dispatch 21–22)
- `rts/foreign/define.rs`, `lookup_cache.rs`, `stacked.rs`, `stats.rs` — `3083c34` (dispatch 28–31)
- `rts/foreign/fact_set.rs` — `dfa9cd4` (dispatch 32; `Subst::as_ptr` seam)
- `rts/traverse.rs` — `ea4b230` (line 23; 993 lines — the compiled-traversal surface; the Issue module pinned from the build tree)
- `rts/typecheck.rs` — `24cedba` (line 24; 1816 lines — CompiledTypecheck + check_type/check_signature; 7 mdo knots / 11 bind points via two-pass LabelPlan; review A's pass-1 prediction defect fixed with the tc_leaves_block_empty twin; 46-shape rustc probe sweep)
- `rts/bytecode/disassemble.rs` — `b139bba` (line 109; the two-pass label-identity disassembler; the A1 identity-gate surface)
- `rts/constants.rs` — `a27038c` (line 113; `FIRST_ANON_ID = 2^62`, the anonymous-fact floor; one const, zero markers; both consumer contracts recorded)
- `rts/foreign/json.rs` — `5075280` (line 114; 16 `glean_json_*` externs; owned `Document` + Drop; `Dyn<'a>/Value<'a>` HRTB bracket; `JSONError`; byte-exact escape helpers kept in C++; A7 `unsafe fn` encode_number/escape_*; row-68 cxx-mechanism flag; A PASS WITH MINOR / B PASS WITH MINOR (cites + tally spellings), plus one refuted E0133 suspicion; `todos=2`)

**glean-bytecode — 3/6**: `bytecode/types.rs` (`d8d37d9`), `bytecode/sys_calls.rs` (`3f7be9d`, line 107), `bytecode/decode.rs` (`b8d8435`, line 108).

**glean-typed — 9/9 COMPLETE, crate wired**
- `typed/build.rs` — `e4626cc` (line 15; reusable `Arc<dyn Fn>` decoder)
- `typed/id.rs` — `4382ebe` (line 16; PidOf/IdOf)
- `typed/binary.rs` — `ae1b1eb` (line 17; completed from a dead-session draft)
- `typed/predicate.rs` — `d54cd8a` (line 33)
- `typed/build_fact.rs` — `367f952` (line 34; insertWith NEW++OLD order probe-fixed)
- `typed/fact.rs` — `e879d8a` (line 35; decode_as_fact override verified vs Gen/Haskell.hs:327-328)
- `typed/prim.rs` — `ab55ceb` (line 36; fromNat/toNat Nat↔u64 two's-complement wraps, probe-verified)
- `typed.rs` crate-root facade + `lib.rs` + `Cargo.toml` — `82b4437` (line 37; NAMED re-exports, no globs)
- `query/angle.rs` — `8314b35` (line 44; the typed Angle DSL — last glean-typed row; shipped with the source-shape query wiring at lib.rs/query.rs; 2 reviews + inline fix round incl. the ArrayPrefix E0072 repair `41905c2`)

**glean-util — 10/28, scaffolding shipped**
- `util/vector.rs` — `7f6c2ca` (dispatch 23)
- `util/some.rs` — `4bdf95a` (line 38; ZERO-ITEM decision record + `Cargo.toml`/`lib.rs`/`util.rs` scaffolding, retro-wiring vector.rs; review corrected 3 false record claims and reopened the consumer survey as a tracked TODO — Catalog.Store/Backup.Backend/Site x7/S3BucketApi)
- `util/service.rs` — `db51448` (line 39; the thrift `Service` union surface + `service_from_string` (stack-safe `reads @Int32` transcription) + the module-owned network-uri 2.6.4.2 `parseURI` stand-in (rows 40/166 consumers); 2 reviews + fix round; coordinator re-verified deep nesting vs the pinned GHC reference at N=2M)
- `util/thrift_service.rs` — `495ffac` (line 40; `ThriftServiceOptions` + std `Default` (`def` = all-`None`, GHC-probed), `DbShard`, `IsThriftService<S>: Clone` (5 methods; hand-written `Clone` impl so derived bounds cannot leak `S: Clone`; phantom tag — the all-`S` blanket-impl form is E0282-uninferable, per-tag impls work), `thrift_service` (`Nothing` arm = source's `mkThriftService _ _`), `run_thrift_inefficiently`; TWO first-in-tree ASSUMED-IMPORT sketches: the `glean_thrift` runtime (`ThriftAction` rank-2 `run<P: Protocol, C: ClientChannel<S>>` image of `forall p c`; `ThriftEnv`/`Counter` field-for-field per `Monad.hsc`; `ThriftError` union; CONTRACT: actions are SINGLE-USE) plus the `Util.EventBase` kit contract (opaque handle; infallible init; CONSUMING destroy; no kit `Drop`) with this file owning the `pub with_event_base_dataplane` bracket (parse_uri precedent; destroy-exactly-once incl. panic/nested); zero `unsafe` in-file, §3-letter kit situation flagged in-block (DEV-006 class); 2 reviews (A: deliverable compiled VERBATIM against an independent kit stub; B: PASS W/ MINOR) + fix round (evidence persisted under `/tmp/opencode/ts-probe/`). CARRY-FORWARD: units 166/167 add `+ Clone` on action reuse (E0382-reproduced, `Remote.withShard` fallback); the kit must pin stored-handle ownership before Remote/Glass/CLI/Sharding land — not `Clone`)
- `util/retry_channel_exception.rs` — `3063cc5` (line 42; `RetryPolicy` + `retry_channel_exceptions`; surface amended post-ship at `42117fc` (`&RetryPolicy` + `Box<dyn Fn>` — DECISIONS.md 2026-10-18); carries the private `log_warning` stand-in + TODO, which this refresh's log-seam ruling scopes to that file's own deletion — see §2)
- `util/io.rs` — `dd316cf` (line 63; read/write/withTempFile/backupOnError; the HandleIO classification row)
- `impl/memory_reader.rs` — `508d3f3` (line 68; the OSS stub `totalMemCapacityKB = return Nothing` -> `total_mem_capacity_kb() -> Option<i64>`, no Result because the IO is total; NEW `Impl/` area carrying the migration's first raw-identifier module `pub mod r#impl;`; reviewer A PASS WITH MINOR with 13 citation fixes applied; reviewer B 429'd, inline pass)
- `util/disk.rs` — `d96790c` (line 69; the `df --output=<field> -B1 '<path>'` shell-out: `/bin/sh -c`, stderr inherited, byte-exact `readCreateProcess: <cmd> (exit N)` parity, GHC panic messages for `(!! 1)`/`read`; one reproduced shell-quoting defect with an injection repro plus six documented divergences; two follow-up commits applied reviewer A's five and reviewer B's seven findings, incl. the `": failed"` Show suffix settled by `981f518` after a GHC 9.4.7 probe)
- `test_runner.rs` — `40fa39c` (line 77; ZERO-ITEM decision record for `github/TestRunner.hs`: DECISIONS §4 + RULEBOOK §3, the importer survey, and the sibling contract that row 78 drops `withUnitTestOptions`)
- `init.rs` — `64f6ff8` (line 78; `folly_init` — current_exe + `--logtostderr` + args, NULL-terminated, argc = 1 + length args — `folly_uninit` (empty), `with_unit_test` (`id`), and the `$(mangle ...)` splice as a manual extern with `#[link_name = "_ZN5folly20unsafe_unscoped_initEPiPPPcb"]`; TWO port todos: the parser surface (withOptions/withOptionsGen/InitOptions/parserInfo/set*) owed to the first program-entry unit because `Util.OptParse`, `Util.Text`, `Util.Control.Exception` and `Mangle.TH` are not in this tree, and inventory row 48's open folly question; `confidence=medium todos=2`; INLINE review per DEV-001)
- `util/config_provider.rs` — `ebe1796` (line 79; the ConfigProvider interface: trait + `Options`/`Subscription<T>` associated types, `TestConfigProvider`, `NullConfigProvider` with byte-identical ErrorCall panics; `Deserializer`/`ConfigPath`/`ConfigError` images; the parser method deferred (optparse-applicative absent); two port todos; amended by `c63bf3a`)
- `util/observed.rs` — `bf5bb09` (line 80; Mutex-backed value + callback chain, `changing_value`/`fixed_value`/`do_on_update`/`map`, seven divergences; amended by `c63bf3a` with `changing_value_deferred` and the `Option<&A>` update argument)
- `util/thrift_source.rs` — `829909d` (line 81; the rank-2 record re-expressed as two boxed closures + the C parameter, `value`/`once`/`changes`/`mutable`/`config*`/`file*`/`parse*`/`generic_config`, `ThriftSourceException`, `CancelOnDrop`, the deferred Observed, seven divergences; inline review corrected ~every cite and added the `Deserializer` re-export; probe green)
- AMENDMENT `c63bf3a` (units 79/80): Arc deserializer, fallible subscribe callback, deferred Observed — all three driven by row 81's call sites.

**glean-db — 43/90, crate wired**
- `backend/types.rs` — `1aed2f6` (line 41; the `Backend` class + `BackendError` + `until_done`; shipped with lib.rs/backend.rs/Cargo.toml scaffolding + the first `glean_thrift` assumed-import sketch; 2 reviews + 15 inline cite/contract fixes)
- `backend/retry.rs` — `63fd4fb` (line 43; RetryWrites/RetryReads wrappers + the lossless `ThriftError::Service` round-trip bridge; reviews + inline fix round; supplies the carrier encoding unit 46's BatchAlreadyProcessed downcast consumes)
- `query/thrift/internal.rs` — `b0f22b9` (line 45; decode_results/display/combinators/stats helpers; shipped `pub mod query;` + src/query.rs recording row 47's contract; 2 reviews + inline doc fixes)
- `write/send_batch.rs` — `431dee2` (line 46; the synchronous write layer, 6 exports; shipped `pub mod write;` + src/write.rs, which declares `pub mod send_batch;` and records row 115's future `pub mod json;`; reviewer A caught the initially missing inner declaration; the NaN sleep docs were corrected to a no-divergence note against the runtime probe)
- `query/thrift.rs` — `3e2be5a` (line 47; the query facade (19/19 exports) + the area link — src/query.rs declares `pub mod thrift;`, the file declares `pub mod internal;`; the migration's FIRST `Async.concurrently` port: std::thread::scope pipelining + the B2 let-drain marker, both-fail preferring the processing error (site-documented); reviewer A compiled and ran the REAL facade against a mock backend; 2 reviews + fix round)
- `database/meta.rs` — `67cf160` (line 48; the DB metadata layer (21/21 exports) + the database-area wiring (`pub mod database;` + src/database.rs declaring `pub mod meta;`); the generated-module dispositions (crate::internal::types per DECISIONS vs the glean-schema cross-crate tension, thrift::DBVersion per A10) and the first `glean_util::time_sec` seam sketch; the Meta-JSON ground-truth oracle captured for the serde obligation; reviewer A reproduced the rounding/ACL/Database mappings byte-exactly against the real generated Haskell packages; 2 reviews + fix round incl. the Meta(..) re-export)
- `database/catalog/filter.rs` — `9874c48` (line 49; the catalog filter DSL (23/23 exports); `Value` -> a fn pointer with bound-free manual `Copy`/`Clone`, `Filter` -> `Arc<dyn Fn(Vec<Item>) -> (A, Vec<Item>)>` with `map`/`and_then`/`pure`/`ap`; `groupF` carries the one TODO for cross-group HashMap order (Backup.hs:123/:132/:137 and Catalog.hs:427-430 audit); `sortF` uses `sort_by_cached_key` + `std::cmp::Reverse`; wiring: `pub mod catalog;` in database.rs + the new catalog.rs declaring `pub mod filter;`; reviewer A/B dispatch hit 429 twice, both reviews performed INLINE per DEV-001; inline fix round)
- `database/catalog/store.rs` — `0461423` (line 50; the `Store` class (1/1 source export) -> `pub trait Store` with five `&self` methods; `IO` -> `Result<_, StoreError>` (`Io`/`Other`, constructor-shaped `Display` + `Error`, RunQueryError precedent); `Repo`/`Meta` by reference, `list` returns an owned HashMap (one PERF marker for the deep clone); ONE closed enum for the `Some Catalog.Store` / `forall local. Store local => Catalog` sites, owned by this module and added by row 54; wiring: `pub mod store;` appended in catalog.rs; 2 reviews (A: PARTIAL, B: PASS WITH MINOR) + fix round incl. the catchAll correction and the Files `get` double-join carry-forward)
- `repo/text.rs` — `6ce4e79` (line 51; the 8 pure Repo text helpers; NEW `repo/` area: src/repo.rs declares `pub mod text;`, crate-root `pub mod repo;` recorded as a Step-4 contract)
- `database/repo.rs` — `94787f9` (line 52; `databasePath`/`databaseSubdir`/`inRepo` + the `</>` image; row 51's trailer fix rode along)
- `database/exception.rs` — `84bbbba` (line 53; `DbError` Msg/Other, `dbException`/`dbError`, `DBAlreadyExists` From/TryFrom; the single error funnel)
- `database/catalog.rs` — `5789c9a` (line 54; the Catalog layer: closed `CatalogStore`/`Some Catalog.Store` enum, `Catalog` record, `startRestoring`/restore paths; wiring `pub mod catalog;`)
- `database/acl_config.rs` — `b127b29` (line 55; ACL config parse/merge; A/B reviews inline)
- `database/backup/backend.rs` — `3e37497` (line 56; `Data`/`RestoreSource`/`remove_path_forcibly`/`next_unique`/`RemoveOnDrop` seams; A/B reviews inline)
- `rts/foreign/ownership.rs` — `b19c72e` (line 57; Ownership/ComputedOwnership/DefineOwnership/Slice, UnitIterator, compute/computeDerivedOwnership, 48 unsafe constructs itemized; 2 reviews + fix round)
- `database/storage.rs` — `311e6af` (line 58; the `Storage`/`DatabaseOps` traits, Mode/CreateSchema/WriteLock, canOpenVersion/currentVersion, withMaterializedFile; the Some DatabaseOps forwarding impls deferred to row 104)
- `database/acl_ownership.rs` — `2d1dfd4` (line 59; augmentWithACL; `From<FfiError> for DbError` seam)
- `database/data.rs` — `8ec2141` (line 60; the Data record)
- `database/backup/mock.rs` — `c1b69d5` (line 61; the in-memory backup backend; Send+Sync carry-forward)
- `database/batch_location.rs` — `624a030` (line 62; BatchLocation parse/render)
- `catalog/local/files.rs` — `4cb683c` (line 64; the Files backend; reproduces the `.../meta/meta` double-join with a source-defect marker; adds `StoreError::Db`)
- `catalog/local/memory.rs` — `0fa926e` (line 65; `Mutex<HashMap<Repo,Meta>>` per the STM_GROUP row; closes the CatalogStore enum)
- `schema/compute_ids.rs` — `ca5a639` (line 66; the schema hasher: Tarjan SCCs, Data.Binary encodings, Text-vs-[Char] cross-unit correction; 1 TODO for old-binary schema-id parity)
- `storage/db.rs` — `21505c8` (line 67; the RocksDB DatabaseOps layer: 29 externs incl. the shared `database_free`, `DB::from_raw` owns the finalizer, checkpoint bracketOnError + makeAbsolute normalise; 2 A/B reviews 429'd, inline review)
- `storage/memory.rs` — `f88e113` (line 71; the in-memory backend: Memory over Mutex<HashMap<Repo, Arc<MemoryDb>>>, MemoryDb { Mutex<FactSet>, Mutex<byte map> }, all 37 trait methods with the source's stubs preserved byte-for-byte; STM->Mutex with the read+insert critical section; the !Send propagation recorded as a TODO(port) for rows 104/85; INVENTORY-BUG-CANDIDATE row 30 for the sketch's missing dbFacts; reviewer A found no behavioural mismatch (1 major: the TODO's owner, plus three citation errors and nine nits) and reviewer B found the same !Send marker gap plus 6 minor + 5 nits — all applied; probe A-L green); AMENDED by row 112 (`75cd2b9`): `with_lookup` no longer holds the `facts` mutex across its callback — the write path commits from inside the readDatabase lookup bracket and a non-reentrant mutex self-deadlocked every Memory write; the FactSet pointer is stable in `Arc<MemoryDb>` and the backend is !Send/!Sync, matching `Memory.hs:89/:107`'s unguarded dbFacts)
- `storage/lmdb.rs` — `640c94c` (line 70; the LMDB engine: `LMDB{root, max_disk_size}`, the full `Storage`/`DatabaseOps`/`CanLookup` surface, the squashfs open path through `glean_lmdb_container_open` + `open_database`, and the `doesDirectoryExist`-on-a-file guard bug reproduced; NO second finalizer — `DB::from_raw` (row 67) stays the one owner; three new `storage.rs` seams with a bounded mkdtemp retry; eight divergences incl. `delegate_ctlc`; reviewer A PASS WITH MINOR (7 minor + 9 nit, all applied — manifest rows 19/11, DBVersion cite, the ": failed" text, `doesFileExist` vs `is_file` for FIFOs, withCString truncating at NUL instead of panicking, takeDirectory's all-separator caveat, ffi.h/ffi.cpp/io.rs ranges) and reviewer B PASS (3 minor + 3 nit, all applied; its Container finding updated row 67's `db.rs` comment to name the borrow-vs-owned roles); probe A-L green)
- `storage/rocks_db.rs` — `7d7c282` (line 72; the RocksDB engine, row 70's twin: `Cache` as a `ForeignPtr` + the file's one `unsafe impl Object` (the only real owner of `glean_rocksdb_free_cache`), the f32 ties-to-even `cacheSize`, the cache-flagged container open (still `DB::from_raw`, so no second finalizer), the tar restore/backup pair through `findExecutable` + `Command::output` (NOT `call_process`: different error text, no argv quoting), and `restoreFromDir`'s db-vs-backup choice, with `take_directory` promoted out of lmdb.rs into storage.rs; 11 SAFETY notes, seven divergences; both review dispatches hung past the window and were interrupted, so both reviews were performed INLINE per DEV-001 — that round fixed the tar-stderr decode (locale `String` from `readProcessWithExitCode` vs `BS.Char8.unpack`: `from_utf8_lossy` for `tar`, `latin1()` only for the stream path), made `unTarFromHandle` reap the child on a stderr read failure, and corrected the header's extern count / outbound tally / SAFETY count; probe A-R green)
- `database/trace.rs` — `2fb1133` (line 73; `GleanTrace` (6 variants: Write/Enqueue/Download/StorageRestore/SiteRestore/FinishRestore), `WriteTraceEvent` -> Display "input"/"rename"/"commit", `EnqueueTraceEvent` -> Display printing the constructor name verbatim (`fromString . show`); boxed payloads for the Haskell cons cells; NO derives, two Display impls; zero inventory rows — verified by path and symbol greps; no FFI/IO/unsafe; INLINE review per DEV-001)
- `logger/database.rs` — `6a557f5` (line 74; `GleanDatabaseLogger` as an OBJECT-SAFE trait with one `run_log` method, `GleanDatabaseLog` with 14 constructors (`GleanDatabaseLogAnd(Box<…>, Box<…>)` for the cons cell), `combine`/`Default`, `NullGleanDatabaseLogger`; two divergences: `IO ()` -> `()` panics where Haskell throws, and the Box indirection)
- `logger/server.rs` — `8cff3e4` (line 75; `GleanServerLog` with 41 constructors (Empty, And, 39 fields incl. `SetTimeElapsed(f64)`, `SetFullScans(Vec<String>)`), the object-safe `GleanServerLogger`, `combine`/`Default`, `NullGleanServerLogger`; same two divergences as row 74; the Rust-only `logger.rs` area module declares both and carries both wiring contracts — glean-db lib.rs gains `pub mod logger;` (coverage four -> five))
- `database/acl_knobs.rs` — `c52dbc1` (line 76; `acl_calculate_enabled`/`acl_check_enabled`/`acl_local_testing_allowed`, all `-> bool` returning `false`; kept as FNS not consts because the source re-runs an IO action, and the sibling contract records that Config.hs:254-255 store the ACTIONS, so row 85 needs `fn() -> bool`)
- `default_configs.rs` — `c4cd47f` (line 82; the four OSS defaults, the first github straggler at the glean-db crate root; `SchemaLocation::Dir` assumed spelling; inline review fixed the `glean_util::util::` paths)
- `util/shard_manager.rs` — `e2cda1f` (line 83; `ShardManager` record + `BaseOfStack`, `no_sharding`, the three `shard_by*` constructors, and `SomeShardManager` as a closed enum (`NoSharding(ShardManager<NoSharding>)` | `Text(ShardManager<String>)`); `counters_for_shard_sizes` returns empty per source; wiring appended in util.rs)
- `database/config.rs` — `59c1d9e` (line 85; the integration row: DataStore + file/tmp/memory constructors with the rank-2 withStorage as a generic method over an erased scoped callback, Config<C> over ConfigProvider (20 fields, Default + field-wise Semigroup + Show), DebugFlags, the whole schema pipeline (SchemaIndex/ProcessedSchema, ThriftSource sources, checkVersions, parseSchemaDir/Index, catSchemaFiles, schemaLocation, loadSchemaIndex, processSchema*) and a hand-written std-only options parser (12 flags); A PARTIAL / B PASS WITH MINOR — 3 majors applied (E0382 use-after-move in file_data_store, the SchemaLocation two-owner conflict now a TODO, the false "!Send resolved" claim), plus optparse flag-combination parity, constructor-shaped SchemaError Display, doesFileExist-equivalent directory walk, cite corrections (row 132 for Env.hs, four off-by-one Default cites) and the stale Tracer note in trace.rs; 1 refuted (row 125's consts point is satisfied by SCHEMA_SOURCE_DIR); 7 TODO(port), 0 BUG/PERF/SAFETY; rustc probe shows only unresolved-crate errors, rustfmt clean)
- `query/codegen/query_regs.rs` — `6ae627f` (line 86; the `QueryRegs` record of bytecode-emitter fields, register widths preserved through the shipped `Register<TyTag>` image; row 86 also created `query/codegen.rs`)
- `query/codegen/types.rs` — `786960e` (line 87; the codegen vocabulary: Var/Typed/Match/TcTerm and friends; inline fix round)
- `query/typecheck/types.rs` — `f0d9a38` (line 88; the typecheck vocabulary; the TcPred existential collapsed to concrete SrcSpan per DECISIONS 2026-10-24, with the fieldless-variant image pre-analysed for rows 90/91/92)
- `database/schema/types.rs` — `fb30db2` (line 89; the DbSchema vocabulary — DbSchema + caches, PredicateDetails/TypeDetails, QueryTransformations, the lookup layer; the E0072 infinite-size repair `a4b1b83` boxed ExpandedType's payload)
- `query/typecheck.rs` — `a39b3d0` (line 92; 2933 lines in the file that already existed as row 88's anchor — the whole Typecheck.hs port: typecheck/typecheckDeriving, inferQuery, typecheckStatement, inferExpr (30 arms), typecheckPattern (37 arms), the variable machinery, promote/demote/resolvePromote and the negation walkers; A PARTIAL / B PARTIAL — the CRITICAL was a FALSE BUG(port): the source's `ord` is a never-forced cyclic thunk, so ordinary `!(a; b)` negations typecheck while the port panicked; the arm now binds Unordered and the marker is gone. Also flagged typecheck_deriving's inexpressible by-value TcEnv/PredicateDetails/ToRtsType (TODO owned by rows 98/144), corrected the show_doc TODO's mechanism, and fixed the DbSchema owner rows; 4 TODO(port), 0 BUG, 1 PERF)
- `query/typecheck/unify.rs` — `b001fb0` (line 91; 1532 lines — the 41-clause `unify` (source order, guards fall through), `apply`/`extend` with apply-first cycle avoidance, `resolve_has`, and the zonk family; first consumer of row 90's monad image; the `Map.mergeA` image (clone left, ascending shared-key unify, right-only insert, left value kept) was CONFIRMED empirically with a pinned-GHC containers probe; A PASS WITH MINOR / B PASS WITH MINOR — the show_doc TODO corrected (show(Doc) does not escape; the gaps are layoutPretty's 80-col ribbon and SLine's dropped indent), import/caller cites fixed, TUPLE_FIELD const used, PERF widened to all three clone sites; 1 refuted (no "42 clauses" claim existed); 1 TODO(port), 1 PERF(port))
- `query/typecheck/monad.rs` — `7bbd619` (line 90; `T<A> = Result<A, Doc>` + explicit `&mut TypecheckState`, FnOnce for unevaluated actions; TypecheckState's 17 fields, TcOpts/TcEnv/TcMode, initialTypecheckState, freshTyVar*, mkWild, the error helpers; A PASS WITH MINOR / B PASS WITH MINOR — 4 phantom RULEBOOK cites replaced with the real authorities, the false "every T-returning fn takes &mut" claim fixed, the HashSet-order divergence promoted to a TODO owned by row 92, the ToRtsType 'static capture contract added for rows 91/92; 1 refuted (:826 is :828); 3 TODO(port))
- `database/types.rs` — `f1aa12e` (line 104; the data-model hub: `Writing`/`WriteState` (row 34's merged lock) + `wr_state_changed` since row 112, `Env`'s 42 fields, `DB`/`DbLifecycle` (row 26's split), the closed `SomeDatabaseOps`/`Storage` dispatchers; 2 TODO + 3 INVENTORY-BUG-CANDIDATE; reviews + fix round)
- `database/write/queue.rs` — `2db2dfd` (line 105; the write queue: `Mutex<WriteQueueState>` + Condvar, enqueue/reserve/commit accounting, the materializer's interim `panic_any` image, the memory check; row 35's sketch DIVERGED/flagged; 2 TODO + 1 IBC + 2 BUG; reviews + fix round)
- `database/open.rs` — `39c2cde` (line 111; 2716 lines — the DB lifecycle state machine: withOpenDatabase family, newDB/acquireDB/releaseDB, schema_updated, ACL slices, setupSchema/SetupWriting, asyncOpenDB; review A caught 2 CRITICALs — release_db's concurrent re-acquire race and commit_schema_update's always-failing Arc::try_unwrap schema swap — plus the warden-shutdown Opening livelock; review B obedient; 12/12 fix round + coordinator follow-ups; 6 TODO + 6 IBC; also the row-112 seams `read_database_with_db` + `From<DefineBatchError>` and the `wr_state_changed` construction site)
- `write/json.rs` — `369cc2f` (line 115; 1783 lines — the JSON importer: `buildJsonBatch`/`syncWriteJsonBatch`/`writeJsonBatch`, row-43 `JsonImporter` (owned struct, no locks), the full type-directed `jsonToTerm`/`defaultValue` decision tree, the lenient hsthrift Base64 decoder, and the flat-branch `show_doc`; adds the nine safe `push_*` wrappers to rts.rs (row-115 seam, Err not abort) and DISCHARGES row 114's callback-FfiError TODO; A PASS WITH MINOR (nested {"id":0} context + push_fact `&mut` aliasing) / B PASS WITH MINOR (cites/tally), `todos=1`, BUG 1)
- `database/write/batch.rs` — `75cd2b9` (line 112; 1427 lines — syncWriteDatabase/syncWriteContentDatabase/writeDatabase, validateWriteContent's four exact messages, reallyWriteBatch's rename/ownership/two-phase commit, deDupBatch's snapshot + double subst; row 34's blocking-peek divergence flagged ×3, mock-mode UAF as BUG, lost rename/commit overlap as PERF; A PARTIAL (Memory self-deadlock fixed) / B PASS WITH MINOR (cites); `todos=0`, BUG 1, PERF 2, IBC 3)
- `util/trace.rs` — `c95868e` (line 84; `Listener` as ONE erased `dyn Any` sink + `combine`/`Default`, `listener`/`recorder`/`notify`, and the `Expect` algebra with the `expect` matcher over mpsc + VecDeque; A PARTIAL / B PARTIAL — 4 majors applied: the row-116 divergence flag, the STM rollback window at 4 notify sites, the `A: Clone` bound (with `expect` split into a bound-free impl), and the SIBLING-UNIT CONTRACTS block; 1 refuted (the "row 79/80" cite challenge — both are manifest units); 1 PERF(port), 1 INVENTORY-BUG-CANDIDATE, 0 TODO; rustc -D warnings + rustfmt clean)

### 4.2 Immediate next-unit orientation (row 116 — NEXT UP)

**Row 116**: `glean/db/Glean/Database/Writes.hs` (452 lines) →
`rust/glean-db/src/database/writes.rs`. Orientation only — brief it fresh
per §3.1.

- ELEVEN exports (`Writes.hs:33-45`): `enqueueBatch`, `enqueueJsonBatch`,
  `enqueueBatchDescriptor`, `enqueueCheckpoint`, `pollBatch`,
  `pollWaitForWrites`, `writerThread`, `reportEnvWritesStats`,
  `deleteWriteQueues`, `batchOwnedSize`, `batchDependenciesSize`. Private:
  `done`, `handler`, `dequeue`, `dequeueLoop`, `execute`, `batchSize`,
  `storableSize`, `emptyEnvWritesStats`, `getWriteTimeout`, `k`, plus the
  trace/stats helpers.
- Dependencies SHIPPED: row 105 `database/write/queue.rs` (the queue and
  the enqueue helpers), row 112 `database/write/batch.rs` (`write_database`;
  its materializer is `FnOnce() -> Result<WriteContent, OpenError>` — row
  116 wraps the infallible `WriteJob::write_content_io` as `|| Ok(...)`),
  row 115 `write/json.rs` (`write_json_batch`/`build_json_batch`),
  `database/open.rs`, `database/trace.rs`, `write/stats.rs` (the
  failed/succeeded/enqueued/rejected counters), `database/types.rs`
  (`WriteJob`/`WriteQueue`/`WriteQueues`, the completion `MVar`).
- The loop shape: `writerThread = mask $ \restore -> forever $ handler
  restore $ void $ tryBracket dequeue done execute` — `tryBracket` is
  backend/types.rs's shipped image; `handler` catches `UnknownDatabase`
  silently and logs everything else; `dequeue` is the round-robin STM
  selection (`dequeueLoop`), `execute` pattern-matches `WriteJob` vs
  `WriteCheckpoint`, `done` updates the four counters + latency and then
  `tryPutMVar writeDone` (the SOURCE's ordering comment is load-bearing:
  counters BEFORE the MVar or finish can see active /= 0).
- `enqueueBatch`/`enqueueJsonBatch`/`enqueueBatchDescriptor` dispatch to
  `write/queue.rs`'s `enqueue_write`/`enqueue_batch_descriptor_*`; the
  `remember` flag picks the `writeDone` MVar storage; `pollBatch`/`pollWait`
  read it with `System.Timeout` (`timeout` -> `recv_timeout` on the MVar).
- Trace: `traceMsg envTracer (GleanTraceEnqueue repo event size)` — the
  Tracer trace half is SHIPPED (config.rs, row 112 discharged the TODO).
- Sibling warning: `WriteJob`'s `Env`-capturing closures carry the `!Send`
  TODO (rows 71/104); note how the row expresses (or defers) the `Send`
  boundary.
- Wiring: append `pub mod writes;` to `rust/glean-db/src/database.rs`
  (direct child of database/, NOT of write/).
- Inventory: grep `Database/Writes.hs` across `migration/inventory*.tsv`
  (rows 36 and 118 are the known ones: writerThread counters + Async
  input). Follow them or flag; the Async/MVar cancellation images are in
  RULE §2 (B2 let-drain, TMVar -> Mutex+Condvar).

Then 117 `CompletePredicates.hs`, 118 `PredicateStats.hs`, 119
`BuildInfo.hs`, 120 `Create.hs`.

## 5. Operational lessons (behavior-changing; carried forward)

1. **Never trust memory, briefs, or sibling claims over the pinned source.**
   Verify cites with `sed`/`grep` before repeating them. This binds REVIEWERS
   too: unit 33's reviewer proposed thrift "corrections" that were wrong; the
   fixer's refutation stood. A reviewer's own line-number claims get verified
   before application. Reviewer PROSE can also slip where their raw harness
   evidence is right (unit 39: a report line said `Tier` for an input its own
   harness logged as `Uri`) — re-derive decisive claims from the raw evidence.
2. **Briefs pin APIs and cites; a semantics claim needs a probe or a library
   cite.** (Unit 34: `insertWith` combines f NEW OLD — the brief's
   old++new was wrong; pinned-GHC probe caught it. Unit 35: `Fact` field 2 is
   `Value`, not `Byte`.)
3. **Assumed-import images must match the pinned compiler** (Byte→Int8 above).
4. **Export-list completeness cuts both ways** (unit 18 addendum: a missing
   `withCanLookup` restored at `3083c34`; abstraction checks per §3.3).
5. **Stale reports happen**: subagents have reported "blocked" with complete
   drafts on disk, and block-reports can predate the fixer. Check the tree;
   re-verify before restarting work.
6. **Mutable-handle Send/Sync audit** (unit 32: `unsafe impl Send/Sync` was
   correctly removed for FactSet — define_batch mutates through `&self`).
7. **PERF(port) for slow-but-faithful copies**; document release≡drop for
   handles; keep raw-pop unsafe behind documented contracts.
8. **Marker-grep hygiene**: one canonical flag line per item; tallies match
   reality; avoid literal marker spellings inside the tally block.
9. **Cost/quota**: prefer 1–2 well-reviewed units per session; dispatch
   foreground; stagger fan-outs (2 at a time); records-refresh commits keep
   the budget visible.
10. **Kit sketches' CONTRACT lines and probe artifacts are deliverables.**
    A first-consumer assumed-import sketch must spell its downstream
    obligations: unit 40's thrift actions are SINGLE-USE (`run(self)`) →
    units 166/167 add `+ Clone` at reuse sites (E0382-reproduced at
    `Remote.withShard`'s default fallback path), and the event-base kit must
    pin STORED-handle ownership before Remote/Glass/CLI/Sharding land (not
    `Clone` — that double-destroys). Carry both into §4.1 and the consumer's
    brief. And every probe a comment cites must exist on disk (review B-6
    killed a dangling "record in the port log" pointer): persist transcripts
    under `/tmp/opencode/ts-probe/` and cite the path.
11. **rustfmt hygiene on crate roots**: never bare-`rustfmt` a lib.rs or
    module-root draft — rustfmt traverses the module tree and rewrites
    sibling files (unit 46 hit this; the siblings had to be restored
    byte-exactly from HEAD). Use `rustfmt --edition 2021 --check --config
    skip_children=true` for crate roots, and after ANY rustfmt run verify
    the untouched siblings via `git status` + md5 against `git show
    HEAD:<path>`.

## 6. Infrastructure and environment

| Artifact | Path |
|---|---|
| Scope, gates, adjudications | `migration/DECISIONS.md` |
| Constitution | `migration/RULEBOOK.md` (v0.3) |
| Unattended-session manual | `migration/RUNBOOK.md` |
| Idle-queue scheduler spec | `migration/SUPERVISOR.md` |
| Cost log | `migration/cost-log.tsv` |
| Unit manifest (386) | `migration/manifest.tsv` |
| Inventories (main + ffi/protocol/sites/stm/codeflow) | `migration/inventory*.tsv` |
| Depmap (script + edges/crates/cycles/order) | `migration/depmap/`, `migration/scripts/` |
| Allium spec corpus (7 surfaces) | `migration/spec/*.allium` |
| Judge (Step 6 referee) | `migration/judge/{judge.py,README.md,impls.sh,mock-glean.py,cases/}` |
| Stress-test reports (Step 2) | `migration/stress-test/` |

- **Toolchains**: GHC 9.4.7 at `~/glean-build/ghc-9.4.7-install/bin/ghc`
  (semantics probes); rustc for scratch snippet probes (no cargo in-loop);
  `allium check` gates spec edits.
- **Build tree**: `~/glean-build/` (separate copy — NEVER build Haskell in
  the surveyed repo). Old binary:
  `~/glean-build/Glean/dist-newstyle/build/x86_64-linux/ghc-9.4.7/glean-0.2.0.1/x/glean/build/glean/glean`
  (needs `LD_LIBRARY_PATH=$HOME/.hsthrift/lib` and
  `--schema ~/glean-build/Glean/glean/schema/source`).
- **Rust tree**: `rust/{glean-angle,glean-bytecode,glean-core,glean-typed,glean-util}`;
  `Cargo.toml` exists for glean-typed + glean-util only (Step 4 owns the rest);
  `rust/glean-angle/tests/hash.rs` is the first re-expressed test (tests are
  not translated 1:1; RULE §4).
- **Automation**: idle-queue supervisor automation
  `automation-a60b5841-7b60-43c2-9cc6-47a58c624c40` (spec: SUPERVISOR.md);
  old worker automation deleted. Unattended runs follow RUNBOOK.md.

## 7. History: gates, judge, build baseline

- **Step 0b judge validation**: old-code `validate-old` 6/6 (real binary
  reproduces the upstream golden); mutation selftest 5/5 CAUGHT with expected
  sensitivity boundaries; determinism 6/6; adversarial review fixed 10
  findings. (Residual nice-to-have: transforms re-review — not gate-blocking.)
- **Step 3 fan-out** authorized 2026-10-07 ("continue 1 2 3"): serial
  background dispatch cargo-culted then amended for quota (foreground, 2 at a
  time); DEV-002 skeptic re-review in batch 1.
- **Build baseline** (measured, 20 cores / 91 GB / Ubuntu 26.04): cold path
  ≈ 62 min machine time — GHC bindist ~6, getdeps fmt/fast_float/folly ~18,
  pcre 8.39 self-build ~3, codegen ~2, `cabal build all` ~34 (58 pkgs; 65
  test-suites; excludes glean-clang + thrift-tests). Script
  `~/glean-build/attempt6.sh` (idempotent, resumable); fixes (Boost 1.90 /
  folly-clib flags / remove system libfmt-dev / `--schema` at runtime) are
  recorded there and in the build log `~/glean-build/build-baseline.log`.

## 8. Gotchas

- The surveyed repo `Glean/` is where migration artifacts + `rust/` drafts
  live (branch `migration/rust-port`); the Haskell BUILD copy is
  `~/glean-build/Glean` — never build Haskell in the surveyed repo.
- `.query` files are YAML: `query`, `recursive` (default true),
  `max_results`, `transform: [name, arg, ...]`. The CLI cannot express
  `recursive: false`, `derive`, or `no_base64_binary`; the Rust CLI must add
  them (requirements in `migration/judge/judge.py` docstring).
- `src.File`'s key is a bare Text: patterns are `src.File "foo"`, NOT
  `src.File { key = "foo" }` (type error).
- Reviews run against PINNED on-disk sources; absolute paths under
  `/home/nzinfo/src.parser` are blocked for tooling — use repo-relative paths.
- Subagent dispatch hits a 5h rolling quota; on endpoint outage/rate limits,
  DEV-001 inline execution applies (log it in the commit message).
