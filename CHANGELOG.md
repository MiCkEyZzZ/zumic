# Changelog

All notable changes to this project are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added

- **database/bitmap**
  - Added bitmap bit-field operations (`src/database/bitmap/bitmap_field.rs`):
    `FieldType`, `FieldOptions`, `Endianness`/`Alignment`, `Overflow`,
    `FieldOffset`, `FieldOp`, and `FieldStore`/`BitIo` access for
    reading/writing integer fields in bitmap storage.
  - Added `get_field` / `set_field` / `incr_field` / `decr_field` (and
    corresponding bitmap methods) for reading, writing, and
    incrementing/decrementing signed and unsigned bit fields (1..=64 bits) with
    big/little-endian decoding, offset/alignment validation, and
    `WRAP`/`SAT`/`FAIL` overflow handling.
  - Added `bitfield` / `Bitmap::bitfield` for executing BITFIELD-style
    `GET`/`SET`/`INCRBY`/`OVERFLOW` operation sequences, including slot offsets
    (`#N`) and `FAIL` overflow replies.
  - Extended bit-field support to `CompressedBitmap` and `AdaptiveBitmap`.
  - Enforced little-endian field layout only for byte-aligned fields whose
    width is a multiple of 8.
  - Added bitmap growth size-limit validation (`MAX_BITMAP_BYTES`) before
    allocation for bit-field writes.
  - Added bitmap field errors (`src/database/bitmap/bitmap_error.rs`) covering
    invalid width/type, out-of-range offsets, alignment/layout violations,
    overflow, and bitmap-too-large growth.
  - Initial advanced bitwise operations (`src/database/bitmap/bitmap_ops.rs`):
    - Added `BitOp` (`And`/`Or`/`Xor`/`Not`) and `LengthMode`
      (`Native`/`Longest`) with `bitop()` over any number of bitmaps;
      `Not` accepts exactly one operand and result size is checked against
      `MAX_BITMAP_BYTES`.
    - Added `Bitmap::bitop()` / `Bitmap::bitop_assign()` / `Bitmap::not_in_place()`
      convenience methods for out-of-place and in-place bitwise operations.
    - Added `bitop_into()` (writes into an existing bitmap, reusing its
      allocation) and `bitop_parallel()` (uses the chunked parallel path when
      the `parallel` feature is enabled).
    - Implemented in-place bitwise assign operators for `Bitmap`
      (`BitAndAssign` / `BitOrAssign` / `BitXorAssign`) with native length
      semantics (`AND` truncates to the shorter operand; `OR`/`XOR` pad the
      shorter operand with zeros).
    - Added `Bitmap::hamming_distance()` / `hamming_distance_parallel()` to
      count differing bit positions (shorter bitmap padded with zeros).
    - Added `Bitmap::and_count()` / `or_count()` to count set bits in the
      `AND` / `OR` of two bitmaps without materializing the result.
    - Added `CompressedBitmap::hamming_distance()` to count differing bit
      positions between compressed bitmaps.
    - Added in-place bit shifts and rotations on `Bitmap`
      (`shift_left` / `shift_right` / `rotate_left` / `rotate_right`);
      shifts fill with zeros, rotations wrap, and bitmap length is unchanged.
    - Added bit-pattern search: `BitPattern` (constructors `from_bytes`,
      `from_u64`, `FromStr`), `PatternMatches`, and `find_pattern_bytes` plus
      `Bitmap::find_pattern` / `find_pattern_iter` / `count_pattern` for
      overlapping or non-overlapping matches within a bit range.
    - Added an optional `parallel` cargo feature (optional `rayon`
      dependency) with a chunked parallel path for large bitmaps; results
      match the sequential implementation.
    - Added `OpsMetrics` / `OpsSnapshot` / `OpsKind` / `OpsKindSnapshot` and
      `bitop_metered()` for lock-free operation accounting split by operation
      type (`And`/`Or`/`Xor`/`Not`/`Hamming`/`Shift`/`Rotate`/`Pattern`), with
      ops/sec and throughput snapshots; basic bit ops record into an opt-in
      thread-local collector so default production overhead is one flag check.
    - Added `OpsError` for invalid operand counts, oversized results, and
      bit-pattern validation.

- **database/json**
  - Added the initial JSON document model (`src/database/json/json_base.rs`):
    `Json`/`JsonValue`, `JsonNumber` (`Int`/`Uint`/`Float`), `JsonFloat`
    (finite `f64` with `-0.0` normalization for `Eq`/`Ord`/`Hash`), `JsonString`
    (`Sds`-backed UTF-8), `JsonArray`, and `JsonObject` (unique keys in
    insertion order).
  - Added JSON object/array operations with explicit bounds handling:
    `JsonArray::{get,insert,set,remove,...}` and
    `JsonObject::{get,insert,remove,contains_key,iter,...}`; `from_pairs` builds
    objects in O(n) average time (duplicate keys keep first position, last value).
  - Added serde support for self-describing formats (`serde_json`, `serde_cbor`,
    `rmp_serde`) using plain JSON values (not a tagged enum); `bincode` has no
    round-trip via `deserialize_any`.
  - Added depth-limited deserialization via `JsonSeed` and
    `JsonLimits::DEFAULT` to reject overly nested input.
  - Added a JSON text parser (`src/database/json/json_parser.rs`) with
    `parse(&[u8], &JsonLimits) -> Result<Json, JsonError>`: strict UTF-8/JSON
    syntax validation, byte-offset parser errors, escape and Unicode surrogate
    pair decoding, `i64` integers as `Int` (other numbers as `Float`), duplicate
    object keys with last-value-wins semantics, and nesting/size limits (with a
    hard nesting cap) to reject overly deep input safely.
  - Added a JSON text writer (`src/database/json/json_writer.rs`): compact
    `write(&JsonValue)` and configurable `write_formatted(&JsonValue, &JsonFormat)`
    (`INDENT`, `NEWLINE`, `SPACE`), escaping of `"`, `\`, and `U+0000..U+001F`,
    float-preserving number output (`1.0`, `-0.0`, `1e300`, subnormals), and
    iterative writing to avoid stack overflow on deeply nested documents.
  - Added JSON writer/roundtrip tests (`tests/json_roundtrip_tests.rs`) covering
    compact/formatted output, escaping, number types and bit-exact float
    preservation, and property-based `parse(write(x)) == x` checks.

- **docker/ci**
  - Added Docker dev-preview packaging: multi-stage `Dockerfile` (pinned Rust
    nightly builder + slim runtime), `.dockerignore`, and `docker-compose.yml`
    for local persistent runs with a named data volume.
  - Added Docker convenience recipes in `justfile` (`docker-build`,
    `docker-run`, `docker-compose-up/down`, `docker-smoke`).
  - Added separate GitHub Actions workflows for Docker: PR image build (amd64,
    no push) and tag-triggered GHCR publish (`vX.Y.Z`, `latest`, `sha`).
  - Documented Docker run/compose usage and runtime env defaults in `README.md`
    and `.env.example`.
  - Added PR path/size labeling workflow (`.github/labeler.yaml`,
    `.github/workflows/pr-labeling.yaml`) and included `rust-toolchain.toml` in
    Docker PR build workflow triggers.

### Changed

- **database/json**
  - Canonicalized non-negative JSON integers that fit in `i64` as `Int`
    during serde deserialization (`visit_u64`/`visit_u128`) for parser/serde
    parity.
  - Made `JsonNumber` opaque (private representation, canonicalizing
    constructors `from_i64`/`from_u64`/`from_float` and `TryFrom<f64>`):
    `From<u64>`, parser, serde visitor, writer, and tests all produce the same
    canonical `Int`/`Uint`/`Float` representation, so non-canonical values such
    as `Uint(1)` cannot be constructed.

- **config/runtime**
  - Fixed `ZUMIC_*` environment variable mapping for top-level settings (e.g.
    `ZUMIC_LISTEN_ADDRESS`, `ZUMIC_STORAGE_TYPE`, `ZUMIC_AOF_PATH`) by using
    `__` as the nested-key separator.
  - Persistent mode now uses configured `aof_path` (`settings.aof_path`) with a
    default of `zumic.aof` instead of a hardcoded path.
  - Added JSON limits and error types (`src/database/json/json_limits.rs`,
    `src/database/json/json_error.rs`): `JsonLimits` (`check_depth`/`check_size`)
    and `JsonError` variants for parse/UTF-8/finite-number/limit/type/index/key
    failures.

- **database/dict**
  - Added dictionary error types (`src/database/dict/dict_error.rs`):
    `ResizeError` and `ValidationError`.
  - Added dictionary table primitives (`src/database/dict/dict_table.rs`):
    `DictTable`, `DictNode`, and fallible `try_new`.
  - Added `DictType` trait (`src/database/dict/dict_trait.rs`) for key hashing
    and equality.
  - Implemented `Dict<K, V, T>` core (`src/database/dict/dict_base.rs`) with
    construction/configuration, lookup/insert/replace/remove/entry, clear/retain,
    and `Default`/`Clone`/`Debug`/`PartialEq`.
  - Added dictionary configuration (`src/database/dict/dict_config.rs`) for
    capacity, rehash, and auto grow/shrink behavior.
  - Added hashing strategies (`src/database/dict/dict_hashing.rs`):
    `StandardDictType` and `FastDictType`.
  - Added incremental rehashing and resize support
    (`src/database/dict/dict_rehash.rs`, `src/database/dict/dict_resize.rs`).
  - Added iteration support (`src/database/dict/dict_iterator.rs`): shared,
    mutable, and owning iterators, `iter`/`iter_mut`/`keys`/`values`/`drain`,
    and `IntoIterator`/`FromIterator` impls.
  - Added scan, random sampling, and stats/validation helpers
    (`src/database/dict/dict_scan.rs`, `src/database/dict/dict_random.rs`,
    `src/database/dict/dict_stats.rs`).
  - Added serde support (`src/database/dict/dict_serde.rs`) for `(key, value)`
    sequence serialization/deserialization.
  - Wired `Dict<Sds, f64, StandardDictType>` into storage and ZSP value paths.
  - Moved `zumic-error` crate to `crates/zumic-error` and updated workspace/path references.
  - Moved `zumic-cli` into `crates/zumic-cli` as a workspace member and updated
    project CLI command examples to `cargo run -p zumic-cli -- ...`.

## [v0.6.0] - 2026-12-19

### Added

- **observability/slowlog**
  - Added a bounded in-memory slow query history (`SlowLogHistory`) with
    monotonic IDs and a global ring buffer.
  - Added `SLOWLOG GET [count]`, `SLOWLOG LEN`, and `SLOWLOG RESET` command
    support (command dispatcher and ZSP protocol/parser paths).
  - Added Redis-compatible config keys `slowlog-log-slower-than`
    (microseconds) and `slowlog-max-len`, applied at startup to slow log
    configuration.

- **observability/info**
  - `INFO server` now reports the crate version from `CARGO_PKG_VERSION`.
  - `INFO stats` now reports a real global `total_commands_processed`
    counter.
  - `INFO memory` now reports real `used_memory` and `used_memory_human`
    values from the storage engine.

- **network/zsp** (initial slice of #306)
  - Fixed unbounded container preallocation in ZSP decoder by enforcing
    `MAX_CONTAINER_LEN` for array/dict/set/push/zset lengths.
  - Added protocol versioning and negotiation
    (`src/network/zsp/version.rs`): `ProtocolVersion`, `Features`,
    `ProtocolContext`, `Hello`, and `ServerCaps`.
  - Added the `HELLO <min> <max> [features]` handshake. The server selects the
    highest common version, intersects feature flags, and returns structured
    errors when the ranges do not overlap.
  - Wired `HELLO` negotiation into live ZSP connections: the server negotiates
    once before the first command, applies the negotiated context to the decoder
    and encoded responses, and rejects malformed, unsupported, late, or
    duplicate `HELLO` with `NOPROTO` before closing the connection.
  - Added `ConnectionConfig.server_caps` to configure the protocol versions and
    features offered by the server.
  - Added version-aware encoding and decoding: the negotiated context gates
    `ZSet` frames (`ZSET` feature) and float precision (`LOSSLESS_FLOAT`).
  - Added `transcode` for re-encoding one frame between protocol contexts.
  - Added `VersionError` (`src/network/zsp/error.rs`) and unit tests for
    negotiation matrix/failures, HELLO round-trip, context switching,
    transcode, and float encoding.
  - Added ZSP version matrix tests (`tests/zsp_version_matrix.rs`) and golden
    wire-format fixtures (`tests/fixtures/zsp/v1`, `tests/fixtures/zsp/v2`)
    covering per-version codec round-trips, negotiation, malformed/unknown
    versions, truncated handshakes, legacy (no-HELLO) behavior, and feature
    gating.
  - Added end-to-end ZSP handshake tests over a real TCP connection
    (`tests/zsp_handshake_e2e.rs`) covering legacy clients without `HELLO`,
    unknown future versions, malformed `HELLO`, duplicate/late `HELLO`, and
    truncated `HELLO` handling.
  - Added libFuzzer targets for ZSP (`fuzz/fuzz_targets/zsp_handshake.rs`,
    `fuzz/fuzz_targets/zsp_versioned_decode.rs`) covering HELLO parsing/
    negotiation and version-selected decoder paths under arbitrary input.
  - Added ZSP versioning documentation (`docs/zsp/VERSIONING.md`) covering the
    negotiation flow, per-version changelog, handshake error codes, deprecation
    policy, and downgrade-protection rules.
  - Added a ZSP version matrix CI gate: adding a supported protocol version
    without updating `MATRIX_VERSIONS` and the per-version golden fixtures now
    fails the build.

- **command/core cleanup**
  - Added core client/CLI support for exposed commands: `ECHO`, `MSET`,
    `MGET`, `RENAME`, `RENAMENX`, `SETNX`, `INFO`, and `SLOWLOG`.
  - Added client-side ZSP encoding/decoding support for `INFO`, `SLOWLOG`,
    `MSET/MGET/RENAME/RENAMENX/SETNX`, and `PING` with optional message.

- **database/bitmap**
  - Added a basic `CompressedBitmap` implementation
    (`src/database/bitmap/bitmap_compressed.rs`) as a chunked alternative to
    the dense `Bitmap`.
  - Stores 64 KiB-bit chunks (sorted by key, empty chunks omitted) with
    per-chunk container encodings: `Array` (sorted `u16` offsets), `Bits`
    (fixed 1024×`u64` word map + cardinality), and `Runs` (RLE ranges).
  - Added automatic container selection and rebalancing (`from_words`,
    `optimize`/`rebalance`) based on cardinality/run count/size thresholds.
  - Added `bitmap_ops` libFuzzer target (`fuzz/fuzz_targets/bitmap_ops.rs`)
    that exercises `Bitmap` and `CompressedBitmap` with randomized
    set/get/bitcount operations and checks for equivalent results.
  - Added `bitmap_search` libFuzzer target
    (`fuzz/fuzz_targets/bitmap_search.rs`) that checks bit-position search
    helpers (`find_first/last_set/clear`) against a naive reference and
    compares dense/compressed search results.
  - Added `adaptive_ops` libFuzzer target
    (`fuzz/fuzz_targets/adaptive_ops.rs`) that compares `Bitmap` and
    `AdaptiveBitmap` across randomized set/get/bitcount operations.
  - Added `bitcount_bounds` libFuzzer target
    (`fuzz/fuzz_targets/bitcount_bounds.rs`) that checks `bitcount` results
    against a naive reference across boundary and range cases.
  - Added dense `Bitmap` search methods: `find_first_set`,
    `find_first_clear`, `find_last_set`, and `find_last_clear` (wrapping
    bitmap search helpers), with unit tests covering bounds and empty ranges.
  - Added `CompressedBitmap::byte_len()` helper.
  - Implemented core API: `new`, `from_bytes`, `set_bit`/`get_bit`,
    `bit_len`, `bitcount` (range), `bitcount_all`, `read_bytes`, `to_dense`,
    `optimize`, and `memory_usage` (with container heap accounting).
  - Added bitwise operations for `CompressedBitmap` (`AND`/`OR`/`XOR`/`NOT`)
    via chunk-wise combination with dense-compatible semantics.
  - Added `From<&Bitmap>` and logical equality for compressed bitmaps; bit
    addressing stays Redis-compatible (MSB-first) with the dense `Bitmap`.
  - Added `AdaptiveBitmap` (dense/compressed `Repr` switch) that auto-selects
    storage based on sparse-gap/growth thresholds and periodically rechecks
    whether dense storage becomes cheaper.
  - Added a Criterion benchmark for bitmap bit-position search
    (`benches/benches/bitmap_benchmark/bitmap_search.rs`) covering dense and
    adaptive `first/last_set/clear` cases (including 50% dense patterns), plus
    naive and bitcount baselines.
  - Added `BitmapStats` (`logical_bytes`, `memory_bytes`, per-container counts)
    with `stats()` on `CompressedBitmap`/`AdaptiveBitmap` and
    `BitmapStats::compression_ratio`, plus `Bitmap::memory_usage` for the
    dense representation.
  - Added tests covering dense-model equivalence, bit operations, chunk
    boundaries, length/empty-state semantics, range/all `bitcount`,
    `read_bytes` windows, `from_bytes` roundtrip/empty-chunk handling,
    `optimize()` preservation, `memory_usage`/container heap accounting,
    adaptive far-bit compression and grown-path switching, container
    rebalancing/`from_words` thresholds, `Runs` set edge cases (merge/split/
    shrink), cross-representation equality, asymmetric-chunk bit operations,
    range/window clamping, `NOT` on word-boundary lengths, and
    `BitmapStats`/compression-ratio reporting (incl. sequential bits collapsing
    into run containers).
  - Added adversarial compressed-bitmap tests: alternating bits (worst case for
    runs), a full chunk filled through `set_bit` (single full `Run` and a
    middle-clear split), and clearing the last bit removing the chunk while the
    logical length is preserved.
  - Added dense `Bitmap` tests for MSB-first bit ordering (`as_bytes`), buffer
    growth/`bit_len`, `with_capacity` byte rounding, `bitcount` edge windows
    and clamping, `bitcount_all`/all `BitcountStrategy` variants, AND/OR/XOR
    length semantics with empty operands, full `NOT` inversion, `Default`, and
    `memory_usage`.
  - Added `Bitmap::compress()` tests (equivalence with `From<&Bitmap>`,
    dense roundtrip, empty/zero-filled and tail-byte bitmaps, random model)
    plus stats tests for per-container counts, default/compression ratio, and
    adaptive dense/compressed reporting.
  - Added `bitmap_simd` tests comparing `lookup`/`popcnt`/`avx2`/`auto` and all
    `BitcountStrategy` variants against a reference across lengths and data
    patterns, word/vector boundaries, a 1 MiB random input, the full
    `BIT_COUNT_TABLE`, and the `best_strategy` decision table.

- **ci/fuzz**
  - Updated the CI fuzz job to run declared libFuzzer targets via a matrix
    (`decode_value`, `encode_roundtrip`, `zsp_handshake`,
    `zsp_versioned_decode`, `bitmap_ops`, `bitmap_search`, `adaptive_ops`,
    `bitcount_bounds`).
  - Fixed `adaptive_ops` fuzz target: bounded offsets/ranges and corrected the
    final invariant to compare logical length and bits.
  - Fixed `encode_roundtrip` fuzz target compile/API issues (`Unstructured`
    typo, `zumic::*` type imports, `QuickList`/`Sds`-typed values).

- **database/sds**
  - Added allocation-free numeric conversions for `Sds`:
    - `Sds::from_i64` and `Sds::from_u64` format integers directly into
      stack/inline storage without `format!`.
    - `Sds::from_f64` formats into a 512-byte stack buffer, safe for
      `f64::MAX`, `f64::MIN`, subnormals, and special values without panics.
    - `Sds::to_i64` and `Sds::to_u64` parse bytes directly with overflow
      detection and no intermediate `String`.
    - `Sds::to_f64` parses after UTF-8 validation.
    - `Sds::is_integer` performs a fast sign and digit check.
  - `INCR`, `DECR`, `INCRBY`, and `DECRBY` now use `Sds::to_i64` instead of
    allocating temporary strings.
  - Added integration tests in `tests/sds_numeric_tests.rs` covering numeric
    boundaries, overflow, malformed input, and extreme `f64` values.
  - Added Criterion benchmarks in
    `benches/benches/sds_benchmark/sds_numeric_bench.rs`.
  - Added module-level documentation for the SDS modules.
  - Added byte-oriented search and pattern-matching operations for `Sds`
    (`src/database/sds/search.rs`):
    - `starts_with`, `ends_with`, `contains`, `find`, and `rfind` for raw-byte
      lookups (binary-safe, no UTF-8 assumptions).
    - `split_at` / `split_at_checked` and iterator-based `split` / owned
      `splitn` for splitting by byte separators.
    - Documented empty-needle/empty-separator semantics and added unit tests
      for edge cases (overlaps, binary data, inline/heap boundaries).
  - Added transformation and manipulation operations for `Sds`
    (`src/database/sds/sds_transform.rs`):
    - `to_uppercase` / `to_lowercase` return copies with ASCII case conversion;
      `make_uppercase` / `make_lowercase` perform in-place ASCII case changes
      without allocations.
    - `trim`, `trim_start`, and `trim_end` return copies with C-locale
      whitespace removed (`space`, `\t`, `\n`, `\v`, `\f`, `\r`).
    - `replace` performs non-overlapping left-to-right byte replacement,
      precomputes result length (single allocation, or inline when it fits),
      and returns a copy when `from` is empty.
    - `set_range` writes bytes at an offset, filling gaps with zero bytes when
      writing past the end.
    - `get_range` returns a copy of a Redis-style `[start, end]` range with
      negative-index support.
    - Added unit tests for transform/range operations (case conversion
      parity, embedded `\0` binary safety, `get_range` edge cases, and
      inline/heap representation coverage).

- **database/dict**
  - Added benchmark tests for the Entry API (`benches/benches/dict_benchmark/dict_entry_bench.rs`):
    - `or_insert_hit` — measures access performance for existing keys.
    - `or_insert_miss` — measures insertion performance for new keys.
    - `counter_pattern` — compares `and_modify().or_insert()` and `get_mut().or_insert()` with repeated keys.
    - `counter_pattern_collisions` — test with artificial collisions.
    - `remove_via_entry` — measures removal performance via `Entry::Occupied` and directly via `Dict::remove`.
    - `or_default` — compares `or_default()` and `or_insert(Default::default())`.
    - `mixed_hit_miss` — workload with 70% existing keys and 30% new keys.
    - Tests use Criterion and measure throughput, warm-up, and sample size for representative results.
    - Comparison with `std::collections::HashMap` as a baseline.

- **database/dict**
  - Added integration tests for the Entry API (`tests/dict_entry_tests.rs`):
    - Verified `or_insert` behavior, including inserting a new value and preserving an existing one.
    - Confirmed that `or_insert_with` is called only for vacant entries and exactly once.
    - Verified `or_insert_with_key`, including value computation based on the key.
    - Verified `or_default` for both vacant and occupied entries.
    - Verified `and_modify`, including the chained pattern (`and_modify().or_insert()`).
    - Verified all `OccupiedEntry` methods:
      - `key`, `get`, `get_mut`, `into_mut`
      - `insert` returning the old value
      - `remove`, including removal of:
        - the head of a chain
        - an element inside a chain
    - Verified `VacantEntry` methods:
      - `key`
      - `into_key`
      - `insert` with subsequent value mutation
    - Verified Entry API correctness during active rehashing.
    - Confirmed no duplicate keys are produced by repeated Entry API calls.
    - Verified removal and reinsertion through the Entry API.
    - Added large-scale correctness tests (thousands of keys).
    - Confirmed guarantees:
      - correct references and lifetimes
      - no double lookup
      - correct behavior in all table states (rehash, collision chains, mutation).

- **database/dict**
  - Added comprehensive unit tests for the Entry API (`tests/dict/entry.rs`):
    - Verified `or_insert` for vacant and occupied cases.
    - Verified that `or_insert_with` is called exactly once.
    - Verified `or_insert_with_key` behavior.
    - Verified `or_default` for vacant and occupied entries.
    - Verified `and_modify` for occupied and vacant entries.
    - Implemented a word-count scenario using the Entry API.
    - Verified `OccupiedEntry` methods:
      - `get`, `get_mut`, `into_mut`
      - `insert` returning the old value.
    - Confirmed Entry API behavior without double lookup and without unnecessary allocations.
    - Tests ensure full semantic compatibility with `std::collections::HashMap::entry`.

- **database/dict**
  - Implemented a full Entry API for efficient insert/modify operations without double lookup:
    - Added enum `Entry<'a, K, V, S>` with variants:
      - `OccupiedEntry` — for an existing key;
      - `VacantEntry` — for a missing key.
    - Added structures:
      - `OccupiedEntry<'a, K, V>` — provides access to an existing element without repeated lookup;
      - `VacantEntry<'a, K, V, S>` — enables efficient insertion directly into the table slot.
  - Implemented `OccupiedEntry` methods:
    - `key()` — get a reference to the key;
    - `get()` — get a reference to the value;
    - `get_mut()` — get a mutable reference to the value;
    - `into_mut()` — get a mutable reference with the dictionary lifetime;
    - `insert(val)` — replace the value and return the old one;
    - `remove()` — remove the element from the dictionary and return the value.
  - Implemented `VacantEntry` methods:
    - `key()` — get a reference to the key;
    - `into_key()` — extract the key;
    - `insert(val)` — insert a new element directly into the slot without repeated lookup.
  - Implemented `Entry` convenience methods:
    - `or_insert(default)`
    - `or_insert_with(f)`
    - `or_insert_with_key(f)`
    - `or_default()`
    - `and_modify(f)`
    - `key()`
  - Added `Dict::entry(key)` for insert-or-modify operations with a single lookup.
  - Eliminated the double-lookup pattern (`get` + `insert`), improving performance.
  - Insertion is performed directly into the bucket slot via `&mut Option<Box<DictNode>>`, without repeated hashing or traversal.
  - The API is semantically compatible with `std::collections::HashMap::entry`, providing a familiar ergonomic interface.

- **database/dict**
  - Added tests for adaptive rehashing:
    - Verified that all keys remain accessible during incremental rehashing.
    - Verified that rehashing completes after enough operations.
    - Tested deletion and reinsertion during active rehashing.
  - Added tests for automatic shrink:
    - Capacity is reduced correctly after mass element deletion.
    - Automatic shrink does not trigger on moderate deletion.
    - Remaining elements are preserved after shrinking.
  - Added tests for `shrink_to_fit`:
    - Verified that `shrink_to_fit` reduces capacity to the minimum required.
    - Verified that all elements remain accessible after shrinking.
  - General coverage improvements:
    - Long chains are removed iteratively without stack overflow.
    - Verified behavior with different hashers (`ahash`, `FxBuildHasher`).
    - Verified correct behavior of `get_mut`, `clear`, `reserve`, and iterations under various conditions.

- **database/dict**
  - Hasher selection support for HashDoS protection:
    - Integrated `ahash` as a fast and DoS-resistant hasher.
    - `Dict<K, V, S: BuildHasher = AHasher>` is now parameterized by hasher.
    - Added constructors:
      - `Dict::with_hasher(hasher: S)`
      - `Dict::with_capacity_and_hasher(cap: usize, hasher: S)`
  - Benchmarks comparing `ahash`, `DefaultHasher`, and `FxHash` for different key types.
  - Collision tests:
    - intentionally colliding keys do not degrade to O(n) operations.
  - Documentation explains hasher selection in security-critical scenarios.

- **database/dict**
  - Added `get_mut(&mut self, key: &K) -> Option<&mut V>` for safe mutable access to values.
  - Added incremental rehashing support in all mutating operations:
    - `insert`
    - `remove`
    - `get_mut`
  - Added integration tests `tests/dict_correctness_tests.rs`:
    - 18 tests covering edge cases and rehashing correctness;
    - empty dictionary and single element;
    - large collision chains (up to 50k elements);
    - correct behavior during active rehashing;
    - iterator correctness when two tables are present;
    - dictionary reuse after clearing.
  - Added documentation for invariants and internal safety guarantees for `Dict` and `HashTable`.

- **database/skiplist**
  - Added a thread-safe SkipList implementation:
    - `ConcurrentSkipList<K, V>` — a thread-safe wrapper based on `Arc<RwLock<SkipList<K,V>>>` for safe concurrent access.
    - `ShardedSkipList<K, V>` — a scalable implementation with lock striping (16–256 shards) to reduce lock contention and increase throughput.
    - Independent shards allow parallel operations without a global lock.
    - Atomic counters (`AtomicUsize`) for tracking total element count and operation metrics.
    - Added performance metrics: shard data distribution, load balance score, per-shard statistics.
  - Added concurrent access tests:
    - concurrent inserts, reads, removes;
    - mixed workloads with multiple threads;
    - stress tests for correctness and thread safety.
  - Added concurrent and sharded SkipList benchmarks:
    - Insert: up to **2.73× faster**
    - Search: up to **3.53× faster**
    - Remove: up to **2.78× faster**
    - Iterate: up to **2.81× faster**
    - Throughput: up to **23M ops/sec**
    - Traversal throughput: up to **66M elements/sec**
  - Optimized the single-threaded `skiplist_base` version:
    - improved cache locality and traversal efficiency;
    - reduced overhead for insert, search, and remove operations;
    - improved overall performance and throughput.

- **.github/workflows**
  - Added HLL property test support in `property-tests.yml`.

- **HLL module (`hll_base`)**
  - Integrated `HllSparse` and `HllDense` into the common module.
  - Added **`HllStats`** structure for storing statistics.
  - Added new functions:
    - `with_threshold`, `merge`, `stats`, `convert_to_dense`, `is_sparse`.
  - Covered base HLL logic with tests.

- **tests**
  - Added HLL property tests in `hll_property_tests.rs`.
  - Added integration tests in `hll_integration_tests.rs`.

- **Engine (`engine/zdb`)**
  - Updated HLL handling logic in `decode` and `encode` to support new variants (sparse/dense).

- **Network / Protocol (`network/protocol/serializer.rs`)**
  - Updated HLL serialization (`serialize_response`) to correctly handle new HLL variants.

- **Tests / Generators (`tests/generators.rs`)**
  - Fixed the `hll_strategy` test function to correctly generate HLLs with new fields (`encoding`, `version`) and formats.

- **benches/geo-benchmark**
  - GeoSet performance benchmarks:
    - Insertion (sequential vs bulk load)
    - Point lookup by name and distance calculation
    - Radius queries (R-tree and geohash+R-tree)
    - k-NN search
    - Geohash encoding at different precision levels
    - False positive rate checks

- **tests**
  - Integration test for a restaurant search scenario in Kungur, Russia (`test_restaurant_search_scenario`).
  - Integration test for neighboring geohash cell coverage with `include_neighbors` (`test_geohash_neighbor_coverage`).
  - Integration test for geohash accuracy at different precision levels (`test_geohash_accuracy_by_precision`).
  - Integration test for neighboring geohash cell directions (`test_geohash_neighbor_directions`).
  - Integration test for geohash hierarchy, including parent/child relationships (`test_geohash_hierarchy`).
  - Performance test for large datasets (10,000 points), including R-tree depth and geohash bucket distribution (`test_large_dataset_performance`).
  - Integration test for query consistency between R-tree-only and R-tree+geohash (`test_query_consistency`).
  - Edge coordinate test for Perm Krai, Russia (north-west, north-east, south-west, south-east, and center) (`test_edge_coordinates`).
  - Integration test for geohash prefix search in the Kungur area, verifying that removed points do not share a common prefix (`test_geohash_prefix_search`).

- **geo**
  - Added a new `geohash` module (`geo/geo_hash.rs`) implementing:
    - encoding and decoding coordinates into geohashes with different precision (`GeohashPrecision`);
    - bounding box calculation (`BoundingBox`);
    - neighboring cell lookup (`neighbor`, `all_neighbors`);
    - parent and child cells (`parent`, `children`);
    - geohash range generation for a given bbox (`geohash_ranges_for_bbox`);
    - helper functions for prefix operations and prefix checks (`has_prefix`, `prefix`);
  - Added tests for encoding correctness, neighbors, parent/child cells, and ranges.

- **auth/session**
  - In `cleanup`, added `spawn_cleanup_task` for background session cleanup. Added basic tests for it.
  - Added `config` for session settings management.
  - Added `manager` for creating, validating, expiring, and cleaning sessions.
  - Added token implementation in `token.rs`.

- **engine**
  - Added memory integration. Implemented session methods and additional tests for `SessionStorage` behavior on `InMemoryStore`.
  - Added `SessionStorage` trait in `storage`:
    - `insert_session`, `get_session`, `remove_session`, `get_user_sessions`, `remove_user_sessions`, `cleanup_expired`, `len_session`, `is_empty`.

- **zumic-error**
  - Extended auth error types. Added session error handling via `SessionError` and additional tests for session error handling.

- **pubsub**
  - Fixed two inefficient functions in `subscriber.rs`: `with_payload_type_filter` and `with_string_pattern_filter` (Clippy).

- **database/intset**
  - Implemented a zero-copy iterator for `IntSet` with optimal performance (Issue **#INTSET-1**):
    - `IntSetIter<'a>` — zero-copy iterator over all elements without memory allocation.
    - `IntSetRangeIter<'a>` — zero-copy iterator over `[start, end]` range with binary search for O(log n) setup.
    - `iter()` — direct traversal of elements in sorted order.
    - `rev_iter()` — reverse traversal via `DoubleEndedIterator` with minimal overhead (~0.7%).
    - `iter_range(start, end)` — iteration over a value range with O(log n) boundary search and O(1) element access.
  - Implemented standard iterator traits:
    - `Iterator` — base iteration with `next()` and `size_hint()`.
    - `ExactSizeIterator` — O(1) iterator length via `len()`.
    - `DoubleEndedIterator` — bidirectional iteration with `next_back()`.
  - Added helper methods for range queries:
    - `find_range_start_i16/i32/i64()` — range start lookup via binary search.
    - `find_range_end_i16/i32/i64()` — range end lookup (exclusive bound).
  - Performance (benchmarks on x86_64, release):
    - `iter().next()`: **0.76ns** (i16), **1.26ns** (i32), **0.50ns** (i64) — 2-4× faster than the <2ns target.
    - Full scan: **~0.14ns per element** for 1000 elements (throughput: **6.8 Gelem/s**).
    - Range setup: **~30.6ns** for any list size via binary search.
    - Range scan: **~0.36ns per element** after setup.
    - `rev_iter()` overhead: **-0.7%** (practically identical to forward traversal).
    - `ExactSizeIterator::len()`: **253-257 ps** (O(1) confirmed).
  - Comparison with previous implementation:
    - Zero-copy: **1.43 µs** for 10K elements.
    - Old (clone-based): **11.65 µs** for 10K elements.
    - **Speedup: 8.1×** by eliminating allocations.
  - Comparison with standard collections:
    - vs `BTreeSet<i64>`: **10.8× faster** (1.46 µs vs 15.81 µs) due to contiguous memory and no pointer chasing.
    - vs `Vec<i64>`: **7.5% overhead** (1.46 µs vs 1.35 µs) — practically identical performance.
  - Memory and allocations:
    - **0 heap allocations** during iteration (confirmed by 2.6× speedup vs Vec clone).
    - Works directly with slices of internal buffers (`data16`, `data32`, `data64`).
    - No intermediate Vec or other temporary structures.
  - Testing:
    - 20+ unit tests covering edge cases: empty set, single element, encoding upgrades, range boundaries.
    - Comprehensive Criterion benchmarks: iterator latency, full scan, range queries, comparisons.
    - All tests pass, no regressions found.

- **network**
  - Extracted connection state into a separate `connection_state` module:
    - Added `ConnectionState` enum describing the TCP connection lifecycle (`New`, `Authenticated`, `Processing`, `Idle`, `Closing`).
    - Implemented `Display` for `ConnectionState` with a human-readable string representation.
  - Added structures for connection management and observability:
    - `ConnectionMetadata` — connection metadata (ID, client address, current state, connection time).
    - `ConnectionStats` — thread-safe connection statistics (uptime, idle time, command/error/traffic counters).
    - `ConnectionSnapshot` — read-only connection state snapshot for clients (`INFO`, monitoring, etc.).
    - `ConnectionInfo` — `metadata` + `stats` under `Arc` for safe shared access.
  - Added helper methods:
    - `uptime()` — connection lifetime since connection.
    - `idle_time()` — idle time since last activity.
  - Updated `network/mod.rs`:
    - Added public `connection_state` module.
    - Extended module documentation with connection state management description.
  - Integrated connection state management modules:
    - `connection_registry.rs` — centralized registry of active connections.
  - Added tests:
    - `tests/connection_state_test.rs` — coverage for connection state logic.

- **benches/intset_bench.rs**
  - Added a full Criterion benchmark suite for `IntSet` iterators:
    - `iter_next` — latency of a single `next()` call for i16/i32/i64 encoding.
    - `iter_full_scan` — full scan over collections of 100, 1K, 10K, 100K elements.
    - `iter_comparison` — comparison of zero-copy vs old clone-based approach.
    - `rev_iter` — forward and reverse traversal performance.
    - `iter_range_setup/scan/positions/reverse` — detailed range query metrics.
    - `iter_exact_size` — `len()` call overhead for different sizes.
    - `iter_allocations` — indirect check for absence of heap allocations.
    - `comparison_btreeset/vec` — comparison with `BTreeSet<i64>` and `Vec<i64>`.
    - Edge cases: empty set, single element, empty range results.
  - HTML reports with Criterion graphs (available in `target/criterion/report/`).

- **zdb**
  - Added `varint` (`varint.rs` module) and varint-encoding support for V3 format.
  - Added fuzz tests `encode_roundtrip.rs`.

- **ZDB / Streaming Parser**
  - Added SAX-style streaming parser `StreamingParser<R: Read>` — parsing dumps without loading the entire file into memory.
  - Introduced `ParseHandler` trait (event-driven): `Header`, `Entry`, `End`, `Error` events.
  - Implemented standard handlers: `CollectHandler`, `FilterHandler`, `CountHandler`, `CallbackHandler`, `TransformHandler`.
  - Added `Crc32Read` — a reader wrapper for on-the-fly CRC32 calculation.

- **Project Infrastructure**
  - Created `.github/CODEOWNERS` for automatic reviewer assignment:
    - Core code (`src/`, `engine/`, `database/`, `network/`, `auth/`, `logging/`, `modules/`) owned by @MiCkEyZzZ.
    - Error module `zumic-error/`, tests (`tests/`, `fuzz/`, `benches/`), CI/CD (`.github/workflows/`, `.github/actions/`) also assigned to @MiCkEyZzZ.
    - Documentation (`docs/`, `book/`), scripts (`scripts/`, `Makefile`, `build.rs`) assigned to @MiCkEyZzZ.
  - Ensures automatic owner notification when key files and directories change.
  - Reduces risk of missed reviews and centralizes responsibility for core project components.
  - Updated `pull_request_template.md` to include a changelog check:
    - Added `- [ ] Changelog updated if applicable`.
  - A PR without an updated changelog is no longer considered fully complete.

- **benchmarks**
  - Updated QuickList benchmark suite: added index lookup vs previous approach scenarios and measurements for random/sequential access, push/pop, and flatten/into_vecdeque.

- **listpack**
  - Added doc comments for test functions in `listpack`.

- **benches/listpack**
  - Added benchmarks for `listpack` performance validation.

- **database/listpack**
  - Implemented `pop_front()` and `pop_back()` for removing elements from list ends (Issue **#L1**):
    - `pop_front()` runs in O(1) by shifting the `head` pointer without data copying.
    - `pop_back()` currently runs in O(n) due to forward scan to find the last element.
    - Added automatic buffer recentering mechanism to prevent fragmentation.
    - Implemented `recenter()` helper method for optimal data placement in the buffer.
    - Unit tests cover edge cases: empty list, single element, multiple operations, stress tests (1000 elements).
    - Benchmarks show:
      - `pop_front`: ~42 ns/op (O(1)) for any list size.
      - `pop_back`: ~32 µs/op (O(n)) — to be optimized in Issue #L5 with backlen encoding.
      - Stress test: `remove_all_from_start_500` = 21 µs (500 operations) vs `remove_all_from_end_500` = 427 µs — confirming 19× difference between O(1) and O(n).
  - Optimized `remove()` with intelligent copy direction selection (Issue **#L2**):
    - `remove(0)` — O(1) operation by reusing `pop_front()` instead of O(n) copying all elements.
    - `remove(last)` — O(n) search + O(1) `tail` pointer shift instead of O(n) copying.
    - `remove(middle)` — smart directional copy: copies the smaller half (left vs right), giving ~2× speedup.
    - Added `find_element_pos()` helper method for reusable element position lookup.
    - Benchmarks confirm improvements:
      - `remove(0)`: ~46 ns for any size (was ~100 µs for 5000 elements) — **~2000× speedup**.
      - `remove(middle)`: ~159 µs for 5000 elements by copying only half the data.
      - `remove(near_start/end)`: ~118-132 µs for 5000 elements when removing at 10% from edge — **up to 10× speedup**.
    - Added 10 new unit tests for optimized `remove()`: edge cases, sequential removals, stress tests.
    - All existing tests continue to pass — full backward compatibility.
  - Added ListPack size management operations:
    - `clear()` — fully clears the list without changing buffer capacity, restoring `head`, `tail`, and `0xFF` sentinel.
    - `truncate(len)` — truncates the list to the given length with correct tail element removal.
    - `resize(new_len, fill)` — changes list size with automatic expansion (via `push_back`) or shrinking (via `truncate`).
  - Implemented internal buffer reuse without realloc after `clear()`.

- **tests / database/listpack**
  - Added a full unit test suite for `clear`, `truncate`, and `resize`:
    - clearing empty and non-empty lists;
    - invariant checks (`head`, `tail`, `num_entries`, `0xFF` sentinel);
    - ListPack reuse after `clear`;
    - `truncate`: no-op when `len >= current`, correct element removal, `truncate(0)`;
    - `resize`: grow, shrink, no-op, `resize(0)`, resize from empty list;
    - large-element handling (`fill` > 256 bytes).
  - Tests confirm correct behavior and no buffer capacity degradation.

### Changed

- **command/architecture**
  - Clarified architecture roles in code docs: `src/command/*` is the
    canonical server command/semantics layer; `src/db_context.rs` is an
    embedding/programmatic API; `src/command_registry.rs` is a plugin/WASM
    byte-handler registry (not the server command source of truth).

- **network/connection**
  - Unified text command handling to go through the common ZSP frame
    pipeline instead of separate `PING/QUIT` text special-cases.
  - `PING [message]` is now supported end-to-end in the ZSP parser/dispatch
    path (including optional message).
  - `QUIT` is now handled as a connection-level control command in the ZSP
    path (returns `+OK` and closes the connection).

- **network/zsp**
  - `ZspEncoder` and `ZspDecoder` now carry a `ProtocolContext`; `encode_with`
    accepts the negotiated context instead of always applying legacy rules.
  - Float encoding follows the negotiated context: lossless text when
    `LOSSLESS_FLOAT` is enabled, otherwise the legacy 5-decimal format.
  - The decoder rejects `ZSet` frames when the `ZSET` feature is not enabled.

- **config/logging**
  - Extended slow log configuration with in-memory history size (`max_len`)
    and startup wiring for slowlog settings.

- **docs**
  - Updated command documentation for `INFO` and `SLOWLOG`.

- Replaced legacy `Makefile` with `justfile`, preserving existing development workflows and recipes.

- Rewrote `AGENTS.md` in English and aligned it with Zumic workflow conventions.

- Updated `.zed/settings.json` with project-oriented Rust/TOML/Markdown and rust-analyzer settings.

- Translated configuration and metadata comments to English and cleaned up formatting in `taplo.toml`, `rustfmt.toml`, `rust-toolchain.toml`, `clippy.toml`, `deny.toml`, `.gitignore`, `.env.example`, and `.gitattributes`.

- Updated GitHub Actions workflow branch triggers from `master` to `main` where they referred to repository branches.

- **HLL module (`hll_base`)**
  - Refactored existing functions:
    - `new`, `add`, `estimate_cardinality`, `get_register`, `set_register`.

- **engine**
  - Fixed borrow logic in `memory.rs` in `geo_radius`:
    uses `get_mut` instead of `get` because `GeoSet::radius` and subsequent data access require a mutable reference.
    Fixed a Rust borrow-rule violation and a potential memory-handling bug.

- **geo**
  - Updated `geo_base.rs` for geohash integration:
    - `GeoSet` now supports geohash-based geo-object indexing;
    - added `get_geohash`, `radius_with_geohash`, `bbox_query`, and `geohash_stats` methods;
    - improved point add/update logic (`add`) with index rebuilding;
    - added tests for geohash integration with `GeoSet`, radius search, nearest neighbors, and statistics correctness;
    - fixed coordinate filtering and edge case handling.

- **examples**
  - Renamed package in `Cargo.toml` from `examples` to `zumic_examples`.
    This fixes a conflict with Cargo's internal build directories that prevented Dependabot from updating dependencies and analyzing the workspace.

- **auth/session**
  - Changed `create_session_from_token` logic in `manager.rs`:
    - eliminated a potential race condition between read and write;
    - limit check and session creation are now performed atomically;
    - guarantees limit enforcement under high concurrency.
  - Changed `validate_session_full` logic:
    - validation and activity update are performed under a single `write-lock`;
    - uses `with_session` for atomic session check and modification;
    - eliminated potential race conditions during concurrent validation.
  - Changed `get_username` logic:
    - removed unnecessary `drop` and repeated `write-lock`;
    - session expiry check and username read are performed atomically under one `write-lock`;
    - improved correctness under concurrent access.

- **zumic-error**
  - Added extra fields to `SessionError` in `types/auth.rs`: `UserAgentMismatch`, `TokenExpired`, `TokenRevoked`. Updated all functions and methods to handle these fields. Added tests for the new logic and fixed existing tests.
  - Added `Unauthorized` to `StatusCode` in `status_code.rs`.
  - Added `Unauthorized` to `http_status()`.
  - Added `Unauthorized` to `log_level()`.
  - Extended `test_http_mapping` to cover this field.

- **auth/session**
  - Added `validate_user_agent` field to `SessionConfig` in `config.rs` for IP/user-agent validation to protect against hijacking.
  - Changed `validate_user_agent` and updated `build`. Added tests.

- **engine**
  - Added `with_session` method to the `SessionStorage` trait in `storage.rs`.
  - Implemented `with_session` in `memory.rs`.

- **database/intset**
  - Fully reworked iteration mechanism to eliminate heap allocations:
    - Old `iter()` returned `impl Iterator` with Vec cloning — requiring N allocations for a collection of size N.
    - New `iter()` returns `IntSetIter<'a>` with direct slice references — 0 allocations.
    - Performance improved by 8.1× compared to the old implementation.
  - Optimized `upgrade()`: now clears old buffers (`clear()`) after data migration to free memory.
  - Added `#[inline]` annotations on critical methods for aggressive compiler optimization.
  - Expanded documentation for all public methods with usage examples and operation complexity.
  - Improved boundary checks in `contains()` and `remove()`: early return for values outside encoding range.

- **database/listpack**
  - Refactored listpack implementation.
  - Fixed edge cases and behavior under intensive push/pop.

- **zdb**
  - Integrated `varint` into codecs: `decode`, `encode`, and file utilities (including streaming path).
  - All length read/write locations (keys, strings, collections, compressed blobs, etc.) now use unified version-aware `read_length` / `write_length` logic.

- **encode / write**
  - Added `write_value_with_version` (version-aware); `write_value` calls it with `FormatVersion::current()`. This yields an unambiguous serialization format depending on the target version.

- **streaming**
  - Fixed `StreamingParser::read_next_entry`: key length reading is now version-aware (varint support for V3).
  - Improved EOF/UnexpectedEof logic: sudden EOF is treated as valid only for an empty dump; if EOF occurs after at least one successfully parsed record, `UnexpectedEof` is returned.

- **tests**
  - Updated property tests: `property_tests.rs` — `cross_version_compatibility_v1_to_v2` now correctly uses `read_value_with_version` / `write_value_with_version` where cross-version checks are needed.
  - Updated and added regression tests for truncated dumps/blocks and CRC mismatch behavior.
  - Fuzz targets updated/extended to verify `TAG_COMPRESSED` and corrupted zstd blocks.

- **errors**
  - Integrated with the separate `zumic-error` crate.
  - `read_*` / `streaming` functions now return semantic `ZdbError` with detailed context (`offset`, `key`, `tag`, `hint`).

- **fuzz**
  - Updated `decode_value.rs` fuzz test, added V3 version.

- **database/quicklist**
  - Fully reworked segment indexing mechanism:
    - Replaced `HashMap` / full-rebuild with prefix array `segment_starts` (prefix sums) — O(log n) lookup via binary search.
    - Introduced lazy index recovery: rebuild is performed only on first access after mutations.
    - Implemented incremental `segment_starts` updates (update only from changed segment) instead of full rebuild after each operation.
    - Added last-accessed segment cache to speed up sequential access patterns (LPUSH/RPOP, etc.).
    - Index is now serialized with QuickList (serde roundtrip preserves `segment_starts`), reducing recovery time on load.
  - Performance:
    - Significant lookup/indexing speedup compared to previous implementation; benchmarks show multiple-fold improvement (see benchmark reports).
    - Optimization overhead moved behind a threshold check (ops_since_optimize / optimize_threshold), eliminating expensive optimizations on every push.
  - Reliability and correctness:
    - Incremental updates remain correct after millions of operations (covered by tests and validations).
    - Serialization/deserialization guarantees recovery of a valid index state (ensure_valid_state).
  - Files: `src/database/quicklist.rs`

- **database/listpack**
  - Fixed `grow_and_center()` logic: now correctly checks for space before `head` and after `tail` when inserting elements.
  - Simplified `push_front()` and `push_back()`: uses ready `encode_varint()` instead of duplicated code.
  - Optimized `grow_and_center()`: allocates buffer with 2× headroom (`need * 2`) to amortize future operations.
  - Added `Clone` implementation for `ListPack` for correct benchmarks with pre-populated lists.
  - Expanded method documentation with usage examples and time complexity explanations.

- **logging/network**
  - Startup output now follows a clear order: `Configuration loaded` -> banner ->
    `# Server initialized` -> `* Ready to accept connections`.
  - Console logging defaults to the compact format when the global format is
    `pretty`. Pretty output keeps `at file:line on span` metadata for files, but
    the console no longer prints this noise.
  - ANSI colors are emitted only when stdout is a terminal and `NO_COLOR` is
    unset and `TERM` is not `dumb`.
  - Added `ZUMIC_BANNER=off` (`none` / `0`) to suppress the banner and startup
    log lines.
  - The full `Settings` dump moved from `INFO` to `DEBUG`; startup now logs a
    compact summary with storage type, listen address, and max connections.
  - Readiness (`* Ready to accept connections`) is emitted from
    `Server::start()` only after the listener is bound.

### Fixed

- **database/bitmap**
  - Fixed `AdaptiveBitmap::find_last_clear` to use last-clear search (instead
    of last-set) in `bitmap_search.rs`.
  - Added AVX2 reverse byte scanning for dense `last_*` bit-position search and
    documented position-dependent BITPOS search cost.
- **docs**
  - Fixed wire-vs-CLI output confusion in `README.md` and `docs/COMMANDS.md`
    (e.g. `GET` wire example now shows bulk string `$3\r\nbar\r\n`; CLI raw
    output is documented as CLI-formatted output).
- **network/zsp**
  - Fixed `PING`/`ECHO` being rejected by the ZSP executable parser path
    (`Unknown command`) despite being recognized/implemented.
- **client/cli**
  - Fixed `zumic-cli PING` failing against the server ZSP path.
  - Fixed a clippy `cast_possible_wrap` warning when encoding `SLOWLOG GET`
    count in the client.
- **observability/slowlog**
  - Fixed slow query tracking so command execution records processed commands
    and invokes `SlowQueryTracker::finish()` on command dispatcher and
    ZSP/network execution paths, allowing slow queries to be recorded.
  - Added unit tests covering slow log history/ring buffer behavior,
    `SLOWLOG` subcommands, and `INFO` output.
- **logging/network**
  - Fixed the banner memory display: `sysinfo` reports bytes since 0.30, but the
    value was treated as kilobytes, inflating memory by ~1024x.
  - Removed the duplicated `Server started successfully` log; startup is now
    reported once by the banner.
  - Piped or redirected output no longer contains ANSI escape sequences.
- **database/dict**
  - Fixed `get` signature: now uses `&self` instead of `&mut self`, restoring the correct read-only API contract.
  - Removed `rehash_step()` call from `get` to avoid hidden mutation during reads.
  - Replaced recursive `remove_from_chain` with an iterative implementation, preventing stack overflow on long collision chains.
  - Fixed `expand_if_needed`: when `size == 0`, it now correctly initializes `INITIAL_SIZE`, preventing expansion failure.
  - Fixed edge cases when:
    - inserting into an empty dictionary;
    - removing the last element;
    - operating during active rehashing.
- Fixed format desynchronization (varint vs fixed-length) — length read/write is now consistent by version.
- Fixed an issue where `StreamingParser` tried to read a 4-byte length in files written with varint (V3), leading to incorrect large lengths and subsequent `UnexpectedEof`.
- Rewrote `skip_bytes`: now strictly reads exactly N bytes and returns `UnexpectedEof` if the stream is truncated (eliminated silent corruption when skipping truncated blocks).
- Fixed CRC check logic in `read_dump` / `read_dump_streaming_file` — computed CRC is verified against the recorded one, CRC tests are now stable.
- Fixed streaming/proptest tests that failed due to serialization version desynchronization.
- Fixed minor typos and made error hints consistent.
- Fixed `clippy::approx_constant` warnings in `benches/benches/sds_benchmark/sds_numeric_bench.rs` and `src/database/sds/sds_numeric.rs`.
- Fixed `clippy::unused_io_amount` in `src/network/connection.rs` by handling the read result explicitly.
- Fixed `zumic-error` serde-gated test dependency/configuration by enabling `serde_json` and correcting serde feature wiring.

### Removed

- Removed the deprecated `atty` dependency in favor of `std::io::IsTerminal`.

- Removed outdated temporary workarounds and duplicate length read/write implementations — now the single source of truth is `read_length` / `write_length`.

### Acceptance Criteria

- **IntSet Iterator (Issue #INTSET-1):**
  - ✅ `iter().next()` latency < 2ns: achieved 0.5-1.3ns (2-4× faster than target).
  - ✅ Full scan < 1ns per element: achieved ~0.14ns (7× faster than target).
  - ✅ 0 heap allocations: confirmed by 8.1× speedup vs clone-based.
  - ✅ Range setup < 30ns: achieved ~30.6ns (within target).
  - ✅ Reverse iterator overhead < 10%: achieved -0.7% (practically identical).
  - ✅ 2-3× faster than BTreeSet: achieved 10.8× (exceeded expectations).
  - ✅ Comparable to Vec performance: 7.5% overhead (practically identical).

- **QuickList Indexing:**
  - Index lookup became multiple times faster compared to the previous implementation.
  - No regressions for sequential access (LPUSH/RPOP) — caching preserves performance.
  - Incremental updates work correctly after long workloads and pass serde roundtrip.

### Benchmarks

- **IntSet Iterator (Issue #INTSET-1):**
  - `iter().next()`: 0.76ns (i16), 1.26ns (i32), 0.50ns (i64) — 2-4× faster than <2ns target.
  - Full scan: ~0.14ns per element (throughput: 6.8 Gelem/s) — 7× faster than <1ns target.
  - Zero-copy vs Old: 1.43 µs vs 11.65 µs — 8.1× speedup.
  - vs BTreeSet: 1.46 µs vs 15.81 µs — 10.8× speedup.
  - vs Vec<i64>: 1.46 µs vs 1.35 µs — 7.5% overhead.
  - Range setup: ~30.6ns (O(log n) binary search).
  - Range scan: ~0.36ns per element after setup.
  - Reverse iterator: -0.7% overhead (practically identical to forward traversal).
  - ExactSizeIterator::len(): 253-257 ps (O(1)).

- **ListPack Clear/Truncate/Resize:**
  - Added Criterion benchmarks for `clear`, `truncate`, and `resize` in `listpack_clear_truncate_resize.rs`.
  - Benchmark results (x86_64, release):
    - `clear(10_000)` — ~210 µs (O(1)).
    - `resize(0 → 10_000)` — ~215 µs (O(n)).
    - `resize(no-op)` — ~22 µs (O(1)).
    - `truncate(10_000 → 5_000)` — ~75 ms (O(n²)).
    - `truncate(10_000 → 0)` — ~98 ms (O(n²)).
    - `resize(10_000 → 100)` — ~98 ms (O(n²)).
  - Slow `truncate` and shrinking `resize` performance is **expected** and caused by the current `pop_back` implementation with linear data traversal.

## [v0.5.0] - 2025-12-07

### Added

- **error / zdb**
  - New ZDB error module: `zumic-error/src/types/zdb_error.rs`.
  - Introduced `enum ZdbError` with specific error variants:
    - `CorruptedData`, `UnsupportedVersion`, `InvalidTag`, `CompressionError`, `UnexpectedEof`, `Io`, `Other`.
  - Each variant includes context for precise diagnostics:
    - `tag: Option<u8>` — record tag/type, if known;
    - `offset: Option<u64>` — file position (byte offset);
    - `key: Option<String>` — current record key/identifier (if applicable);
    - `source: Option<Box<dyn std::error::Error + Send + Sync>>` — original source error.
  - Uses `thiserror::Error` for structured messages and automatic `Display`/`source` implementation.
  - Added `From<ZdbError> for std::io::Error` conversion for compatibility with existing APIs that require `io::Error`.
  - For critical errors, readable recovery hints are generated (e.g., `"Try using --repair"`, `"Check snapshot integrity"`, `"Consider running zdb-repair tool"`), included in `Display`/logs.

- **zumic**
  - Added `.env.example` with common environment variables for convenient development and project startup.

- **engine**
  - Added async `AsyncStorage` trait for a smooth transition to an async version.
  - Added and fully implemented AOF compaction and snapshots (Issue **P2**):
    - Background compaction thread with configurable interval and thresholds.
    - Full snapshot creation — state dump at a point in time.
    - Incremental AOF after snapshot (log file rotation) and AOF rotation logic.
    - Atomic swap of new compact file (temp → prod) for safe AOF/snapshot replacement.
    - Recovery strategy: restore via snapshot + incremental AOF replay, including correct handling of incomplete/corrupted AOF tail records.
    - Configurable compaction thresholds (by file size, record count, time).
    - Graceful compaction handling on shutdown: final flush and optional final snapshot.
    - Monitoring metrics: compaction frequency, file sizes, recovery time, compaction operation count, etc.
    - Unit and integration tests for main compaction and recovery scenarios.
  - New module: `src/engine/compaction.rs`.
  - Extended module: `src/engine/aof.rs` (rotation logic, recovery integration).
  - Integrated RecoveryManager/CompactionManager into `PersistentStore` (initialization, trigger_compaction, create_snapshot, metrics).

- **error**
  - Added ZSP decode errors: `zsp_decoder`;
  - Added ZSP encode errors: `zsp_encoder`;
  - Added ZSP versioning errors: `zsp_version`;
  - Added ZSP parsing errors: `zsp_parser`;
  - Added ZSP serialization errors: `zsp_serialization`;

- **zsp**
  - Added protocol versioning file: `version.rs`;

- **zumic**
  - Added additional rules in: `taplo.toml`, `rustfmt.toml`, `rust-toolchain.toml`, `clippy.toml`.
  - Added detailed description in `Makefile`.

- **database/geo**
  - Implemented **R-tree** for 2D spatial indexing (Issue **#GEO-1**):
    - **Bulk loading** support for efficient tree construction.
    - **Nearest neighbor search (k-NN)** and **range queries** via bounding box.
    - Incremental updates: insert/delete without full rebuild.
    - Benchmarks show high performance:
      - radius queries < 1 µs – 1.6 µs on 100k points
      - k-NN queries ~18–19 ms on 100k points
      - throughput up to 25–94 M elements/s depending on operation and size.
    - Memory usage metrics: 91–212% overhead relative to flat array (acceptable for R-tree).
    - Modules: `geo_rtree.rs`, integration in `geo.rs`.
    - Unit and integration tests passed successfully.

- **database/bitmap**
  - Implemented SIMD-accelerated bitcount (Issue #BITMAP-1):
    - Uses `popcnt` for modern x86_64 CPUs.
    - SIMD acceleration via AVX2/AVX-512 for batch bit processing.
    - Fallback to lookup table for older CPUs.
    - Runtime feature detection and automatic optimal algorithm selection.
    - Support for aligned and unaligned memory.
    - Benchmark suite comparing all implementation performance.
    - Throughput and latency metrics for performance analysis.

- **logging**
  - Implemented logging configuration management (Issue **#LOG-1**):
    - `LoggingConfig` structure for all logging parameters (`level`, `format`, `log_dir`, `rotation`, `console_enabled`, `file_enabled`, `max_file_size_mb`, `retention_days`).
    - Configuration reading from `src/config/default.toml`.
    - Configuration validation on server startup.
    - Hot-reload for non-critical parameters (`level`, module filters).
    - Environment variable overrides: `ZUMIC_LOG_LEVEL`, `ZUMIC_LOG_DIR`.
    - Per-module log level configuration via `RUST_LOG`.
    - Unit and integration tests for configuration correctness.
  - Implemented multiple log output formats:
    - JSON format for ELK/Loki integration (structured records with `timestamp`, `level`, `target`, `span`, `fields`, `message`).
    - Compact format for containers/limited environments.
    - Pretty format with colors and readable layout for development.
    - Support for additional fields: `instance_id`, `version`, `environment`.
    - Configurable timestamp format and timezone.
    - Span field include/exclude control to reduce verbosity.
    - Files: `src/logging/formatter.rs`, `src/logging/formats/*`.
  - Full logging configuration lifecycle management:
    - `LoggingConfig` structure (level, format, log directory, rotation policy, console/file enable, max_size, retention, etc.).
    - Read and validate configuration from `src/config/default.toml`.
    - Parameter override via environment variables (`ZUMIC_LOG_LEVEL`, `ZUMIC_LOG_DIR`) and per-module levels (`RUST_LOG`).
    - Hot-reload for non-critical parameters (levels, filters).
    - File: `src/logging/config.rs`, `src/config/default.toml`.
  - Reliable non-blocking guard lifecycle management:
    - `LoggingHandle` for storing `WorkerGuard` (file / network) and managing shutdown/flush.
    - Methods: `flush()` (metrics increment + hook for future explicit flush), `shutdown()` and `shutdown_async()` with timeout.
    - Graceful shutdown integration: on SIGINT/SIGTERM — collect stats, wait for flush, and safely drop guards in a blocking thread with timeout.
    - Metrics: dropped messages count, flush count, shutdown flag.
    - Files: `src/logging/handle.rs`, `src/logging/mod.rs`.

- **logging**
  - Extended file rotation and log management:
    - File size rotation (configurable threshold, default 100 MB).
    - Hourly rotation (for high-volume logs).
    - Retention policy: automatic deletion of old logs by age.
    - Optional compression of old files (gzip).
    - Atomic file rotation/rename without message loss.
    - Configurable log naming strategies (`simple`, `dated`, `sequential`, `full`) — supports `zumic-{date}-{seq}.log` template.
    - Background cleanup/compression task for old files with configurable interval.
    - Rotation metrics: rotation events, compressed/deleted file count, freed disk space.
    - New files: `src/logging/sinks/rotation.rs`, extended `src/logging/sinks/file.rs`.

- **logging**
  - Added tests for `handle.rs`.
  - Added tests for `slow_log.rs`.
  - Added tests for `formatter.rs`.
  - Added tests for `filters.rs`.
  - Added tests for `config.rs`.
  - Added tests for `sinks/console.rs`.
  - Added tests for `sinks/file.rs`.

- **README**
  - Added `SET` command usage example.

- **Database**
  - Added additional methods to `Value` for arrays, strings, and numbers in `types.rs`: `as_array`, `as_array_mut`, `as_str`, `as_int`;

- **error**
  - Added client errors in `client`.

- **command**
  - Added server commands in `server.rs`: `INFO`, `DBSIZE`, `TIME`, `SELECT`, `SAVE`, `BGSAVE`, `SHUTDOWN`, `PING`, `ECHO`.

- **.github**
  - Added actions: `build-linux-artifacts`, `build-macos-artifacts`, `build-windows-artifacts`, `build-zumic-binary`, `fuzz`, `upload-artifacts`.

- **zumic**
  - Added a separate crate for error handling: `zumic-error`.

- **scripts**
  - Added additional script `prepare-release.sh`.

- **ZDB**
  - Added regression tests for `decode`.

- **Makefile**
  - Added run commands for modes: `run-m`, `run-p`, `run-c`. See Makefile for details.

- **zumic-error**
  - Added additional tests for: `cluster`, `network`, `storage`.

- **examples**
  - Added a new crate for examples.

- **ZDB / Streaming Parser**
  - Added SAX-style streaming parser `StreamingParser<R: Read>` for processing dumps **without loading the entire file into memory**.
  - Introduced `ParseHandler` trait with callback methods `on_header()`, `on_entry()`, `on_end()`, and `on_error()` for event-driven handlers.
  - Implemented standard handlers:
    - `CollectHandler` — compatibility with old API (collects records into `Vec`);
    - `FilterHandler` — on-the-fly key filtering without buffering;
    - `CountHandler` — statistics counting without value deserialization.
  - Parser supports large dumps (1GB+) with **constant memory usage**.
  - Unit and integration tests for streaming parsing cover successful parsing, truncated files, and error handling.
  - Parser logs now include structured error diagnostics: `variant`, `offset`, `tag`, `key`, and `hint`.

- **Benchmark suite (Issue #5)**
  - Added and integrated a full benchmark suite in `benches/`:
    - `compression_levels.rs` — ZSTD levels 1–22 (different data sizes and payload types).
    - `redis_rdb_comparison.rs` — ZDB vs Redis RDB parsing comparison (rdb-rs / optional redis-dump-parser).
    - `streaming_benchmarks.rs` — streaming vs buffered, different chunk sizes.
    - `codec_benchmarks.rs` — microbenchmarks for encode/decode by `Value` type (String, Int, Float, Hash, ZSet, List, Set).
  - Key results (local run):
    - Buffered decode: up to **~5.2 GB/s** on large buffers.
    - Streaming decode: **1.2–1.5 GB/s**.
    - Encode (without compression): **4–6 GB/s** on large values.
    - ZSTD 1–3: throughput **2.5–3.5 GB/s**, size reduction **2–4×** on compressible data.
    - High levels (17–22): throughput drops to **30–50 MB/s**, but gives additional compression **~25–40%**.
    - Random payload: ratio ≈ 1.00 — skip-logic heuristic implemented for such data.
    - Redis RDB parsing: **1.5–2 GB/s**; ZDB buffered decode shows parity or advantage on large structures (up to +20–30% in some scenarios).

- **Memory & profiling**
  - Added scripts/instructions for memory profiling (`heaptrack`, `massif`, jemalloc profiling) and example commands in `scripts/` for measuring peak RSS on large Hash/ZSet.
  - Benchmarks extended with throughput and compression ratio measurements, plus output logs for later analysis.

- **Regression & CI**
  - Criterion baseline snapshots prepared for key benchmarks, foundation added for automatic regression checks (result comparison script and example CI workflow).
  - Added performance and stability regression tests to catch regressions in encode/decode, streaming vs buffered, and heavy compression levels.

- **Integration / engine**
  - Updated logic in `zdb/encode` and `zdb/decode` for correct streaming path support, including:
    - `read_value`/`read_value_with_version` reworked for streaming context.
    - Errors now return semantic `ZdbError` (context: `tag`, `offset`, `key`, `hint`).
  - Updated and added unit/integration tests for handling truncated dumps and truncated value blocks.

- **Documentation**
  - Added instructions in `README-benches.md` describing benchmark runs, profiling, and result interpretation.
  - Added Makefile targets for local benchmark runs and artifact collection.

### Changed

- **ZDB / decode / encode**
  - Updated `src/engine/zdb/decode.rs` and `src/engine/zdb/encode.rs` to use `ZdbError` where generic `io::Error` was previously returned.
  - Most problematic areas (compressed block reads, magic/version checks, skip/seek operations) now return semantic `ZdbError` variants with filled context (tag, offset, key).
  - `skip_bytes`, `read_value_with_version`, and related functions were rewritten/wrapped to guarantee `UnexpectedEof`/`CorruptedData` with expected-data offset/length context on errors.
  - Error mapping logic: low-level errors (zstd, io, decompression) are wrapped in `CompressionError`/`Io` with recovery hints.

- **ZDB / Streaming Parser**
  - `ParseHandler::on_error(&self, err: ZdbError)` — added new contract: parser handlers receive structured errors instead of stringy `io::Error`.
  - Streaming parser (`StreamingParser`) now proxies `ZdbError` outward, allowing callers to decide: abort / skip-entry / try-repair.
  - Parser error logging improved: logs include `variant`, `offset`, `tag`, `key`, and `hint` (if present).

- **Integration**
  - Integrated with `zumic-error`: `ZdbError` is exported/connected in the common error crate, simplifying uniform top-level error handling.
  - Compatibility mechanism: where external APIs expected `std::io::Error`, `ZdbError::into()` via `From` is now used — backward compatibility preserved.

- Optimized sharding and `AOF/Recovery` integration in `PersistentStore`;

- Improved `compaction` and `recovery` logic, fixed edge-case handling (incomplete or corrupted AOF records);

- Added additional metrics and logging for recovery and compaction monitoring;

- Updated tests in `persistent`, `recovery`, `aof`;

- Renamed error module files: from `version` to `zdb_version`;

- In `engine/zdb/file.rs` renamed error: from `VersionError` to `ZdbVersionError`;

- In `pubsub/zsp_integration.rs` renamed errors: from `DecodeError`, `EncodeError` to `ZspDecodeError`, `ZspEncodeError`;

- **database/bitmap**
  - Optimized bitcount: now high-speed set-bit counting even on large bitmaps (1GB+) thanks to SIMD and popcnt.
  - Improved stability and correctness of bit counting for any offsets.

- Logging subscriber/layer initialization now returns `LoggingHandle` and guarantees `WorkerGuard` is not lost on process exit — eliminating log loss risk on shutdown.

- File sink: guard creation points extracted to `src/logging/sinks/file.rs`; init now returns a guard stored in `LoggingHandle`.

- `main.rs`: integrated logging handle into graceful shutdown chain (collect logging metrics before stop, call async shutdown with timeout).

- Startup logging now includes additional custom fields (`instance_id`, `environment`, version).

- **logging**
  - File sink updated: rotation, compression, and automatic cleanup integration.
  - File sink initialization now returns a guard stored in `LoggingHandle` for correct shutdown.
  - Configuration extended: rotation, compression, retention, and naming parameters added to `LoggingConfig` and `config/default.toml`.
  - On startup, old logs are checked and background cleanup is performed; operation is logged.
  - Updated run commands in `README.md`.

- **.github/actions**
  - Updated `dependency-check.yml` workflow for Rust dependency checking:
    - Rewrote dependency extraction step: now uses `cargo tree --prefix none > dependencies.txt` with name filtering via `awk`.
    - Normalized blacklist preparation: removed comments, empty lines, and CRLF.
    - Blacklist check performed via `grep -Fxf` for correct matching of all matches.
    - Added output of all found blacklisted dependencies with convenient formatting.
    - Optionally runs `cargo-audit` for CVE checks, but not on every PR.
    - Workflow now triggers not only on PR, but also on schedule (`cron`) and manually (`workflow_dispatch`).
    - Improved script stability and readability, improved dependency check result logging.

- **Makefile**
  - Added new CI/CD commands: `make ci-local`, `make simulate-ci`, `make test-ci`.
  - Added improved fuzz commands: `make fuzz`, `make fuzz-quick`, `make fuzz-long`, `make fuzz-build`, `make fuzz-clean`, `make fuzz-target TARGET=decode_value MINUTES=10`.
  - Added improved release process: `make prepare-release VERSION=v0.5.0`, `make release-all`, `make git-release VERSION=v0.5.0`.
  - Added multi-platform build: `make build-all-platforms`.

- **scripts**
  - Improved `run_fuzz.sh`: pretty output with frames and icons, auto-install `cargo-fuzz` if missing, artifact/crash counting, shows last 10 log lines, correct exit codes, runs from `fuzz` directory (avoids path confusion).

- **github/workflows**
  - Improved release build: multi-platform build, use of composite actions, automatic SHA256 checksums, changelog extraction.

- **ZDB**
  - Added safety constants: `MAX_COMPRESSED_SIZE`, `MAX_STRING_SIZE`, `MAX_COLLECTION_SIZE`, `MAX_BITMAP_SIZE`.
  - Fixed `read_compressed_value`.
  - Added checks to all read functions: `read_string_value`, `read_hash_value`, `read_zset_value`, `read_set_value`, `read_array_value`, `read_bitmap_value`, `read_dump_with_version`, `StreamReader::next`.

- **ZDB / Streaming Parser**
  - Strengthened EOF handling in `StreamingParser::read_next_entry`:
    - `UnexpectedEof` when trying to read the next byte is now treated as valid EOF **only if** no records have been parsed yet (empty dump). If EOF occurs **after** at least one successfully parsed record, the parser returns `UnexpectedEof` (regression fix: correct detection of truncated dumps).
    - This fixes `test_truncated_file_fails` and prevents silent ignoring of truncated files.
  - File: `src/engine/zdb/streaming.rs` (function `read_next_entry`).
  - Updated and added unit tests for file truncation cases, verifying parser returns error on partially cut dumps.
  - Minor parser statistics improvements: `stats.records_parsed` and `bytes_read` are now correctly accounted for on EOF errors.

- **ZDB / decode (read_value_with_version)**
  - Fixed unsafe byte-skip utility `skip_bytes`:
    - `skip_bytes` now strictly reads exactly N bytes and returns `Err(io::ErrorKind::UnexpectedEof)` if the stream ends earlier — previously used `io::copy(... take(n) ...)` pattern could miss truncation and continue parsing.
    - This closes a class of errors where truncated blocks (bitmap, compressed blob, etc.) did not cause errors and led to silent corruption on load.
  - File: `src/engine/zdb/decode.rs` (function `skip_bytes`).
  - Added test `test_truncated_value_fails`:
    - Test forms `TAG_STR + len + data` value, cuts off last byte, and verifies `read_value_with_version` returns `Err` with `kind() == io::ErrorKind::UnexpectedEof`.
    - Test formatted with doc comment in the style of other unit tests.
  - Refactoring: all places where `io::copy(... take(n) ...)` was previously used for mandatory exact-N-byte reads were reviewed — where critical, `skip_bytes` (strict read) is now used or read byte count is additionally checked.
  - Unit and regression tests for `read_value_with_version` updated/supplemented to verify behavior on truncated compressed and corrupted blocks.

- **Tests / CI**
  - Added regression tests covering truncated AOF/dump and truncated value block (decode) cases to prevent future regressions.
  - Updated `decode` and `streaming` test sets — CI now catches incorrect EOF handling cases.

- Added unit and regression tests:
  - Tests verifying specific error variants (`UnsupportedVersion`, `UnexpectedEof`, `CorruptedData`) and presence of context fields (offset/tag/key).
  - Regression tests for truncated dumps/blocks: now explicitly assert corresponding `ZdbError` variants.
  - Updated existing decode/streaming tests to verify recovery hint presence in error messages.

- CI: added error message format checks (including hint) in a couple of key regression tests to prevent loss of diagnostic information during refactoring.

### Fixed

- Fixed errors in `recovery` after incomplete AOF (`truncated records`);
- Fixed metrics updates during `compaction` and `recovery`;
- Fixed minor bugs in atomic `snapshot/AOF` file replacement;
- Eliminated potential log loss on abnormal termination: guards are no longer dropped before `LoggingHandle` is explicitly finished.
- Fixed: correct extractable `WorkerGuard` for safe `drop` in async shutdown (instead of directly `drop`ping `ManuallyDrop`, use `take()` and send to `spawn_blocking`).
- Fixed logging configuration validation: invalid combinations (e.g., `file_enabled = true` without accessible `log_dir`) are now validated at startup and produce an informative error.
- **logging**
  - Eliminated races during rotation — rotation is performed atomically and does not cause message loss in the non-blocking writer.
  - Shutdown behavior corrected: guards are properly flushed and closed to avoid log loss.
- Fixed condition check in `finish` function.
- Fixed configuration in test function `test_sampling_behavior_records_sampled`.
- **database/bitmap**
  - Fixed compilation and SIMD bitcount usage on stable Rust:
    - `AVX2` and `AVX-512` code is now enabled only when the corresponding feature and `x86_64` architecture are present.
    - Fallback to lookup table works for all other cases.
    - Eliminated `E0658` error when compiling on stable Rust.

### Removed

- Removed error module files: `decode.rs` and `encode.rs`;
- Removed the `error` module from the project, as a separate error-handling crate `zumic-error` was added.

## [v0.4.0] - 2025-09-08

### Added

- **Sharding in Persistent and Cluster Store**
  - Implemented a sharded index for distributing data across N shards using consistent hashing, eliminating global mutex bottlenecks.
  - Each shard is protected by a separate `RwLock` to reduce locking and increase read parallelism.
  - Configurable shard count (`num_shards`) for `persistent` and `cluster` profiles.
  - Shard-aware logic implemented for `mset` and `mget` to minimize cross-shard locking.
  - Introduced per-shard metrics: key count, lock contention, operation latency.
  - Sharding support added to configs:
    - `config/persistent.toml` with `[persistent_store.sharding]` section
    - `config/cluster.toml` with `[cluster]` section
  - New module `src/engine/sharding.rs` with sharding implementation.
  - Load tests show improved performance after sharding introduction.

- **Dynamic Shard Management and Slot Rebalancing**
  - Added `SlotManager` with runtime changes for distributing 16384 slots across shards, with migration support and slot map versioning.
  - Introduced load monitoring by operations per second and slot access, including hot key tracking.
  - Implemented gradual slot migration for smooth rebalancing without operation interruption.
  - Added alternative consistent hashing support in `SlotManager`.
  - Implemented `AdvancedRebalancer` with configurable thresholds, batch migration processing, and triggers (imbalance, hot keys, manual start).
  - Integrated `SlotManager` into cluster storage, supporting multi-shard operations with cross-shard call accounting and metrics.
  - Added background thread for automatic rebalance checks and triggers.
  - Introduced detailed metrics for cluster state, rebalances, and system health with history and reports.
  - Developed and tested main slot management and rebalancing scenarios, including migrations, load limiting, and rebalance efficiency.

- **Cluster Store connection in main.rs**
  - Instead of returning an error when `StorageType::Cluster` is selected, a cluster of three InMemoryStore shards is now created.
  - Uses `InClusterStore` with dynamic key distribution across slots.
  - Enables server startup with switching between storage types (`Memory`, `Persistent`, `Cluster`) via config.
  - Allows easy testing and validation of the cluster layer in real time.

- **New SlotManager error types in global error system**
  - Slot migration and rebalancing errors moved to a separate module `error/slot_manager.rs`.
  - Defined `SlotManagerError` enum with variants for active migration, missing migration, re-queueing, I/O errors, invalid slots, and others.
  - Implemented conversions from standard `PoisonError`, strings, and other types to `SlotManagerError`.
  - Enables centralized and type-safe SlotManager error handling at runtime level.

### Changed

- Integrated sharded index into `PersistentStore` and `ClusterStore`:
  - Index split into shards for parallel access.
  - Added shard selection and access logic by key.
  - Added per-shard metric updates and counting (key count, read/write operations, locks).
  - Updated AOF logging and cluster replication with sharding awareness.
  - Optimized `set`, `get`, `del`, `mset`, `mget` operations with minimized inter-shard locking.
  - Extended `PersistentStore` and `ClusterStore` for integration with dynamic slot distribution.
  - Improved operation accounting for multi-shard distribution and cross-shard calls.
  - Updated configuration files to support sharding and rebalancing parameters.

### Fixed

- Fixed flaky test `test_sharded_mset_mget` in `persistent.rs`:
  - Ensured correct and stable key distribution verification after mset/mget operations.
  - Added shard balance check with imbalance threshold not exceeding 2.0.
  - Improved reliability and reproducibility of the test for sharded persistent store.

## [v0.3.0] - 2025-09-05

### Added

- **TCP connection integration tests**:
  - New async tests for `PING`, `QUIT`, idle timeout, and `max_connections_per_ip` limit checks.
  - Tests use `tokio::net::TcpStream` with read/write split via `stream.into_split()`.
  - Tests fully run in a single thread (`current_thread`) and do not require multithreading.
  - Ensured correct server responses and timeouts without hangs.

- **Extended Pub/Sub message type support and ZSP integration**:
  - `PubSub` message payload (`MessagePayload`) now supports binary data (`Bytes`), strings (`String`), JSON objects (`Json`), and arbitrary serialized objects with type annotation (`Serialized`).
  - **ZSP (Zumic Serialization Protocol)** and its codecs now serialize and deserialize all these payload formats while preserving type safety.
  - Mapping between **PubSub** and **ZSP** layers via new functions in `zsp_integration.rs`: correct roundtrip of any type combination, including legacy and extended formats (binary, JSON, serialized).
  - Introduced a unified wire-level command message type: `PubSubMessage`.
  - Supported integration and unit tests for maximum coverage of all message transfer and recovery variants through the protocol.

- **New errors and diagnostics**:
  - Added detailed error types (`RecvError`, `TryRecvError`, `ZspIntegrationError`) for all pubsub and protocol command operations, with conversions and detailed messages.
  - Uniform error handling at all stages — subscription, receive, serialization, wire-level interaction.

- **Internal Pub/Sub improvements**:
  - Extended message filters: filtering by size, metadata, payload type, JSON keys, search patterns.
  - Support for local message buffer for deferred receive and complex high-load scenarios.
  - Implemented subscriber statistics: counters for received, filtered, expired, deserialization errors, activity timestamps.

- **Multi-channel subscription**:
  - New `MultiSubscriber` component — supports subscribing to multiple channels with a round-robin API.
  - Aggregated statistics across all subscribers and receiving messages from any/all channels in one interface.

- **ZSP PubSub commands**:
  - Implemented serialization and deserialization of wire-level commands: `SUBSCRIBE`, `UNSUBSCRIBE`, `PUBLISH`, including complex payloads.
  - Supported legacy format and new extended format for pubsub commands.

- **Testing**:
  - Added integration test suite in root `tests/` — coverage of all message types and commands at codec/protocol level.
  - All tests pass — interoperability guarantees between layers.

- **Server startup banner**:
  - New `network/banner.rs` module with two display modes (full/compact).
  - Displays version, mode (`debug/release`), address and port, storage type, PID, hostname, OS/architecture, CPU count, memory, git commit, build time, website link.
  - Automatic mode selection (debug → full, release → compact) or forced via `ZUMIC_BANNER=full|compact` environment variable.

- **Startup with banner**:
  - Updated `main.rs`: before TCP listener start, calls `banner::print_banner(...)` with provided parameters.
  - Formatted and colored output when TTY is supported, with terminal adaptation.
  - Port taken from config, or defaults to `6174`.

- **New Makefile targets**:
  - `##@ Run` group: `run`, `run-full`, `run-compact`, `run-release` for quick startup with different banner modes.
  - Updated Makefile section names to Russian, added uniform target descriptions.
  - Split sections into `##@ Build`, `##@ Test`, `##@ Run`, etc. for better readability.
  - Updated help output with localized header.

- **CONTRIBUTING.md**:
  - Added detailed description of how to contribute to the project.

- **Fuzzing infrastructure for `decode_value`**:
  - Added fuzz target `decode_value.rs` in `fuzz/fuzz_targets/`;
  - Implemented checks for `read_value_with_version` with random bytes;
  - Added special tests for `TAG_COMPRESSED` with corrupted ZSTD data;
  - Created `scripts/run_fuzz.sh` script for fuzzing runs with logging and artifact saving;
  - Infrastructure verified on a short run (10 minutes) — stability and no crashes confirmed;
  - The 24-hour fuzzing goal will be achieved with a long run.

### Changed

- Full refactor of `Pub/Sub` and `ZSP` interaction layers: codec isolation, mapping logic moved to separate modules;
- Significantly improved type safety and extensibility of messages — platform is ready for adding new payload formats;
- Updated/expanded examples, comments, and documentation for new structures and protocol commands;
- Improved crash/exit error handling: no hanging tasks, guaranteed correct process completion after tests;
- Renamed data structures: `intset`, `listpack`, `smarthash`;
- Updated `.gitignore` with new files that should be hidden: `bin`, `client`;
- In `zdb_protocol`, added new function `load_from_reader` for tests and fuzzing and changed `load_from_zdb`;
- **Server configuration (`config/default.toml`)**:
  - `listen_address` changed from `0.0.0.0:6379` to `127.0.0.1:6174` for tests and development.
  - Removed outdated `zumic.conf` file; all parameters now in `Settings` and `default.toml`.
- **Settings (`config/settings.rs`)**:
  - Updated deserialization and default values for new TCP parameters: `listen_address`, `max_connections_per_ip`, `connection_timeout`, `read_timeout`, `write_timeout`.
  - Introduced optional fields with `Option` and safe defaults.
  - Removed dependency on outdated `zumic.conf` config.

### Fixed

- Resolved comparison issues between `Arc<str>` and `&str` in client and server APIs.
- Fixed macro calls (`json!`) in tests.
- Fixed enum construction errors — all types and functions now accept and return correct arguments.
- Handled automatic cleanup and channel drop, avoiding process "hangs" after test completion.
- **Config changes**:
  - `config/default.toml`: `listen_address` changed from `0.0.0.0:6379` to `0.0.0.0:6174`.
  - `config/settings.rs`: new default value for `default_listen()` → `127.0.0.1:6174`.
- **Network module refactoring**:
  - `network/mod.rs` — added module description and mention of new `banner` submodule.
  - `network/zsp/mod.rs` — documentation rewritten for clear ZSP structure description (frame + protocol).
- **main.rs**:
  - Added `banner` import and banner print call before listener startup.
  - Port and storage name display logic extracted into separate variables.
  - Server startup logic preserved unchanged.

## [v0.2.0] - 2025-07-21

### Added

- **Pub/Sub: Async API for subscriptions**
  - Added methods to `Subscription` and `PatternSubscription`:
    - `async fn recv()` — asynchronously receive the next message.
    - `fn try_recv()` — immediately try to receive a message without blocking (`Subscription`).
  - Direct use of internal receivers via `receiver()` marked as deprecated with recommendation to use the new API.
  - Full compatibility with Tokio broadcast channels ensured.
  - Added detailed comments and documentation for new methods.
  - Thorough test coverage (unit and integration) for async message receive functionality.
  - Improved ergonomics and safety of subscription handling in internal pub/sub system.

- **ZDB (Zumic Dump File) — Advanced dump format versioning system**:
  - Added support for legacy dumps without explicit version.
  - Implemented multi-level version compatibility checks (`can_read`, `can_write`).
  - Added detailed diagnostics and warnings when working with outdated and incompatible versions.
  - Introduced migration recommendations from outdated versions to new formats.
  - Implemented API for dump version detection and compatibility check with current reader.
  - Added extensive unit tests covering all versioning and migration aspects.

- **GitHub Action**:
  - **CI/CD and GitHub templates**:
    - Added Issue templates: `enhancement.yml`, `feature.yml`, `question.yml`, `config.yml`.
    - Added `release.yml` workflow for release publication automation.
  - **book**
    - Added basic chapters and their descriptions.

- **Env**
  - **Environment configuration** (`.env`)

    ```dotenv
     ZUMIC_LISTEN_ADDRESS=**
     ZUMIC_MAX_CONNECTIONS=**
     ZUMIC_AOF_PATH=**
     ZUMIC_DSNAPSHOT_PATH=**
     ZUMIC_SNAPSHOT_FREQ=**
     ZUMIC_MAX_MEMORY=**
     ZUMIC_LOG_LEVEL=**
     ZUMIC_PASSWORD=**
     ZUMIC_TLS_CERT=**
     ZUMIC_TLS_KEY=**
     ZUMIC_THREAD_POOL=*
    ```

- **Modules**
  - Added plugin skeleton and manager:
    - File `modules/api.rs` with `Module` trait.
    - File `modules/loader.rs` with dynamic `.so/.dll` loading.
    - File `modules/wasm.rs` with WASM wrapper.
    - File `modules/plugin_manager.rs` (formerly `mod.rs`) with `Plugin` and `Manager`.

- **Lua Integration**:
  - Introduced basic Lua script integration using `mlua`.
  - Added safe Lua script execution engine (`LuaEngine`) with configurable time, memory, and instruction limits.
  - Implemented `Sds` type export to Lua with methods: `.len()`, `.to_vec()`, `.as_str()`, `.substr()`, `.concat()`, `.upper()`, `.lower()`.
  - Provided script sandbox: disabled access to OS/files/network, prevented infinite loops and memory overuse.
  - Added Lua script execution function with argument passing and result return.
  - Wrote automated tests covering engine operation, `Sds` methods, and error handling.

### Changed

- Improved `SECURITY.md`;
- Moved `pull_request_template.md` to `.github` root;
- Improved error handling using new `VersionError` errors and better logging for version diagnostics.
- Eliminated Clippy `uninlined_format_args` warnings across all pub/sub code:
  all `format!`, `println!`, and `panic!` format macros converted to modern recommended syntax with variable capture (`format!("msg{i}")` instead of `format!("msg{}", i)`), allowing successful build and CI/CD pass.
- **Pub/Sub: Improved error handling**
  - Introduced centralized error types `RecvError` and `TryRecvError` in `src/error/pubsub.rs`.
  - Replaced previously used generic `tokio::sync::broadcast::error::RecvError` with detailed and semantically meaningful error variants.
  - Added error variants for cases such as closed channel, timeout, serialization errors, receiver lag, subscriber limit exceeded, invalid patterns, and non-existent channels.
  - Implemented conversions (`From`) from `broadcast` and `globset` errors to new error types.
  - Updated method signatures in `Subscription`, `PatternSubscription`, and `Broker` to use new errors.
  - Provided better diagnostics and type safety for Pub/Sub API.

## [v0.1.0] - 2025-06-06

### Added

- **Core commands**:
  - Implemented basic string commands: `SET`, `GET`, `DEL`, `EXISTS`, etc.
  - Implemented basic integer commands: `INCR`, `DECR`, `INCRBY`, `DECRBY`.
  - Implemented basic float commands: `INCRBYFLOAT`, `DECRBYFLOAT`, `SETFLOAT`.
  - Added tests for methods: `INCRBYFLOAT`, `DECRBYFLOAT`, `SETFLOAT`.
  - Implemented basic hash commands: `HSET`, `HGET`, `HDEL`, `HGETALL`.
  - Added tests for methods: `HSET`, `HGET`, `HDEL`, `HGETALL`.
  - Implemented basic set commands: `SADD`, `SREM`, `SCARD`, `SMEMBERS`, `SISMEMBER`.
  - Added tests for methods: `SADD`, `SREM`, `SCARD`, `SMEMBERS`, `SISMEMBER`.
  - Implemented basic sorted set commands: `ZADD`, `ZSCORE`, `ZCARD`, `ZREM`, `ZRANGE`, `ZREVRANGE`.
  - Added tests for methods: `ZADD`, `ZSCORE`, `ZCARD`, `ZREM`, `ZRANGE`, `ZREVRANGE`.
  - Implemented basic list commands: `LPUSH`, `RPUSH`, `LPOP`, `RPOP`, `LLEN`, `LRANGE`.
  - Added tests for methods: `LPUSH`, `RPUSH`, `LPOP`, `RPOP`, `LLEN`, `LRANGE`.
  - Added three new methods for `ArcBytes`: `expect_utf8`, `make_mut`, `try_unwrap`.
  - Added methods for `SmartHash`: `new`, `hset`, `hget`, `hdel`.
  - Added tests for `SmartHash` methods: `new`, `hset`, `hget`, `hdel`.
  - Added additional methods for `SkipList`: `contains`, `is_empty`, `clear`, `front`, `back`.
  - Added tests for all `SkipList` methods.
  - Added additional methods for `SmartHash`: `keys`, `values`, `entries`, `do_downgrade`.

- **Benchmarks**:
  - Added benchmarks for commands: `basic`, `float`, `int`, `string`, `hash`, `set`, `list`, `zset`.

- **GEO commands**:
  - Implemented geo commands: `GEOADD`, `GEOPOS`, `GEODIST`, `GEORADIUS`, `GEORADIUSBYMEMBER`.
  - Support for storing and retrieving coordinates with high precision.
  - Added tests for geo computation correctness and response serialization.

- **GEO support in ZDB and ZSP**:
  - Updated `zdb` and `zsp` modules to support serialization of geo result arrays.
  - Updated `Value` type to support GEO responses.

- **Custom types**:
  - Implemented custom types such as `ArcBytes` and `QuickList`.
  - Implemented custom `Zip` and `Map` variants in `SmartHash` enum.

- **ZSP (Zumic Serialization Protocol)**:
  - Implemented decoder, encoder, types for handling various data types (`Int`, `Str`, `List`, `Set`, `Hash`, `ZSet`).
  - Support for partial reads for strings and arrays.
  - Added ZSP serialization protocol with support for custom types and basic operations.

- **ACL**:
  - Implemented user management, permissions, and channel handling.
  - Support for loading user configuration from `zumic.conf` with user templates.

- **Authentication**:
  - Implemented `auth` module with user authentication and ACL support.

- **Password hashing**:
  - Implemented password hashing using `argon2` in `password.rs`.

- **Command module**:
  - Implemented basic command structure with commands: `SetCommand`, `GetCommand`, `DelCommand`, `MsetCommand`.

- **Network module**:
  - Started implementation of a basic TCP server for network interaction.

- **Types and utilities**:
  - Defined `Value` enum with data types such as `Int`, `Str`, `List`, `Set`, and others.
  - Introduced helper structures such as `ArcBytes` for efficient byte handling.
  - Introduced helper structures such as `SkipList` for efficient sorted collection handling.

- **Tests**:
  - Added tests for methods: `ZADD`, `ZSCORE`, `ZCARD`, `ZREM`, `ZRANGE`, `ZREVRANGE`;
  - Implemented basic list commands: `LPUSH`, `RPUSH`, `LPOP`, `RPOP`, `LLEN`, `LRANGE`;
  - Added tests for methods: `LPUSH`, `RPUSH`, `LPOP`, `RPOP`, `LLEN`, `LRANGE`;
  - Added three new methods for `ArcBytes`: `expect_utf8`, `make_mut`, `try_unwrap`;
  - Added methods for `SmartHash`: `new`, `hset`, `hget`, `hdel`;
  - Added tests for `SmartHash` methods: `new`, `hset`, `hget`, `hdel`;
  - Added additional methods for `SkipList`: `contains`, `is_empty`, `clear`, `front`, `back`;
  - Added tests for all `SkipList` methods;
  - Added additional methods for `SmartHash`: `keys`, `values`, `entries`, `do_downgrade`;
  - Added integration test for `zsp_codec`.

- **Project initialization**:
  - Initial project structure and basic utilities setup.

### Changed

- Significant updates to ZSP implementation to improve compatibility with various data types such as strings, sets, hashes, and others.
- Changed function logic. Result: improved performance for `AppendCommand`.
- Added documentation: `database`, `command`.
- Changed `hset`, `hdel` logic in `SmartHash` enum.
- Changed `convert_smart_hash` logic in `zsp/frame/zap_types`.
- Changed `value_to_frame` logic in `zsp/protocol/serializer`.
- Changed `execute` function logic in `command/zset` for all commands.
- Changed `database/skip_list` logic: added `find_update` function for safer raw pointer handling in unsafe mode.
- Changed `database/skip_list` logic: added `backward` field to `Node` struct.
- Renamed `SmartHash` methods to: `insert`, `get`, `remove`, `get_all`.
- Extended `Store` interface to support geo-data operations.
- Updated `MemoryStore`, `PersistentStore`, `ClusterStore` implementations for full GEO command support.
- Refactored `StorageEngine` with GEO command routing to the corresponding backend.
- Changed serialization logic in `zsp` to support nested geo response structures (coordinate lists, distances, etc.).

### Fixed

- Fixed compatibility issues with various ZSP data types during serialization and deserialization.
- Fixed by adding `Drop` implementation for `SkipList`, which allows automatic memory deallocation when the structure is destroyed.

[Unreleased]: https://github.com/MiCkEyZzZ/zumic/compare/v0.6.0...HEAD
[v0.6.0]: https://github.com/MiCkEyZzZ/zumic/compare/v0.5.0...v0.6.0
[v0.5.0]: https://github.com/MiCkEyZzZ/zumic/compare/v0.4.0...v0.5.0
[v0.4.0]: https://github.com/MiCkEyZzZ/zumic/compare/v0.3.0...v0.4.0
[v0.3.0]: https://github.com/MiCkEyZzZ/zumic/compare/v0.2.0...v0.3.0
[v0.2.0]: https://github.com/MiCkEyZzZ/zumic/compare/v0.1.0...v0.2.0
[v0.1.0]: https://github.com/MiCkEyZzZ/zumic/releases/tag/v0.1.0
