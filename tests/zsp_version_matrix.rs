#![allow(clippy::approx_constant)]

use std::{borrow::Cow, collections::HashMap, fs, path::PathBuf};

use proptest::prelude::*;
use zumic::zsp::{
    error::VersionError,
    version::{
        transcode, Features, Hello, ProtocolContext, ProtocolState, ProtocolVersion, ServerCaps,
    },
    ZspDecoder, ZspEncoder, ZspFrame,
};

const V1: ProtocolVersion = ProtocolVersion::V1;
const V2: ProtocolVersion = ProtocolVersion::V2;

/// Versions the test matrix is required to cover.
///
/// Adding a new [`ProtocolVersion`] without extending this list and adding
/// matching fixtures under `tests/fixtures/zsp/vN` must fail CI.
const MATRIX_VERSIONS: [ProtocolVersion; 2] = [V1, V2];

/// A context that enables every feature available in `version`.
fn context_for(version: ProtocolVersion) -> ProtocolContext {
    ProtocolContext::new(version, version.available_features())
}

fn fixtures_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/zsp")
}

fn fixture_path(
    version: ProtocolVersion,
    name: &str,
) -> PathBuf {
    fixtures_root()
        .join(format!("v{}", version.get()))
        .join(name)
}

/// Every version this build accepts, derived from the version constants.
fn supported_versions() -> Vec<ProtocolVersion> {
    (ProtocolVersion::MIN_SUPPORTED.get()..=ProtocolVersion::CURRENT.get())
        .map(|raw| ProtocolVersion::new(raw).expect("every supported version must parse"))
        .collect()
}

/// First version newer than this build, used for unknown-version tests.
fn future_version() -> u16 {
    ProtocolVersion::CURRENT
        .get()
        .checked_add(1)
        .expect("CURRENT must leave room for a future version")
}

/// Server policies covering every supported min/max pair plus feature limits.
fn server_matrix() -> Vec<ServerCaps> {
    let mut servers = Vec::new();

    for min in MATRIX_VERSIONS {
        for max in MATRIX_VERSIONS {
            if min <= max {
                servers.push(ServerCaps {
                    min,
                    max,
                    features: Features::ALL_KNOWN,
                });
            }
        }
    }

    servers.push(ServerCaps {
        min: V1,
        max: ProtocolVersion::CURRENT,
        features: Features::NONE,
    });
    servers.push(ServerCaps {
        min: ProtocolVersion::CURRENT,
        max: ProtocolVersion::CURRENT,
        features: Features::ZSET,
    });

    servers
}

fn load_fixture(
    version: ProtocolVersion,
    name: &str,
) -> Vec<u8> {
    let path = fixture_path(version, name);
    fs::read(&path).unwrap_or_else(|e| panic!("failed to read {}: {e}", path.display()))
}

/// Frames that have a golden byte fixture for every supported version.
fn golden_cases() -> Vec<(&'static str, ZspFrame<'static>)> {
    vec![
        ("simple_string.bin", ZspFrame::SimpleString("OK".into())),
        ("error.bin", ZspFrame::FrameError("ERR boom".into())),
        ("integer.bin", ZspFrame::Integer(42)),
        ("float.bin", ZspFrame::Float(3.14)),
        ("bool_true.bin", ZspFrame::Bool(true)),
        ("bool_false.bin", ZspFrame::Bool(false)),
        (
            "bulk_string.bin",
            ZspFrame::BulkString(Some(b"hello".to_vec())),
        ),
        ("null_bulk.bin", ZspFrame::BulkString(None)),
        ("null.bin", ZspFrame::Null),
        (
            "array.bin",
            ZspFrame::Array(vec![
                ZspFrame::SimpleString("hello".into()),
                ZspFrame::Integer(7),
            ]),
        ),
        (
            "map.bin",
            ZspFrame::Map(HashMap::from([(
                Cow::Borrowed("key"),
                ZspFrame::SimpleString(Cow::Borrowed("val")),
            )])),
        ),
        (
            "zset.bin",
            ZspFrame::ZSet(vec![
                ("member1".to_string(), 1.5),
                ("member2".to_string(), 2.5),
            ]),
        ),
    ]
}

#[test]
fn test_version_matrix_matches_supported_versions() {
    let supported = supported_versions();

    assert_eq!(
        supported,
        MATRIX_VERSIONS.to_vec(),
        "ZSP supports {supported:?} but the test matrix covers {MATRIX_VERSIONS:?}; \
         add the new version to MATRIX_VERSIONS and add fixtures under tests/fixtures/zsp/vN"
    );
    assert_eq!(MATRIX_VERSIONS[0], ProtocolVersion::MIN_SUPPORTED);
    assert_eq!(
        *MATRIX_VERSIONS.last().expect("matrix is not empty"),
        ProtocolVersion::CURRENT
    );
    assert_eq!(ServerCaps::default().min, ProtocolVersion::MIN_SUPPORTED);
    assert_eq!(ServerCaps::default().max, ProtocolVersion::CURRENT);
}

#[test]
fn test_every_supported_version_has_golden_fixtures() {
    let supported = supported_versions();
    let root = fixtures_root();

    let mut expected_dirs: Vec<String> = supported
        .iter()
        .map(|version| format!("v{}", version.get()))
        .collect();
    expected_dirs.sort();

    let mut actual_dirs: Vec<String> = fs::read_dir(&root)
        .unwrap_or_else(|e| panic!("failed to read {}: {e}", root.display()))
        .map(|entry| entry.expect("fixture directory entry").path())
        .filter(|path| path.is_dir())
        .map(|path| {
            path.file_name()
                .expect("fixture directory name")
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    actual_dirs.sort();

    assert_eq!(
        actual_dirs,
        expected_dirs,
        "fixture directories under {} must match supported versions {supported:?}",
        root.display()
    );

    for version in supported {
        for (name, _) in golden_cases() {
            let path = fixture_path(version, name);
            let metadata = fs::metadata(&path)
                .unwrap_or_else(|e| panic!("missing fixture {}: {e}", path.display()));

            assert!(
                metadata.is_file() && metadata.len() > 0,
                "fixture {} must be a non-empty file",
                path.display()
            );
        }
    }
}

#[test]
fn test_golden_fixtures_match_encoder_and_decoder_for_every_version() {
    for version in MATRIX_VERSIONS {
        let ctx = context_for(version);

        for (name, expected) in golden_cases() {
            let golden = load_fixture(version, name);

            let encoded = ZspEncoder::encode_with(&expected, ctx).expect("encoder must succeed");
            assert_eq!(
                encoded,
                golden,
                "v{} encoder output differs from fixture {name}",
                version.get()
            );

            let mut decoder = ZspDecoder::with_context(ctx);
            let mut slice = golden.as_slice();
            let decoded = decoder
                .decode(&mut slice)
                .expect("decoder must accept the golden bytes")
                .expect("golden fixture must contain a complete frame");

            assert_eq!(
                decoded,
                expected,
                "v{} decoder output differs for fixture {name}",
                version.get()
            );
            assert!(
                slice.is_empty(),
                "v{} fixture {name} has trailing bytes",
                version.get()
            );
        }
    }
}

#[test]
fn test_codec_roundtrips_at_every_version() {
    for version in MATRIX_VERSIONS {
        let ctx = context_for(version);

        for (_, frame) in golden_cases() {
            let bytes = ZspEncoder::encode_with(&frame, ctx).expect("encode");
            let mut decoder = ZspDecoder::with_context(ctx);
            let mut slice = bytes.as_slice();

            let decoded = decoder
                .decode(&mut slice)
                .expect("decode")
                .expect("complete frame");

            assert_eq!(decoded, frame, "v{} round-trip", version.get());
            assert!(slice.is_empty(), "v{} trailing bytes", version.get());
        }
    }
}

#[test]
fn test_float_precision_follows_the_negotiated_version() {
    let frame = ZspFrame::Float(3.141_592_653_589_793);

    let v1 = ZspEncoder::encode_with(&frame, context_for(V1)).expect("v1 encode");
    let v2 = ZspEncoder::encode_with(&frame, context_for(V2)).expect("v2 encode");

    assert_eq!(v1, b",3.14159\r\n", "v1 keeps the legacy 5-decimal format");
    assert!(
        v2.starts_with(b",3.141592653589793\r\n"),
        "v2 must round-trip with full precision, got {v2:?}"
    );
    assert_ne!(v1, v2);
}

#[test]
fn test_media_type_feature_availability_is_consistent() {
    assert_eq!(V1.available_features(), Features::ZSET);
    assert!(V2.available_features().contains(Features::ZSET));
    assert!(V2.available_features().contains(Features::LOSSLESS_FLOAT));

    // Context creation drops features the version does not provide.
    assert_eq!(
        ProtocolContext::new(V1, Features::ALL_KNOWN).features(),
        Features::ZSET
    );
    assert_eq!(
        ProtocolContext::new(V2, Features::ALL_KNOWN).features(),
        Features::ALL_KNOWN
    );
}

#[test]
fn test_negotiation_matrix_covers_every_client_and_server_range() {
    let servers = server_matrix();
    let max_client = future_version();

    for server in servers {
        for client_min in 0..=max_client {
            for client_max in 0..=max_client {
                let hello = Hello {
                    min: client_min,
                    max: client_max,
                    features: Features::ALL_KNOWN,
                };
                let result = server.negotiate(hello);

                if client_min > client_max {
                    assert!(
                        matches!(result, Err(VersionError::InvalidHello(_))),
                        "min > max must be rejected"
                    );
                    continue;
                }

                let lo = client_min.max(server.min.get());
                let hi = client_max.min(server.max.get());

                if lo > hi {
                    assert!(
                        matches!(result, Err(VersionError::NoCommonVersion { .. })),
                        "client {client_min}..={client_max} vs server {:?} must not overlap",
                        server
                    );
                    continue;
                }

                let ctx = result.expect("overlapping ranges must negotiate");
                let version = ProtocolVersion::new(hi).expect("negotiated version must be valid");
                let expected_features = Features::ALL_KNOWN
                    .intersection(server.features)
                    .intersection(version.available_features());

                assert_eq!(ctx.version(), version);
                assert_eq!(ctx.features(), expected_features);
                assert!(
                    version.available_features().contains(ctx.features()),
                    "negotiated features must be available in v{}",
                    version.get()
                );
            }
        }
    }
}

#[test]
fn test_unknown_future_versions_are_handled() {
    let server = ServerCaps::default();
    let future = future_version();
    let far_future = future + 1;

    // A completely future range has no overlap.
    assert!(matches!(
        server.negotiate(Hello {
            min: future,
            max: far_future,
            features: Features::ALL_KNOWN,
        }),
        Err(VersionError::NoCommonVersion {
            client_min,
            client_max,
            ..
        }) if client_min == future && client_max == far_future
    ));

    // A wide range that includes a future version clamps to the current one.
    let ctx = server
        .negotiate(Hello {
            min: ProtocolVersion::MIN_SUPPORTED.get(),
            max: far_future,
            features: Features::ALL_KNOWN,
        })
        .expect("wide range must negotiate");
    assert_eq!(ctx.version(), ProtocolVersion::CURRENT);

    // Zero and future versions are not valid protocol versions.
    assert_eq!(ProtocolVersion::new(0), None);
    assert_eq!(ProtocolVersion::new(future), None);
    assert_eq!(ProtocolVersion::new(u16::MAX), None);
}

#[test]
fn test_malformed_hello_frames_are_rejected() {
    let bad_frames = [
        // Not an array.
        ZspFrame::SimpleString("HELLO".into()),
        // Too few fields.
        ZspFrame::Array(vec![
            ZspFrame::SimpleString("HELLO".into()),
            ZspFrame::Integer(1),
        ]),
        // Version must be numeric.
        ZspFrame::Array(vec![
            ZspFrame::SimpleString("HELLO".into()),
            ZspFrame::SimpleString("one".into()),
            ZspFrame::Integer(2),
        ]),
        // Features must be an integer.
        ZspFrame::Array(vec![
            ZspFrame::SimpleString("HELLO".into()),
            ZspFrame::Integer(1),
            ZspFrame::Integer(2),
            ZspFrame::SimpleString("zset".into()),
        ]),
    ];

    for frame in bad_frames {
        assert!(
            matches!(
                Hello::from_frame(&frame),
                Err(VersionError::InvalidHello(_))
            ),
            "expected InvalidHello for {frame:?}"
        );
    }
}

#[test]
fn test_hello_with_min_greater_than_max_is_rejected() {
    let server = ServerCaps::default();
    let hello = Hello {
        min: 2,
        max: 1,
        features: Features::ALL_KNOWN,
    };

    // The frame parses, but negotiation rejects the inverted range.
    let frame = hello.to_frame();
    let parsed = Hello::from_frame(&frame).expect("frame is syntactically valid");
    assert!(matches!(
        server.negotiate(parsed),
        Err(VersionError::InvalidHello(_))
    ));
}

#[test]
fn test_truncated_handshake_is_incomplete_not_a_frame() {
    let bytes = ZspEncoder::encode(&Hello::current().to_frame()).expect("encode HELLO");

    for cut in 1..bytes.len() {
        let mut decoder = ZspDecoder::new();
        let mut slice = &bytes[..cut];

        match decoder.decode(&mut slice) {
            Ok(None) | Err(_) => {}
            Ok(Some(frame)) => {
                panic!("truncated HELLO ({cut} bytes) decoded as {frame:?}");
            }
        }
    }

    let truncated = &bytes[..bytes.len() - 1];
    let result = transcode(truncated, ProtocolContext::LEGACY, ProtocolContext::LEGACY);
    assert!(
        matches!(
            result,
            Err(VersionError::Incomplete) | Err(VersionError::Decode(_))
        ),
        "truncated HELLO must not transcode, got {result:?}"
    );
}

#[test]
fn test_trailing_bytes_after_hello_are_rejected_by_transcode() {
    let mut bytes = ZspEncoder::encode(&Hello::current().to_frame()).expect("encode HELLO");
    bytes.push(b'X');

    assert!(matches!(
        transcode(&bytes, ProtocolContext::LEGACY, ProtocolContext::LEGACY),
        Err(VersionError::TrailingBytes(1))
    ));
}

#[test]
fn test_handshake_gate_allows_exactly_one_negotiation() {
    let server = ServerCaps::default();

    let mut state = ProtocolState::new();
    assert!(state.hello_allowed);
    assert!(!state.should_close);
    assert_eq!(state.ctx, ProtocolContext::LEGACY);

    // What the connection handler does after a successful HELLO.
    state.ctx = server
        .negotiate(Hello::current())
        .expect("current HELLO must negotiate");
    state.hello_allowed = false;

    assert_eq!(state.ctx.version(), ProtocolVersion::CURRENT);
    assert!(
        !state.hello_allowed,
        "a duplicate or late HELLO must see a closed gate"
    );

    // Defaults mirror the initial state.
    let default = ProtocolState::default();
    assert!(default.hello_allowed);
    assert!(!default.should_close);
    assert_eq!(default.ctx, ProtocolContext::LEGACY);
}

#[test]
fn test_legacy_client_without_handshake_uses_v1() {
    let mut decoder = ZspDecoder::new();
    assert_eq!(*decoder.context(), ProtocolContext::LEGACY);

    let golden = load_fixture(V1, "array.bin");
    let mut slice = golden.as_slice();
    let frame = decoder.decode(&mut slice).expect("decode").expect("frame");

    assert_eq!(
        frame,
        ZspFrame::Array(vec![
            ZspFrame::SimpleString("hello".into()),
            ZspFrame::Integer(7),
        ])
    );

    // Legacy encoding keeps the v1 float precision.
    let encoded = ZspEncoder::encode(&ZspFrame::Float(3.14)).expect("encode");
    assert_eq!(encoded, b",3.14000\r\n");
}

#[test]
fn test_zset_requires_the_zset_feature() {
    let frame = ZspFrame::ZSet(vec![("member".to_string(), 1.5)]);
    let bytes = ZspEncoder::encode_with(&frame, context_for(V1)).expect("v1 allows ZSet");

    let without_feature = ProtocolContext::new(V2, Features::LOSSLESS_FLOAT);
    assert!(!without_feature.supports(Features::ZSET));

    // The encoder refuses to emit a frame the context does not allow.
    assert!(ZspEncoder::encode_with(&frame, without_feature).is_err());

    // The decoder refuses to parse it as well.
    let mut decoder = ZspDecoder::with_context(without_feature);
    let mut slice = bytes.as_slice();
    assert!(decoder.decode(&mut slice).is_err());
}

#[test]
fn test_no_common_version_reports_the_server_range() {
    let server = ServerCaps {
        min: V2,
        max: V2,
        features: Features::ALL_KNOWN,
    };
    let err = server
        .negotiate(Hello {
            min: 1,
            max: 1,
            features: Features::ALL_KNOWN,
        })
        .expect_err("no overlap");

    let message = err.to_string();
    assert!(message.contains("server 2..=2"), "{message}");

    match err.to_frame() {
        ZspFrame::FrameError(err) => {
            assert!(err.starts_with("NOPROTO "), "{err}");
            assert!(err.contains("server 2..=2"), "{err}");
        }
        other => panic!("expected FrameError, got {other:?}"),
    }
}

#[test]
fn test_hello_reply_roundtrips_and_rejects_unknown_versions() {
    let ctx = ProtocolContext::current();
    let reply = ctx.to_reply_frame();

    assert_eq!(
        ProtocolContext::from_reply_frame(&reply).expect("parse"),
        ctx
    );

    // A version that fits the wire type but is unknown to this build.
    let future = future_version();
    let unknown = ZspFrame::Array(vec![
        ZspFrame::SimpleString("HELLO".into()),
        ZspFrame::Integer(i64::from(future)),
        ZspFrame::Integer(0),
    ]);
    assert!(matches!(
        ProtocolContext::from_reply_frame(&unknown),
        Err(VersionError::UnsupportedVersion(v)) if v == future
    ));
}

proptest! {
    #[test]
    fn test_decoders_never_panic_on_arbitrary_bytes(bytes in proptest::collection::vec(any::<u8>(), 0..=512)) {
        for version in MATRIX_VERSIONS {
            let mut decoder = ZspDecoder::with_context(context_for(version));
            let mut slice = bytes.as_slice();
            let _ = decoder.decode(&mut slice);
        }
    }
}
