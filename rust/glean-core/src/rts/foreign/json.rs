// Copyright (c) Meta Platforms, Inc. and affiliates.
// All rights reserved.
//
// This source code is licensed under the BSD-style license found in the
// LICENSE file in the root directory of this source tree.

// JSON — parse JSON into a C++ `folly::dynamic` document, walk it as
// borrowed views, and emit JSON through the RTS's byte-exact escape tables.
//
// Ported from `glean/hs/Glean/RTS/Foreign/JSON.hs` (265 lines).
//
// Manifest unit: rust/glean-core/src/rts/foreign/json.rs
// (migration/manifest.tsv line 114: `glean/hs/Glean/RTS/Foreign/JSON.hs ->
// rust/glean-core/src/rts/foreign/json.rs`, crate glean-core). RULE §4: one
// source file -> one target file; the manifest path is authoritative.
//
// ABI truth (read, not assumed): glean/rts/json.h and glean/rts/json.cpp.
//   json.h:18-19     — the two opaque handle typedefs (`glean_json_document_t`,
//                      `glean_json_value_t`)
//   json.h:21-25     — glean_json_parse(text, size, rec_limit, document**)
//                      -> const char*  (null error string = success)
//   json.cpp:182-193 — parse body: ffi::wrap; `folly::json::serialization_opts`
//                      with `recursion_limit = rec_limit`;
//                      `*document = new glean_json_document_t{std::move(dyn)}`
//                      — the out-param is a fresh heap object on success, and
//                      an allocation failure (bad_alloc, caught by wrap.h)
//                      leaves it untouched
//   json.cpp:195-197 — document_free = `ffi::free_` (wrap_, which swallows
//                      every exception — wrap.h:34-41 — infallible)
//   json.cpp:199-201 — document_root = `&document->root`: the root dynamic
//                      lives INSIDE the document, so every value is borrowed
//   json.cpp:203-205 — value_type = `value->type()` — folly's `dynamic::Type`
//   json.cpp:207-213 — get_int / get_bool (`getInt()` / `getBool()`)
//   json.cpp:215-221 — get_string: `*text = c_str(); *size = size();` — a
//                      BORROWED pointer into the document's string storage,
//                      no copy, no error channel
//   json.cpp:223-225 — get_size = `value->size()` (array length / object
//                      member count)
//   json.cpp:227-231 — get_array_element = `&(*value)[index]`: the folly
//                      accessor throws std::out_of_range and there is no
//                      wrap.h guard on the symbol, so the Rust caller keeps
//                      the source's `index < size` guard (JSON.hs:132)
//   json.cpp:233-238 — get_object_field = `value->get_ptr(StringPiece(...))`
//                      — NULL when the key is absent
//   json.cpp:240-245 — encode = ffi::wrap over
//                      `ffi::clone_string(folly::toJson(*value)).release_to(
//                      out, size)` — a malloc'd buffer, OWNERSHIP TRANSFERRED
//   json.cpp:247-258 — encode_number: the sign (when negative) plus
//                      folly::to_ascii decimal digits, written into the
//                      caller's buffer; returns the byte count (the source's
//                      own bound is at most 21 bytes, JSON.hs:182-183)
//   json.cpp:260-270 — string_escaped_size / string_escape over
//                      `regularEscapes` (json.cpp:44-68) via
//                      escaped_size/escape (json.cpp:95-122 / :128-172)
//   json.cpp:272-286 — mangled_string_escaped_size / mangled_string_escape
//                      over `mangledEscapes` (json.cpp:70-93): the FULL
//                      mangled range is passed and the 2-byte `\0\0`
//                      terminator is subtracted internally
//                      (`assert(text_size >= 2)`)
//   json.h:46-50     — `glean_json_value_index_object_field` and
//   json.h:54-58     — `glean_json_encode_string` are declared by the header
//                      but NOT imported by the Haskell (JSON.hs:221-265
//                      imports 16 symbols, neither of these two), so they are
//                      NOT declared here either — source-surface parity.
//   folly's `dynamic::Type` (the build tree's copy,
//   ~/.hsthrift/include/folly/json/dynamic.h:95-103) is
//   `NULLT, ARRAY, BOOL, DOUBLE, INT64, OBJECT, STRING` = 0..6 — EXACTLY the
//   Haskell `Type` enum's declaration order (JSON.hs:94-102), which is what
//   makes the source's `toEnum ty` mapping value-identical.
//
// RULE citations:
//   §1 (FFI row, A2): raw `extern "C"` for flat C-ABI symbols — no cxx.
//   §2 (dynamic-exception + A4/B6 Show-tag rows): `JSONError` is a typed
//     carrier whose Display keeps the constructor shape (`JSONError(..)`).
//   §2 (A5 CSize row): `size_t` <-> `usize`; the one signed->unsigned
//     conversion (`index`) reproduces the source's two's-complement wrap
//     bug-for-bug instead of "fixing" it.
//   §2 (A7 row): `encode_number` / `escape_string` /
//     `escape_mangled_string` write through caller-supplied buffers whose
//     capacity the C side never checks — they stay `unsafe fn` with a stated
//     contract even though the source's `ST` signature presented them as an
//     ordinary action.
//   §3: `unsafe` only inside this glean-core FFI wrapper, where the Haskell
//     was already FFI; every block carries a SAFETY comment.
//   §4: one source file -> one target file; export list ported exactly.
//
// INVENTORY (RULE §5) — row 68 (migration/inventory.tsv line 68 ==
// migration/inventory.ffi.tsv line 18), classification BORROWED, status
// confirmed. Clause by clause:
//   "C++-parsed Document owned (Static bracket)" -> `Document` (private), an
//     owned handle whose Drop calls `glean_json_document_free`. The source
//     reaches the same bracket through `instance Static Document`
//     (JSON.hs:51-55) + `using` (JSON.hs:66); a Drop guard IS `using`
//     (ffi.rs:616-625 says as much, and its `Static` doc at ffi.rs:592-596
//     names this very Haskell instance as the example), so no `Static` impl
//     exists here (one would have to coexist with Drop and could
//     double-free).
//   "Dyn values are borrowed views into it" -> [`Dyn<'a>`] / [`Value<'a>`] /
//     [`ArrayRef<'a>`] / [`ObjectRef<'a>`] carry a `PhantomData<&'a
//     Document>`, and `with_parsed`'s `for<'a> FnOnce(Value<'a>)` HRTB is
//     the lexical bracket the source's `IO` scope used to give for free.
//   "encode returns malloc'd buffer" -> `Vec<u8>` transfer via
//     `crate::ffi::unsafe_malloced_byte_string` (copy + libc::free).
//   "two-phase escape (size then fill)" -> `get_*_escaped_size` (safe) then
//     `escape_*` (unsafe write into a caller-sized buffer) — the C fill is
//     kept, never re-implemented.
//   "escape helpers MUST stay byte-exact (feed fact JSON output) so keep
//     cxx" -> C++ kept (the helpers ARE called, not rewritten); the
//     mechanism clause is the one divergence, flagged immediately below.
//   "recursionLimit=500 constant carries over (JSON.hs:70)" ->
//     [`RECURSION_LIMIT`].
//   "encode's Double branch is unreachable (unfold throws JSON.hs:114-115)
//     — reproduce the throw" -> `unfold` returns `Err(JSONError(
//     "JSON floating point numbers aren't supported by Glean"))`; but note
//     the branch is NOT unreachable for a HAND-BUILT `Value::Double` (the
//     source exports `Value(..)`, so a consumer can construct one), hence
//     `encode` still implements it — see the port-todo flag at that arm.
//
// INVENTORY-BUG-CANDIDATE row 68: the row's mechanism clause says "keep C++
// via cxx". That is SUPERSEDED by RULE §1 (FFI row, A2): "raw `extern "C"`
// is the default for flat C-ABI symbols everywhere; `cxx` only when bridging
// C++ classes/inheritance". Every symbol here is a flat C-ABI `glean_*`
// function over opaque pointers, so this file declares raw externs. The
// row's ownership / borrow / transfer / byte-exactness clauses are all
// followed as written; only the mechanism differs.
//
// DEPENDENCY TRUTH (migration/depmap/edges.tsv, module-level): outbound rows
// 1261 (`glean/hs/Glean/FFI.hs` -> `crate::ffi`, manifest unit 9, shipped as
// rust/glean-core/src/ffi.rs) and 1262 (`glean/hs/Glean/RTS.hs` ->
// `crate::rts`, shipped as rust/glean-core/src/rts.rs). The source's other
// imports are the ST kit (`Control.Monad.ST`, `Control.Monad.ST.Unsafe`) and
// the two external modules in the ASSUMED-IMPORT block below, none of which
// the depmap places in the tree. Inbound rows 605
// (`glean/db/Glean/Query/JSON.hs` -> manifest unit 140,
// rust/glean-db/src/query/json.rs) and 728 (`glean/db/Glean/Write/JSON.hs`
// -> manifest unit 115, rust/glean-db/src/write/json.rs) are this file's two
// in-tree consumers; `glean/test/tests/RTSJSONTest.hs` also imports it but
// tests are not translated (DECISIONS.md §4).
//
// ASSUMED-IMPORT (RULE §4 B4 stub policy): `Control.Monad.ST`/`Util.Buffer`
// and the `ST s` half of every escape-helper signature have no Rust
// counterpart and no manifest unit. Pinned semantics of the five Buffer
// primitives the source uses (Util/Buffer.hs in the hsthrift kit:
// `fillByteString` :176-184, `ascii` :133-135, `alloc` :156-173, `liftST`
// :116-118, `byte` :138-143):
//   * `fillByteString cap m` = a byte buffer with initial capacity `cap`
//     (`max cap 1`), frozen into a `ByteString` of the FILLED length —
//     here an owned `Vec<u8>`.
//   * `ascii c` = one byte (`assert (isAscii c)`), `byte` :138-143.
//   * `alloc n f` = "run `f` on a pointer to `n` free bytes, advance by the
//     count `f` returns, `assert (k <= n)`" — i.e. exactly the
//     (pointer, capacity) pair the Rust API passes to `escape_string`.
//   * `liftST` = run the inner ST action (the two-phase size/fill split).
//   * `fromUTF8` is NOT from `Util.FFI` (that module exports
//     `FFIError, ffiErrorMessage, call, List(..), FFIFun(..), Tuple(..),
//     invoke, unsafeWithForeignPtr` — Util/FFI.hs:12-17): it is
//     Glean.FFI.hs:55-56 = `Text.decodeUtf8With Text.lenientDecode <$>
//     copyByteString p n`, already shipped as `crate::ffi::from_utf8`
//     (ffi.rs:169-173, the same lenient-decode rule) — imported, not
//     re-sketched.
//
// SIBLING-UNIT CONTRACTS (RULE §4; DONE siblings' real APIs read, never
// re-declared):
//   * crate::ffi (DONE, read): `invoke(call: impl FnOnce() -> *const c_char)
//     -> Result<(), FfiError>` (ffi.rs:394 — the extern call passed AS the
//     closure, out-params as locals), `FfiError` (ffi.rs:318), `from_utf8
//     (p, n) -> String` (ffi.rs:169), `unsafe_with_bytes(&[u8], impl
//     FnOnce(*const c_void, usize) -> R) -> R` (ffi.rs:85) and
//     `unsafe_malloced_byte_string(p, n) -> Vec<u8>` (ffi.rs:121: copy +
//     libc::free, the `encodeDyn` transfer). `crate::ffi::using`/`Static`
//     exist but are NOT used — see the INVENTORY block on Document.
//   * crate::rts (DONE, read): `ByteStringRef<'a> { pub bytes: &'a [u8] }`
//     (rts.rs:545) with `as_ptr`/`len`/`is_empty`/
//     `unsafe fn from_raw(p, n)` (rts.rs:576 — the borrowed JSON string
//     leaf) and `MangledStringRef<'a> { pub mangled_bytes: ByteStringRef<'a>
//     }` (rts.rs:613).
//   * Consumed by manifest units 115 (glean-db write/json.rs) and 140
//     (glean-db query/json.rs): 115 uses `with_parsed`, `field`, `arity`,
//     `size`, `index`, `encode` and the `Value` constructors
//     (Write/JSON.hs:137,214,223-226,241,311,314,351,260,282); 140 uses
//     `get_string_escaped_size` + `escape_string`,
//     `get_mangled_string_escaped_size` + `escape_mangled_string` and
//     `encode_number` inside a byte buffer (Query/JSON.hs:304-318,347).
//     Those two ST sites are the ones the A7 restoration affects: unit 140
//     must call the escape helpers from an `unsafe` block sized by the
//     matching `get_*_escaped_size`, exactly as `Buffer.alloc n` sized it.
//   * rts/foreign.rs wiring (DONE, read): this unit appends exactly one
//     line — `pub mod json;`, alphabetically after `inventory` and before
//     `lookup` — to the module list that file owns. The `pub mod foreign;`
//     declaration that hangs that module off `rts.rs` is Step-4
//     consolidation wiring (rts.rs declares no child modules yet; its
//     `sys` block is the only one), same as glean-core's lib.rs/Cargo.toml.
//   * The `sys` module below is PRIVATE (unlike fact_set.rs's `pub mod sys`,
//     which siblings extend): both consumers use only the safe surface, and
//     every handle here is an opaque `c_void` pointer no sibling needs to
//     name.

//! JSON parsing/encoding over the C++ `folly::dynamic` document.
//!
//! [`with_parsed`] parses a byte string and hands the callback a
//! [`Value<'_>`] borrowed from the parsed document; nothing obtained from it
//! (`Value`, [`ArrayRef`], [`ObjectRef`], the [`ByteStringRef`] leaves) may
//! escape the callback, which the `for<'a> FnOnce(Value<'a>)` bound enforces.
//! Extraction failures are [`JSONError`] values (converted into the caller's
//! error type via `From<JSONError>`); [`encode`] reports the wrap.h channel
//! as [`FfiError`], the source's unconverted FFI exception.

use std::marker::PhantomData;
use std::os::raw::{c_char, c_int, c_void};
use std::ptr;

use crate::ffi::{from_utf8, invoke, unsafe_malloced_byte_string, unsafe_with_bytes, FfiError};
use crate::rts::MangledStringRef;

pub use crate::rts::ByteStringRef;

/// Raw C-ABI declarations for the whole `glean_json_*` group (glean/rts/
/// json.h:18-75; bodies glean/rts/json.cpp:182-286).
///
/// RULE §1 (FFI row, A2): raw `extern "C"` for flat C-ABI symbols.
///
/// Signatures mirror json.h EXACTLY: `size_t` -> `usize` (A5 CSize row,
/// unsigned on both sides), `int64_t` -> `i64`, `int` -> `c_int`,
/// `const char*`/`char*` -> `*const c_char`/`*mut c_char`, `const uint8_t*`
/// -> `*const u8`, and the two opaque handles (`glean_json_document_t` /
/// `glean_json_value_t`) -> `*mut c_void`, never dereferenced on this side
/// (the inventory.rs/subst.rs handle convention). The wrappers below cast
/// where the port's own API is byte-typed (`*mut u8`), which is
/// representation-identical to `*mut c_char`. Guard kinds per RULE §2 are
/// recorded at each symbol; dispositions live at the call sites.
mod sys {
    use std::os::raw::{c_char, c_int, c_void};

    // NOTE (RULE §3, family convention, define.rs:248-252): the `unsafe
    // extern "C"` block below is a DECLARATION, not an operation — the same
    // ruling fact_set.rs:270-276 and query.rs:272-276 state for theirs. It
    // introduces no unsafe behaviour of its own, carries no SAFETY comment,
    // and is NOT counted in the SAFETY tally at the foot of this file; every
    // USE carries its own.
    unsafe extern "C" {
        // json.h:21-25 — the `glean_json_document_t**` out-param; body
        // json.cpp:182-193 is ffi::wrap over folly::parseJson + `new
        // glean_json_document_t{...}`. A non-null return is the wrap.h error
        // message (a parse error is a PRECONDITION failure: the text is not
        // JSON / exceeds `rec_limit`; allocation failure inside `new` also
        // arrives through the same channel as bad_alloc).
        pub fn glean_json_parse(
            text: *const c_char,
            size: usize,
            rec_limit: usize,
            document: *mut *mut c_void,
        ) -> *const c_char;

        // json.h:26 — void; body json.cpp:195-197 is ffi::free_, whose wrap_
        // swallows every exception (wrap.h:34-41) — infallible.
        pub fn glean_json_document_free(document: *mut c_void);

        // json.h:28 — body json.cpp:199-201 returns `&document->root`: a
        // pointer INTO the document, no error channel, no allocation.
        pub fn glean_json_document_root(document: *mut c_void) -> *mut c_void;

        // json.h:30 — body json.cpp:203-205 is `value->type()`: a pure tag
        // read (folly's 0..6 enum, see the private `Type` below).
        pub fn glean_json_value_type(value: *mut c_void) -> c_int;

        // json.h:32 — body json.cpp:207-209, `getInt()`: a pure read that
        // goes through `dynamic::get<int64_t>()` (dynamic-inl.h:508-510),
        // which throws folly::TypeError on a wrong tag (dynamic-inl.h:1141).
        // There is NO wrap.h guard on this symbol, so such a throw would
        // cross the `extern "C"` boundary into Rust — the caller's tag match
        // is what excludes it.
        pub fn glean_json_value_get_int(value: *mut c_void) -> i64;

        // json.h:33 — body json.cpp:211-213, `getBool()` (dynamic-inl.h:
        // 511-513): a pure read with the same TypeError discipline; the
        // source maps it with `b /= 0`.
        pub fn glean_json_value_get_bool(value: *mut c_void) -> c_int;

        // json.h:34-37 — body json.cpp:215-221 writes `c_str()` (a borrowed
        // pointer into the dynamic's string storage) and `size()`.
        pub fn glean_json_value_get_string(
            value: *mut c_void,
            text: *mut *const c_char,
            size: *mut usize,
        );

        // json.h:38 — body json.cpp:223-225 is `value->size()`: a pure read.
        pub fn glean_json_value_get_size(value: *mut c_void) -> usize;

        // json.h:39-41 — body json.cpp:227-231 is `&(*value)[index]`, whose
        // lvalue overload (dynamic-inl.h:622-634) forwards to `at()`
        // (:770-780) — an out-of-range index throws std::out_of_range per
        // dynamic.h:681-686. No wrap.h guard on this symbol: the caller's
        // `index < size` check is what keeps the exception from reaching the
        // FFI boundary.
        pub fn glean_json_value_get_array_element(
            value: *mut c_void,
            index: usize,
        ) -> *mut c_void;

        // json.h:42-45 — body json.cpp:233-238 is `value->get_ptr(...)`:
        // NULL when the key is absent, never an error.
        pub fn glean_json_value_get_object_field(
            value: *mut c_void,
            key_name: *const c_char,
            key_size: usize,
        ) -> *mut c_void;

        // json.h:52-53 — body json.cpp:240-245 is ffi::wrap over
        // `clone_string(folly::toJson(*value)).release_to(out, size)`: the
        // buffer is malloc'd (ALLOCATION-GUARD; a non-null return is the
        // wrap.h error message) and its ownership is TRANSFERRED.
        pub fn glean_json_encode(
            value: *mut c_void,
            out: *mut *mut c_char,
            size: *mut usize,
        ) -> *const c_char;

        // json.h:60 — body json.cpp:247-258 writes the sign and the decimal
        // digits into the caller's buffer and returns the byte count; no
        // capacity parameter, no error channel (A7 — see `encode_number`).
        pub fn glean_json_encode_number(number: i64, out: *mut c_char) -> usize;

        // json.h:62 — body json.cpp:260-262 over escaped_size: a pure scan.
        pub fn glean_json_string_escaped_size(text: *const u8, text_size: usize) -> usize;

        // json.h:63-67 — body json.cpp:264-270 over escape(): writes
        // `escaped_size` bytes into `out`; no capacity parameter, no error
        // channel (A7 — see `escape_string`).
        pub fn glean_json_string_escape(
            text: *const u8,
            text_size: usize,
            out: *mut c_char,
            escaped_size: usize,
        );

        // json.h:68-70 — body json.cpp:272-277: asserts `text_size >= 2` and
        // escapes `text_size - 2` bytes (the mangled terminator is dropped
        // on the C side, so the caller passes the FULL mangled range).
        pub fn glean_json_mangled_string_escaped_size(
            text: *const u8,
            text_size: usize,
        ) -> usize;

        // json.h:71-75 — body json.cpp:279-286: same `text_size - 2` rule,
        // writes `escaped_size` bytes into `out` (A7 — see
        // `escape_mangled_string`).
        pub fn glean_json_mangled_string_escape(
            text: *const u8,
            text_size: usize,
            out: *mut c_char,
            escaped_size: usize,
        );
    }
}

/// `recursionLimit = 500` (JSON.hs:68-70) — "folly's default of 100 is too
/// low" (source comment). Private: the source keeps it in a `where` clause.
const RECURSION_LIMIT: usize = 500;

// ---------------------------------------------------------------------------
// Errors (JSON.hs:42-46)
// ---------------------------------------------------------------------------

/// `newtype JSONError = JSONError String` with `deriving(Show)` and
/// `instance Exception` (JSON.hs:42-46).
///
/// The `Exception` instance becomes `thiserror::Error`; Display keeps the
/// constructor shape per RULE §2 (A4/B6: `JSONError(..)`, never invented
/// prose — the `InvalidRedefinition({0:?})` precedent in define.rs:380-384).
///
/// Show note: Haskell's `show (JSONError s)` prints `s` through `showLitString`
/// (double quotes, `\\`, `\"`, `\n`, `\t`, `\r`, other control bytes as
/// `\NNN` decimal, and non-ASCII characters as `\NNN\&...` decimal escapes),
/// while Rust's `{:?}` on a `String` uses Rust's own escaping (`\u{7}` for
/// control characters, non-ASCII printed literally). The two agree on every
/// message this module raises (plain ASCII, no quotes or backslashes) and
/// differ only for messages that carry control/non-ASCII bytes.
#[derive(Debug, thiserror::Error)]
#[error("JSONError({0:?})")]
pub struct JSONError(pub String);

/// `JSONError . ffiErrorMessage` (JSON.hs:64) — the parse error conversion.
/// This is the ONLY `FfiError` -> `JSONError` door in the file, matching the
/// source's `handle` around the parse.
impl From<FfiError> for JSONError {
    fn from(err: FfiError) -> Self {
        JSONError(err.message)
    }
}

// ---------------------------------------------------------------------------
// Document (JSON.hs:51-55) — the owned C++ handle
// ---------------------------------------------------------------------------

/// `newtype Document = Document (Ptr Document)` + `instance Static Document
/// where destroyStatic = glean_json_document_free` (JSON.hs:51-55).
///
/// Private: the source hides it (not in the export list). Owned, `!Copy`,
/// `!Clone`, so the finalizer runs exactly once. No `unsafe impl Send/Sync`:
/// it is a C++ object reached through pointers (the `FactSet` posture —
/// fact_set.rs documents the same omission), and every view of it is a
/// borrow.
struct Document {
    ptr: *mut c_void,
}

impl Drop for Document {
    fn drop(&mut self) {
        // SAFETY: `self.ptr` is the `glean_json_document_t*` produced by a
        // successful `glean_json_parse` (json.cpp:191) and adopted exactly
        // once by this struct (the field is private, `Document` is neither
        // Copy nor Clone, and `with_parsed` is the only construction site),
        // so it is a live handle. The body (json.cpp:195-197) is ffi::free_,
        // whose wrap_ swallows every exception (wrap.h:34-41) — nothing can
        // unwind across the boundary, and Drop runs on the unwind path too
        // (the bracket the source's `using` gave).
        unsafe { sys::glean_json_document_free(self.ptr) }
    }
}

impl Document {
    /// The root value, borrowed for as long as the document lives —
    /// `glean_json_document_root` (JSON.hs:67, json.cpp:199-201) returns
    /// `&document->root`, so the borrow is the honest signature.
    fn root<'a>(&'a self) -> Dyn<'a> {
        // SAFETY: `self.ptr` is the live document (see Drop) and the body
        // only takes the address of its `root` member — no allocation, no
        // error channel. The returned `Dyn<'a>` is tied to `&'a self`, so it
        // cannot outlive the document.
        unsafe { Dyn::new(sys::glean_json_document_root(self.ptr), self) }
    }
}

// ---------------------------------------------------------------------------
// Dyn / ArrayRef / ObjectRef / Value / Type (JSON.hs:48-102)
// ---------------------------------------------------------------------------

/// `newtype Dyn = Dyn (Ptr Dyn)` (JSON.hs:48-49) — "a dynamic JSON value
/// which can be inspected via 'unfold'".
///
/// Exported ABSTRACTLY, exactly as the source exports `Dyn` without `(..)`:
/// the only way to obtain one is the `with_parsed` scope. The phantom borrow
/// is what the source got from `IO`: every `Dyn` is a view into the private
/// `Document` handle and carries that document's lifetime.
#[derive(Clone, Copy)]
pub struct Dyn<'a> {
    /// The C++ `glean_json_value_t*` (`folly::dynamic*`). Never dereferenced
    /// on this side — it only travels back into the `glean_json_value_*`
    /// calls.
    ptr: *mut c_void,
    /// The document this view borrows.
    _document: PhantomData<&'a Document>,
}

impl<'a> Dyn<'a> {
    /// The door onto a raw root-value pointer, tied to the document borrow —
    /// `_document` is what makes the lifetime of the returned view
    /// un-guessable by the caller.
    fn new(ptr: *mut c_void, _document: &'a Document) -> Dyn<'a> {
        Dyn {
            ptr,
            _document: PhantomData,
        }
    }

    /// A child value of this one (element, member, or a pointer descended
    /// from it): a `folly::dynamic` array/object OWNS its children
    /// (`std::vector`/`F14FastMap` members of the root), so a child pointer
    /// stays valid for exactly as long as the parent's borrow — which is why
    /// the lifetime is taken from `self` and never invented.
    fn child(&self, ptr: *mut c_void) -> Dyn<'a> {
        Dyn {
            ptr,
            _document: PhantomData,
        }
    }
}

/// `data ArrayRef = ArrayRef !Dyn !CSize` (JSON.hs:72-76) — reference to a
/// JSON array, exported abstractly (fields private; use [`size`] /
/// [`index`] / [`to_list`]).
#[derive(Clone, Copy)]
pub struct ArrayRef<'a> {
    value: Dyn<'a>,
    size: usize,
}

/// `data ObjectRef = ObjectRef !Dyn !CSize` (JSON.hs:78-82) — reference to a
/// JSON object, exported abstractly (fields private; use [`arity`] /
/// [`field`]).
#[derive(Clone, Copy)]
pub struct ObjectRef<'a> {
    value: Dyn<'a>,
    size: usize,
}

/// `data Value` (JSON.hs:84-92) — "Decoded JSON value", exported WITH its
/// constructors (`Value(..)`).
///
/// The source has no `deriving` clause, hence no `Debug`/`PartialEq` here;
/// `Clone`/`Copy` are the representation's own property (every payload is a
/// pointer pair or a scalar — the source's `{-# UNPACK #-}` fields), not a
/// new instance.
#[derive(Clone, Copy)]
pub enum Value<'a> {
    Null,
    Bool(bool),
    Int(i64),
    Double(f64),
    String(ByteStringRef<'a>),
    Array(ArrayRef<'a>),
    Object(ObjectRef<'a>),
}

/// `data Type = NULL | ARRAY | BOOL | DOUBLE | INT64 | OBJECT | STRING`
/// (JSON.hs:94-102) — the order matters: folly's `dynamic::Type` has exactly
/// these values 0..6 (dynamic.h:95-103), so `toEnum ty` is the identity.
///
/// Private (`data Type`, not exported), used only to dispatch in [`unfold`].
/// The source's `deriving(Eq,Ord,Enum,Bounded,Show)` (JSON.hs:102) has no
/// consumer here — the tag is compared by `match`, never ordered or printed.
#[repr(i32)]
enum Type {
    Null = 0,
    Array = 1,
    Bool = 2,
    Double = 3,
    Int64 = 4,
    Object = 5,
    String = 6,
}

impl Type {
    /// `toEnum ty` (JSON.hs:108). `Prelude.toEnum` throws
    /// "Prelude.toEnum: bad argument" for an out-of-range code; folly cannot
    /// produce one (the enum has exactly seven values), so the panic is
    /// unreachable. RULE §2 (partial functions row): same message as the
    /// source.
    fn from_int(ty: c_int) -> Type {
        match ty {
            0 => Type::Null,
            1 => Type::Array,
            2 => Type::Bool,
            3 => Type::Double,
            4 => Type::Int64,
            5 => Type::Object,
            6 => Type::String,
            _ => panic!("Prelude.toEnum: bad argument"),
        }
    }
}

// ---------------------------------------------------------------------------
// Parsing (JSON.hs:57-70, 104-120)
// ---------------------------------------------------------------------------

/// `withParsed :: ByteString -> (Value -> IO a) -> IO a` (JSON.hs:57-70):
/// parse JSON and invoke `f` with the root value.
///
/// WARNING (source doc, verbatim): the `Value` and any parts of it obtained
/// via [`unfold`] are only valid within the function and will be deallocated
/// at the end.
///
/// Lifetime note (the source's `IO` scope, made explicit): `f` is
/// `for<'a> FnOnce(Value<'a>) -> Result<A, E>`, so it must work for EVERY
/// lifetime and `A` is a fixed type that cannot mention `'a` — a `Value`
/// therefore cannot be smuggled out of the callback. This is the lexical
/// bracket `using` gave the Haskell; the alternative (returning
/// `Value<'static>` or an arena handle) would be a different API.
///
/// Error note: the source's `handle (throwIO . JSONError . ffiErrorMessage)`
/// converts the PARSE's `FfiError` into `JSONError` and then to `E` through
/// `E: From<JSONError>`; nothing else is converted (the `unfold` failures
/// are already `JSONError`). In the source that `handle` also enclosed `f`,
/// so an `FfiError` escaping the callback would have been relabelled
/// `JSONError`; a generic `E` cannot be re-examined here, and the typed error
/// model (RULE §2 dynamic-exceptions row) keeps `f`'s errors as `f` raised
/// them — the adjudicated behaviour for this unit.
// ROW-115 CONSUMER COMPENSATION (discharged): the source's `handle` also
// covered `f`, so a callback-raised `FfiError` was relabelled `JSONError`.
// The generic `E` here cannot be re-examined, so the first consumer that
// needed the relabelling supplies it itself: `FactCtx::write_fact` in
// rust/glean-db/src/write/json.rs maps its callback's `FfiError` into
// `JSONError` after this function returns (reachable there via
// `wrapJsonContext`'s `encode` calls). A future consumer with a different
// `E` must do the same; the API stays generic by design.
pub fn with_parsed<A, E, F>(bytes: &[u8], f: F) -> Result<A, E>
where
    E: From<JSONError>,
    F: for<'a> FnOnce(Value<'a>) -> Result<A, E>,
{
    let mut document: *mut c_void = ptr::null_mut();
    let parsed = unsafe_with_bytes(bytes, |text, size| {
        // SAFETY: `text`/`size` describe the live `bytes` borrow, which
        // outlives this call (unsafe_with_bytes' contract), and `&mut
        // document` is a live local out-param. On success the C++ body has
        // set `document` to a `new`'d glean_json_document_t that nobody else
        // owns (json.cpp:191); on failure it leaves the local untouched
        // (null). `invoke` reads and releases the error string.
        unsafe {
            invoke(|| {
                sys::glean_json_parse(
                    text as *const c_char,
                    size,
                    RECURSION_LIMIT,
                    &mut document,
                )
            })
        }
    });
    parsed.map_err(|err| E::from(JSONError::from(err)))?;

    // The source's `using`: a Drop guard is `bracket`, and it also runs if
    // `f` unwinds.
    let document = Document { ptr: document };
    let value = unfold(document.root())?;
    f(value)
}

/// `unfold :: Dyn -> IO Value` (JSON.hs:104-120) — unfold one level.
///
/// The `DOUBLE` arm reproduces the source's throw verbatim
/// (JSON.hs:114-115); it is why no `f64` ever leaves a parsed document.
pub fn unfold<'a>(value: Dyn<'a>) -> Result<Value<'a>, JSONError> {
    // SAFETY: `value.ptr` is a live `glean_json_value_t*` inside the document
    // `value` borrows; the body (json.cpp:203-205) only reads the tag.
    let ty = Type::from_int(unsafe { sys::glean_json_value_type(value.ptr) });
    match ty {
        Type::Null => Ok(Value::Null),
        Type::Bool => {
            // SAFETY: the tag is BOOL, so getBool() (json.cpp:211-213) does
            // not throw; `b /= 0` (JSON.hs:112) is the source's conversion.
            let b = unsafe { sys::glean_json_value_get_bool(value.ptr) };
            Ok(Value::Bool(b != 0))
        }
        Type::Int64 => {
            // SAFETY: the tag is INT64, so getInt() (json.cpp:207-209) does
            // not throw; `i64` is the C return type and the source's Int64.
            Ok(Value::Int(unsafe { sys::glean_json_value_get_int(value.ptr) }))
        }
        Type::Double => Err(JSONError(
            "JSON floating point numbers aren't supported by Glean".to_string(),
        )),
        Type::String => {
            let mut chars: *const c_char = ptr::null();
            let mut size: usize = 0;
            // SAFETY: the tag is STRING, so both writes (json.cpp:215-221)
            // are the dynamic's own `c_str()`/`size()`; the out-params are
            // live locals.
            unsafe { sys::glean_json_value_get_string(value.ptr, &mut chars, &mut size) };
            // SAFETY: `chars` points into the document's string storage and
            // is valid for `size` bytes for as long as the document lives,
            // which is exactly the `'a` carried by `value` (json.cpp:219-220
            // — `c_str()` borrows, nothing is copied or freed).
            Ok(Value::String(unsafe {
                ByteStringRef::from_raw(chars as *const u8, size)
            }))
        }
        Type::Array => {
            // SAFETY: the tag is ARRAY, so size() (json.cpp:223-225) is the
            // element count — a pure read.
            let n = unsafe { sys::glean_json_value_get_size(value.ptr) };
            Ok(Value::Array(ArrayRef { value, size: n }))
        }
        Type::Object => {
            // SAFETY: the tag is OBJECT, so size() is the member count — a
            // pure read.
            let n = unsafe { sys::glean_json_value_get_size(value.ptr) };
            Ok(Value::Object(ObjectRef { value, size: n }))
        }
    }
}

/// `getUTF8 :: ByteStringRef -> IO Text` (JSON.hs:122-123) — decode a
/// referenced string as lenient UTF-8.
pub fn get_utf8(r: ByteStringRef<'_>) -> String {
    // SAFETY: `r.bytes` is a live borrow for the duration of this call and
    // `crate::ffi::from_utf8` copies before decoding, so the pointer only has
    // to be readable for `r.len()` bytes — the borrow guarantees exactly
    // that (an empty reference yields a non-null dangling pointer and a
    // zero-length read).
    unsafe { from_utf8(r.as_ptr() as *const c_void, r.len()) }
}

// ---------------------------------------------------------------------------
// Array / object accessors (JSON.hs:125-156)
// ---------------------------------------------------------------------------

/// `size :: ArrayRef -> Int` (JSON.hs:125-127) — array length
/// (`fromIntegral n`; `usize` per the A5 CSize row).
pub fn size(array: ArrayRef<'_>) -> usize {
    array.size
}

/// `index :: ArrayRef -> Int -> IO Value` (JSON.hs:129-136) — array indexing.
///
/// The bound is checked here, as the source does, so the C++ element access
/// (json.cpp:227-231) is never reached out of range — it has no guarded
/// error channel, and the out-of-range exception the folly accessor raises
/// would otherwise cross the FFI boundary (see the `sys` note). `i` stays
/// `isize` because `j = fromIntegral i` is an `Int -> CSize` conversion: a
/// NEGATIVE index wraps to a huge `usize` (two's complement) and the
/// `j >= n` guard fires, which is the source's behaviour — reproduced by
/// `i as usize`, not "fixed" to a positive-only parameter (RULE §2 A5 row,
/// the negative-wraps-to-huge protocol).
pub fn index<'a>(array: ArrayRef<'a>, i: isize) -> Result<Value<'a>, JSONError> {
    let j = i as usize;
    if j >= array.size {
        return Err(JSONError("JSON.index out of bounds".to_string()));
    }
    // SAFETY: `j < array.size` (the guard), so the element is in range; the
    // returned pointer is a child of the document-owned array, hence the
    // lifetime passes through `child`.
    let element = unsafe { sys::glean_json_value_get_array_element(array.value.ptr, j) };
    unfold(array.value.child(element))
}

/// `toList :: ArrayRef -> IO [Value]` (JSON.hs:138-143) — all elements, in
/// `[0 .. n-1]` order.
pub fn to_list<'a>(array: ArrayRef<'a>) -> Result<Vec<Value<'a>>, JSONError> {
    // The source's `n == 0 = return []` fast path is the empty range below.
    (0..array.size)
        .map(|j| {
            // SAFETY: `j < array.size` by construction, so the element
            // access (json.cpp:227-231) is in range.
            let element = unsafe { sys::glean_json_value_get_array_element(array.value.ptr, j) };
            unfold(array.value.child(element))
        })
        .collect()
}

/// `arity :: ObjectRef -> Int` (JSON.hs:145-147) — "Number of fiels in an
/// object" (source comment, typo carried).
pub fn arity(object: ObjectRef<'_>) -> usize {
    object.size
}

/// `field :: ObjectRef -> ByteString -> IO (Maybe Value)` (JSON.hs:149-156) —
/// field lookup by (raw, non-NUL-terminated) key bytes.
///
/// `None` on an absent key — the C++ `get_ptr` returns null (json.cpp:
/// 233-238), which the source compares with `nullPtr`.
pub fn field<'a>(object: ObjectRef<'a>, key: &[u8]) -> Result<Option<Value<'a>>, JSONError> {
    unsafe_with_bytes(key, |bytes, size| {
        // SAFETY: `bytes`/`size` describe the live `key` borrow for the
        // duration of the closure (unsafe_with_bytes' contract); the body
        // copies nothing and only looks the key up in the object.
        let found = unsafe {
            sys::glean_json_value_get_object_field(
                object.value.ptr,
                bytes as *const c_char,
                size,
            )
        };
        if found.is_null() {
            Ok(None)
        } else {
            unfold(object.value.child(found)).map(Some)
        }
    })
}

// ---------------------------------------------------------------------------
// Encoding (JSON.hs:158-185)
// ---------------------------------------------------------------------------

/// `encode :: Value -> IO ByteString` (JSON.hs:158-175) — encode a `Value` to
/// JSON. The source's own comment: "FIXME: This is a truly terrible hack."
///
/// The error channel is `FfiError` — the source's `encodeDyn` runs
/// `invoke` OUTSIDE any `handle` (JSON.hs:178-180), so a wrap.h failure
/// propagates as the raw FFI exception, unlike `with_parsed`'s parse.
pub fn encode(value: Value<'_>) -> Result<Vec<u8>, FfiError> {
    match value {
        Value::Null => Ok(b"null".to_vec()),
        Value::Bool(false) => Ok(b"false".to_vec()),
        Value::Bool(true) => Ok(b"true".to_vec()),
        // `Char8.pack $ show n` (JSON.hs:165) — Int64's `show` is the
        // decimal form, identical to `i64::to_string`.
        Value::Int(n) => Ok(n.to_string().into_bytes()),
        Value::Double(x) => {
            // TODO(port): Haskell's `show` for Double (Numeric.formatRealFloat
            // via GHC.Float.showGFloat: shortest round-trip digits, exponent
            // form iff the decimal exponent is < 0 or > 7, and always a
            // fractional digit before `e` — "1.0e20", "1.0e-2") and Rust's
            // `{:?}` (shortest digits, its own cutover, no ".0" in exponent
            // form — "1e20", "0.01"; infinities as `inf` instead of
            // `Infinity`) agree on the digits but not the layout. Reaching
            // parity needs a port of formatRealFloat's layout over the
            // shortest digits. Unreachable from `unfold` (the DOUBLE arm
            // throws), but a hand-built `Value::Double` can reach it because
            // the source exports `Value(..)`.
            Ok(format!("{:?}", x).into_bytes())
        }
        Value::String(r) => {
            // `stToIO $ Buffer.fillByteString 1 $ do n <- liftST
            // getStringEscapedSize ref; ascii '\"'; alloc n (escapeString ref
            // p n); ascii '\"'` (JSON.hs:167-173): open quote, the escaped
            // bytes in a buffer sized to EXACTLY what the C side reported,
            // close quote. The escape table is never re-implemented here.
            let n = get_string_escaped_size(r);
            let mut out = vec![b'"'];
            out.resize(1 + n, 0);
            // SAFETY: `out[1 .. 1+n]` is `n` writable bytes (`resize` above)
            // and `n` is the size this very reference's escape needs — the
            // same `n` the source passes to `escapeString`, which the C fill
            // reproduces byte-for-byte (`assert(o == escaped_size)`,
            // json.cpp:170; the K-only fast path memcpys `text_size ==
            // escaped_size` bytes, json.cpp:135-138).
            unsafe { escape_string(r, out.as_mut_ptr().add(1), n) };
            out.push(b'"');
            Ok(out)
        }
        Value::Array(ArrayRef { value: inner, .. }) => encode_dyn(inner),
        Value::Object(ObjectRef { value: inner, .. }) => encode_dyn(inner),
    }
}

/// `encodeDyn :: Dyn -> IO ByteString` (JSON.hs:177-180) — the C++ serializer
/// for the two container cases. Private (not exported in the source).
fn encode_dyn(value: Dyn<'_>) -> Result<Vec<u8>, FfiError> {
    let mut out: *mut c_char = ptr::null_mut();
    let mut size: usize = 0;
    // SAFETY: `value.ptr` is a live value in the borrowed document;
    // `glean_json_encode`'s body (json.cpp:240-245) reads it, serializes, and
    // writes the two out-params only on success (the wrap.h error string is
    // read and released by `invoke`). The out-params are live locals.
    unsafe { invoke(|| sys::glean_json_encode(value.ptr, &mut out, &mut size)) }?;
    // NOTE (source quirk kept): `clone_string` copies `strlen(json) + 1`
    // bytes and `release_to` reports that count, so `size` INCLUDES the C
    // string's trailing NUL (memory.h:108-111 + :40-43); the String/Int/Null
    // arms of `encode` do not. The Haskell's `unsafeMallocedByteString` took
    // the same `n`, so the port passes `size` unchanged — do not trim.
    // SAFETY: on the Ok path the C++ body transferred ownership of a malloc'd
    // buffer of `size` bytes (`clone_string(...).release_to(out, size)`,
    // json.cpp:243); `unsafe_malloced_byte_string` copies it and frees it
    // exactly once. The buffer is not used again here.
    Ok(unsafe { unsafe_malloced_byte_string(out as *const c_void, size) })
}

/// `encodeNumber :: Int64 -> Ptr Word8 -> ST s Int` (JSON.hs:182-185) —
/// "Convert a number to its JSON representation. The output buffer must have
/// enough space (at most 21 bytes for a signed 64 bit number)."
///
/// A7: the C function (json.cpp:247-258) takes no capacity — it writes the
/// sign (for negatives) plus the digits, a function of `w` alone — so the
/// write is bounded only by the caller's promise about the buffer. The
/// source's `ST` signature hid that behind a total-looking action; restoring
/// `unsafe` is the A7 answer (the `demangle` precedent in rts.rs). A
/// `&mut [u8]` parameter would only help if this wrapper became the capacity
/// authority by asserting the documented 21-byte bound itself — that is the
/// caller's contract in the source too ("The output buffer must have enough
/// space"), owned by unit 140's `Buffer.alloc 21` (Query/JSON.hs:347).
///
/// SAFETY: `out` must point at a buffer of at least 21 writable bytes (the
/// source's own bound, JSON.hs:182-183; the longest form is '-' plus 19
/// digits), valid for writes and not aliased for the duration of the call.
/// Returns the number of bytes written.
pub unsafe fn encode_number(w: i64, out: *mut u8) -> usize {
    // SAFETY: delegated to the caller contract above; `*mut u8` and
    // `*mut c_char` are representation-identical byte pointers.
    unsafe { sys::glean_json_encode_number(w, out as *mut c_char) }
}

/// `getStringEscapedSize :: ByteStringRef -> ST s Int` (JSON.hs:187-192) —
/// the size of the JSON-escaped representation of a UTF-8 string. Safe: a
/// pure scan (`escaped_size`, json.cpp:95-122), no writes.
pub fn get_string_escaped_size(r: ByteStringRef<'_>) -> usize {
    // SAFETY: `r.bytes` is a live borrow and the body only reads `r.len()`
    // bytes.
    unsafe { sys::glean_json_string_escaped_size(r.as_ptr(), r.len()) }
}

/// `escapeString :: ByteStringRef -> Ptr Word8 -> Int -> ST s ()`
/// (JSON.hs:194-202) — escape a UTF-8 string for JSON.
///
/// A7: `k` is the size computed by [`get_string_escaped_size`] and the C fill
/// writes exactly `k` bytes (json.cpp:128-172) with no capacity check of its
/// own, so the obligation stays with the caller (the source's `ST` signature
/// hid the write). A `&mut [u8]` could not verify `k` without re-running the
/// size query, i.e. without changing the contract from "here is the capacity
/// I reserved" to "derive the capacity for me".
///
/// SAFETY: `out` must point at `k` writable bytes (a buffer of at least
/// `k` bytes, unaliased for the call), where `k` is exactly
/// `get_string_escaped_size(r)` for this `r`; for `k == 0` the C side never
/// dereferences `out` (json.cpp:135-138).
pub unsafe fn escape_string(r: ByteStringRef<'_>, out: *mut u8, k: usize) {
    // SAFETY: delegated to the caller contract above; the input side is the
    // live `r.bytes` borrow.
    unsafe { sys::glean_json_string_escape(r.as_ptr(), r.len(), out as *mut c_char, k) }
}

/// `getMangledStringEscapedSize :: MangledStringRef -> ST s Int`
/// (JSON.hs:204-209) — the escaped size of an RTS-mangled string. Safe (pure
/// scan). The FULL mangled range is passed: the C side subtracts the 2-byte
/// `\0\0` terminator itself (json.cpp:272-277), so `mangled_bytes` must come
/// from [`crate::rts::mangle_string`] / [`crate::rts::MangledStringRef`].
pub fn get_mangled_string_escaped_size(r: MangledStringRef<'_>) -> usize {
    let bytes = r.mangled_bytes;
    // The C body asserts `text_size >= 2` and then scans `text_size - 2`
    // bytes (json.cpp:272-277); a shorter range would underflow the scan in
    // an NDEBUG build. The source has the same unguarded precondition (its
    // `MangledStringRef` is also publicly constructible); this assert makes
    // the contract checkable in debug builds, like the C `assert`.
    debug_assert!(
        bytes.len() >= 2,
        "MangledStringRef must include the 2-byte terminator"
    );
    // SAFETY: `bytes` is a live borrow (`MangledStringRef` wraps one), the
    // precondition above guarantees `len >= 2`, and the C body reads at most
    // `bytes.len() - 2` bytes (it subtracts the terminator itself).
    unsafe { sys::glean_json_mangled_string_escaped_size(bytes.as_ptr(), bytes.len()) }
}

/// `escapeMangledString :: MangledStringRef -> Ptr Word8 -> Int -> ST s ()`
/// (JSON.hs:211-219) — escape an RTS-mangled string for JSON.
///
/// A7, same shape as [`escape_string`].
///
/// SAFETY: `out` must point at `k` writable bytes, where `k` is exactly
/// `get_mangled_string_escaped_size(r)` for this `r` (the fill writes `k`
/// bytes, json.cpp:279-286); for `k == 0` `out` is never dereferenced.
pub unsafe fn escape_mangled_string(r: MangledStringRef<'_>, out: *mut u8, k: usize) {
    let bytes = r.mangled_bytes;
    // SAFETY: delegated to the caller contract above; the input side is the
    // live `bytes` borrow.
    unsafe {
        sys::glean_json_mangled_string_escape(bytes.as_ptr(), bytes.len(), out as *mut c_char, k)
    }
}

// ---------------------------------------------------------------------------
// Export mapping (source export list, JSON.hs:9-19 — every item accounted for)
// ---------------------------------------------------------------------------
//
//   Dyn                          -> `pub struct Dyn<'a>` (abstract: private fields)
//   Value(..)                    -> `pub enum Value<'a>` (all variants public)
//   withParsed                   -> `with_parsed`
//   unfold                       -> `unfold`
//   ByteStringRef(..)            -> `pub use crate::rts::ByteStringRef` (by
//                                   name; the type's `bytes` field and the
//                                   `unsafe fn from_raw` constructor are the
//                                   `(..)` surface, re-exported not re-declared)
//   getUTF8                      -> `get_utf8`
//   ArrayRef                     -> `pub struct ArrayRef<'a>` (abstract)
//   size                         -> `size`
//   index                        -> `index`
//   toList                       -> `to_list`
//   ObjectRef                    -> `pub struct ObjectRef<'a>` (abstract)
//   arity                        -> `arity`
//   field                        -> `field`
//   JSONError(..)                -> `pub struct JSONError(pub String)`
//   encode                       -> `encode`
//   encodeNumber                 -> `encode_number`
//   getStringEscapedSize         -> `get_string_escaped_size`
//   escapeString                 -> `escape_string`
//   getMangledStringEscapedSize  -> `get_mangled_string_escaped_size`
//   escapeMangledString          -> `escape_mangled_string`
//   (private) Document           -> `struct Document` (Drop =
//                                   glean_json_document_free)
//   (private) Type               -> `enum Type` (folly's 0..6 tag order)
//   (private) encodeDyn          -> `encode_dyn`
//
// Marker tally (closed set — one port-todo, no port-bugs, no port-perf
// notes, one inventory flag):
//   * port-todo x1: `encode`'s Double arm — Haskell `show` vs Rust `{:?}`
//     layout parity, flagged at that arm. (The callback-`FfiError`
//     relabelling was discharged by row 115's consumer-side compensation,
//     documented at `with_parsed`; it is no longer a deferral.)
//   * port-bug x0: no source defect is reproduced. The negative-index wrap
//     (`index`) and the `ST`-hidden writes (A7) are faithful/documented
//     rather than defects; the lost callback-`FfiError` relabelling is
//     carried as the consumer-side compensation note, not as a
//     source-defect reproduction.
//   * port-perf x0: the copies present are source-mandated —
//     `unsafe_with_bytes` copies nothing, `get_utf8` copies because
//     `fromUTF8` does, and the `encode`/`encodeDyn` transfers are the C
//     allocation handoff.
//   * inventory flag x1: row 68's cxx mechanism clause (superseded by RULE §1
//     A2). The single flag line is in the header block.
// Unsafe tally: 22 unsafe operations, each carrying its own block-level
// safety comment; three `unsafe fn`s additionally state their caller
// contracts as doc-level safety lines. The single `unsafe extern "C"` block
// in `sys` is a DECLARATION and is not counted (the family convention
// recorded there).
// PORT STATUS: confidence=high todos=1
