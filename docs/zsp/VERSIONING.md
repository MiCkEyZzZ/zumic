# ZSP Protocol Versioning

This document describes the ZSP (Zumic Serialization Protocol) versioning model
implemented for issue #306 (ZSP-1).

ZSP uses an explicit connection handshake (`HELLO`) to negotiate a protocol version
and feature flags. After negotiation, both peers use the negotiated `ProtocolContext`
for decoding and encoding on that connection.

## Current versions

| Version             | Status                      | Wire/behavior changes                                                                                                                    | Features available       |
|---------------------|-----------------------------|------------------------------------------------------------------------------------------------------------------------------------------|--------------------------|
| `1` (`V1`)          | Supported (legacy baseline) | Baseline ZSP behavior used before explicit negotiation. Float frames are encoded with legacy fixed precision (`{:.5}`, e.g. `,3.14000`). | `ZSET`                   |
| `2` (`V2`, current) | Supported (default/current) | Float frames use lossless `f64` string formatting (`{}`), preserving round-trip precision.                                               | `ZSET`, `LOSSLESS_FLOAT` |

Constants in code (`src/network/zsp/version.rs`):

- `ProtocolVersion::MIN_SUPPORTED = V1`
- `ProtocolVersion::CURRENT = V2`
- `Features::ALL_KNOWN = ZSET | LOSSLESS_FLOAT`

## Feature flags

Feature flags are represented as a bit set (`Features`, `u32`):

| Flag              | Bit                               | Meaning                                                               | Introduced |
|-------------------|-----------------------------------|-----------------------------------------------------------------------|------------|
| `ZSET`            | `1 << 0`                          | `ZSet` frame (`^...`) is allowed.                                     | V1         |
| `LOSSLESS_FLOAT`  | `1 << 1`                          | Float frames are encoded losslessly (`{}`) instead of legacy `{:.5}`. | V2         |

Rules:

- A context only keeps features available in its negotiated version (`ProtocolContext::new`
  intersects requested features with `version.available_features()`).
- The encoder rejects frames that require a disabled feature (for example, `ZSet`
  without `ZSET` -> encode error).
- The decoder rejects version/feature-gated frames when the feature is not enabled
  (for example, `ZSet` without `ZSET` -> decode error).

## Negotiation flow

### Wire format

Client request (ZSP array frame):

```text
HELLO <min> <max> [features]
```

- `min`, `max`: integer protocol versions the client accepts.
- `features` (optional): integer bitmask of requested features.
- If `features` is omitted, the server treats it as `Features::ALL_KNOWN`.

Examples:

```text
*4\r\n+HELLO\r\n:1\r\n:2\r\n:3\r\n   # min=1 max=2 features=ZSET|LOSSLESS_FLOAT
*3\r\n+HELLO\r\n:1\r\n:2\r\n         # min=1 max=2 features omitted => ALL_KNOWN
```

Server success reply:

```text
*3\r\n+HELLO\r\n:<version>\r\n:<features>\r\n
```

The reply contains the negotiated version and the effective feature bitmask.

### Server algorithm

`ServerCaps::negotiate(hello)` (`src/network/zsp/version.rs`):

1. Reject if `hello.min > hello.max` (`InvalidHello`).
2. Compute overlap:
   - `lo = max(client.min, server.min)`
   - `hi = min(client.max, server.max)`
3. If there is no overlap, reject with `NoCommonVersion` (includes client and server
   ranges).
4. Pick the highest mutually supported version (`hi`).
5. Compute effective features as:
   - `client.features & server.features & version.available_features()`
6. Return `ProtocolContext { version, features }`.

### Connection behavior

Implemented in `src/network/connection.rs`:

- New connections start in `ProtocolContext::LEGACY` (`V1`, legacy behavior).
- `HELLO` is allowed **only once** and **only before the first regular command**.
- On successful `HELLO`:
  - server negotiates using `ConnectionConfig.server_caps`;
  - stores negotiated context in connection state;
  - applies context to decoder (`set_context`);
  - encodes responses with negotiated context (`encode_with`);
  - replies with the negotiated `HELLO` response.
- On malformed, unsupported, or non-overlapping `HELLO`:
  - server sends a `NOPROTO ...` frame error;
  - closes the connection.
- On duplicate/late `HELLO`:
  - server sends `NOPROTO handshake rejected: HELLO is only allowed once, before
    the first command`;
  - closes the connection.
- Legacy clients that never send `HELLO` continue to work using the legacy context.

## Error codes / handshake errors

ZSP currently represents frame errors as `FrameError` strings. Handshake/version
negotiation errors use the `NOPROTO` prefix so clients can distinguish protocol
negotiation failures.

`VersionError::to_frame()` maps negotiation errors to:

```text
-NOPROTO <message>\r\n
```

| Error                                                | When it happens                                                                                             | Message shape                                                     |
|------------------------------------------------------|-------------------------------------------------------------------------------------------------------------|-------------------------------------------------------------------|
| `InvalidHello`                                       | Malformed `HELLO` frame/arguments, bad numeric field, or `min > max`.                                       | `NOPROTO invalid HELLO: ...`                                      |
| `NoCommonVersion`                                    | Client/server version ranges do not overlap.                                                                | `NOPROTO no common protocol version (client X..=Y, server A..=B)` |
| `UnsupportedVersion`                                 | A version number is outside this build's supported set (e.g. parsing a reply/context with unknown version). | `NOPROTO unsupported protocol version <n>`                        |
| `Rejected`                                           | Handshake rejected by policy (currently duplicate/late `HELLO`).                                            | `NOPROTO handshake rejected: ...`                                 |
| `Decode` / `Encode` / `Incomplete` / `TrailingBytes` | Transcode or frame parsing/encoding failures in versioning utilities.                                       | `NOPROTO ...` (via `Display`)                                     |

Notes:

- The server currently emits `NOPROTO` handshake errors for
  invalid/unsupported/duplicate/late HELLO on live connections.
- Non-handshake command/protocol errors use existing ZSP error formats (for example
  `-ERR ...`).

## Compatibility and downgrade-protection rules

Current implementation rules:

- **Highest common version:** negotiation selects the highest version in the overlap,
  not the client's minimum.
- **Fail closed:** malformed HELLO, inverted ranges, or no overlap do not fall back
  silently; the server returns `NOPROTO` and closes the connection.
- **No silent feature upgrade:** features are intersected with server policy and
  version capabilities; unavailable/unknown bits are not enabled.
- **Single negotiation point:** `HELLO` is accepted only once before the first regular
  command; late/duplicate HELLO is rejected and the connection is closed. This prevents
  mid-connection renegotiation/downgrade.
- **Legacy compatibility:** clients that do not send `HELLO` remain on `LEGACY`
  (V1) behavior.
- **Bounded version set:** unknown/future version numbers outside supported range
  are not accepted as negotiated versions.

Security note (current limitation):

- ZSP negotiation currently has no cryptographic downgrade protection (no TLS
  binding / no handshake transcript binding to authentication).
- If/when TLS or authentication is added at the protocol layer, the negotiated
  version/features should be bound to that authenticated channel/transcript to
  prevent on-path downgrade attempts.

## Deprecation policy

Policy for protocol versions/features:

- Additive changes should be introduced behind a new version and/or feature flag.
- Existing supported versions must keep their wire behavior stable (golden fixtures/tests).
- A version/feature may be deprecated only after:
  1. a replacement version/feature is available;
  2. release notes/changelog document the deprecation and migration path;
  3. a deprecation window is announced (minimum: one minor release cycle, unless
  a security issue requires faster removal).
- Removing a supported version requires updating `MIN_SUPPORTED`/`CURRENT`, negotiation
  tests, golden fixtures, this document, and passing the version matrix gate.
- Security-sensitive downgrades should be disallowed by policy; versions with known
  security issues should be disabled rather than left negotiable.

## Per-version changelog

### V1

- Legacy ZSP baseline.
- `ZSet` frame (`^`) available (`ZSET` feature).
- Float encoding uses legacy fixed precision (`{:.5}`).

### V2

- Adds `LOSSLESS_FLOAT` feature.
- Float encoding uses lossless `f64` formatting (`{}`), preserving round-trip precision.
- Negotiation selects V2 when both peers support it (default server caps are `V1..=V2`).

## Tests / fixtures

- `src/network/zsp/version.rs` — negotiation and codec unit tests.
- `tests/zsp_version_matrix.rs` — cross-version matrix and golden fixture checks.
- `tests/fixtures/zsp/v1/*`, `tests/fixtures/zsp/v2/*` — per-version golden wire
  fixtures.
- `tests/zsp_handshake_e2e.rs` — live TCP handshake behavior (legacy/no HELLO, malformed,
  unknown future version, duplicate/late, truncated).
- `fuzz/fuzz_targets/zsp_handshake.rs`,
  `fuzz/fuzz_targets/zsp_versioned_decode.rs` — fuzz coverage for handshake and
  version-selected decode paths.
- CI gate: the `ZSP version matrix gate` job runs `tests/zsp_version_matrix.rs`.
  Adding a supported version without updating `MATRIX_VERSIONS` and adding
  `tests/fixtures/zsp/vN` fails the build.
