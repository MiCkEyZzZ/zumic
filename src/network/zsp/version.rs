//! ZSP protocol versioning, feature flags and handshake negotiation.

use std::{borrow::Cow, fmt, ops};

use crate::zsp::{error::VersionError, ZspDecoder, ZspEncoder, ZspFrame};

/// A supported ZSP protocol version.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ProtocolVersion(u16);

/// Optional protocol capabilities, represented as a bit set.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Features(u32);

/// The negotiation state of a connection: version plus enabled features.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ProtocolContext {
    version: ProtocolVersion,
    features: Features,
}

/// Per-connection protocol negotiation state.
pub struct ProtocolState {
    /// Negotiated version and features (legacy until `HELLO` succeeds).
    pub ctx: ProtocolContext,

    /// `HELLO` is accepted only once, before the first regular command.
    pub hello_allowed: bool,

    /// Set when the connection must close after the current frame.
    pub should_close: bool,
}

/// The client's opening message: acceptable version range and wanted features.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Hello {
    /// Lowest version the client accepts (raw: it may be unknown to us)
    pub min: u16,

    /// Highest version the client accepts (raw: it may be unknown to us)
    pub max: u16,

    /// Features the client would like to use
    pub features: Features,
}

/// What the server is willing to speak.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ServerCaps {
    /// Lowest version the server accepts
    pub min: ProtocolVersion,

    /// Highest version the server accepts
    pub max: ProtocolVersion,

    /// Features the server allows
    pub features: Features,
}

impl ProtocolVersion {
    /// Legacy protocol (the behavior before versioning existed).
    pub const V1: Self = Self(1);

    /// Adds lossless float encoding.
    pub const V2: Self = Self(2);

    /// Oldest version this build can speak.
    pub const MIN_SUPPORTED: Self = Self::V1;

    /// Newest version this build can speak.
    pub const CURRENT: Self = Self::V2;

    /// Returns the version for `raw`, or `None` if it is not supported.
    #[must_use]
    pub const fn new(raw: u16) -> Option<Self> {
        if raw >= Self::MIN_SUPPORTED.0 && raw <= Self::CURRENT.0 {
            Some(Self(raw))
        } else {
            None
        }
    }

    /// Returns the numeric wire value.
    #[must_use]
    pub const fn get(self) -> u16 {
        self.0
    }

    /// Features that exist in this version (and may therefore be negotiated).
    #[must_use]
    pub const fn available_features(self) -> Features {
        if self.0 >= 2 {
            Features::ALL_KNOWN
        } else {
            Features::ZSET
        }
    }
}

impl Features {
    /// No optional features.
    pub const NONE: Self = Self(0);

    /// The ZSP `ZSet` frame (`^`), which is not part of RESP3.
    pub const ZSET: Self = Self(1 << 0);

    /// `Float` frames are written with round-trip precision (v2+).
    pub const LOSSLESS_FLOAT: Self = Self(1 << 1);

    /// Every feature known to this build.
    pub const ALL_KNOWN: Self = Self(Self::ZSET.0 | Self::LOSSLESS_FLOAT.0);

    /// Returns the raw bits.
    #[must_use]
    pub const fn bits(self) -> u32 {
        self.0
    }

    /// Builds a set from raw bits, dropping bits this does not know.
    #[must_use]
    pub const fn from_bits_truncate(bits: u32) -> Self {
        Self(bits & Self::ALL_KNOWN.0)
    }

    /// Returns `true` if every feature in `other` is present.
    #[must_use]
    pub const fn contains(
        self,
        other: Self,
    ) -> bool {
        self.0 & other.0 == other.0
    }

    /// Returns the union of two sets.
    #[must_use]
    pub const fn union(
        self,
        other: Self,
    ) -> Self {
        Self(self.0 | other.0)
    }

    /// Returns the intersection of two sets.
    #[must_use]
    pub const fn intersection(
        self,
        other: Self,
    ) -> Self {
        Self(self.0 & other.0)
    }
}

impl ProtocolContext {
    /// Context of a connection that has not negotiated anything.
    pub const LEGACY: Self = Self {
        version: ProtocolVersion::V1,
        features: ProtocolVersion::V1.available_features(),
    };

    /// Creates a context; features unavailable in `version` are dropped.
    #[must_use]
    pub const fn new(
        version: ProtocolVersion,
        features: Features,
    ) -> Self {
        Self {
            version,
            features: features.intersection(version.available_features()),
        }
    }

    /// Context with the newest version and all of its features.
    #[must_use]
    pub const fn current() -> Self {
        Self::new(ProtocolVersion::CURRENT, Features::ALL_KNOWN)
    }

    /// Returns the protocol version.
    #[must_use]
    pub const fn version(self) -> ProtocolVersion {
        self.version
    }

    /// Returns the enabled features.
    #[must_use]
    pub const fn features(self) -> Features {
        self.features
    }

    /// Returns `true` if `feature` is enabled.
    #[must_use]
    pub const fn supports(
        self,
        feature: Features,
    ) -> bool {
        self.features.contains(feature)
    }

    /// Builds the server's successful handshake reply.
    #[must_use]
    pub fn to_reply_frame(self) -> ZspFrame<'static> {
        ZspFrame::Array(vec![
            ZspFrame::SimpleString(Cow::Borrowed("HELLO")),
            ZspFrame::Integer(i64::from(self.version.get())),
            ZspFrame::Integer(i64::from(self.features.bits())),
        ])
    }

    /// Parses the server's handshake reply (client side).
    ///
    /// # Errors
    pub fn from_reply_frame(frame: &ZspFrame) -> Result<Self, VersionError> {
        let items = match frame {
            ZspFrame::FrameError(msg) => return Err(VersionError::Rejected(msg.clone())),
            ZspFrame::Array(items) if items.len() == 3 && is_hello(&items[0]) => items,
            _ => return Err(VersionError::InvalidHello("malformed HELLO reply".into())),
        };

        let raw = u16_arg(&items[1], "version")?;
        let version = ProtocolVersion::new(raw).ok_or(VersionError::UnsupportedVersion(raw))?;
        let bits = u32_arg(&items[2], "features")?;

        Ok(Self::new(version, Features::from_bits_truncate(bits)))
    }
}

impl Hello {
    /// A hello advertising this build supports.
    #[must_use]
    pub const fn current() -> Self {
        Self {
            min: ProtocolVersion::MIN_SUPPORTED.get(),
            max: ProtocolVersion::CURRENT.get(),
            features: Features::ALL_KNOWN,
        }
    }

    /// Encodes as `HELLO <min> <max> <features>`.
    #[must_use]
    pub fn to_frame(self) -> ZspFrame<'static> {
        ZspFrame::Array(vec![
            ZspFrame::SimpleString(Cow::Borrowed("HELLO")),
            ZspFrame::Integer(i64::from(self.min)),
            ZspFrame::Integer(i64::from(self.max)),
            ZspFrame::Integer(i64::from(self.features.bits())),
        ])
    }

    /// Parse `HELLO <min> <max> [features]`; absent features mean
    /// [`Features::ALL_KNOWN`].
    ///
    /// # Errors
    ///
    /// - [`VersionError::InvalidHello`] if the frame is not a well-formed hello
    ///   or a number is out of range.
    pub fn from_frame(frame: &ZspFrame) -> Result<Self, VersionError> {
        let items = match frame {
            ZspFrame::Array(items)
                if (items.len() == 3 || items.len() == 4) && is_hello(&items[0]) =>
            {
                items
            }
            _ => {
                return Err(VersionError::InvalidHello(
                    "expected HELLO <min> <max> [features]".into(),
                ))
            }
        };

        let min = u16_arg(&items[1], "min version")?;
        let max = u16_arg(&items[2], "max version")?;
        let features = match items.get(3) {
            Some(f) => Features::from_bits_truncate(u32_arg(f, "features")?),
            None => Features::ALL_KNOWN,
        };

        Ok(Self { min, max, features })
    }
}

impl ServerCaps {
    /// Picks the highest common version and the common features.
    ///
    /// # Errors
    ///
    /// - [`VersionError::InvalidHello`] if `hello.min > hello.max`.
    /// - [`VersionError::NoCommonVersion`] if the ranges do not overlap.
    pub fn negotiate(
        self,
        hello: Hello,
    ) -> Result<ProtocolContext, VersionError> {
        if hello.min > hello.max {
            return Err(VersionError::InvalidHello(
                "min version is greater than max".into(),
            ));
        }

        let lo = hello.min.max(self.min.get());
        let hi = hello.max.min(self.max.get());
        let version = if lo <= hi {
            ProtocolVersion::new(hi)
        } else {
            None
        };
        let Some(version) = version else {
            return Err(VersionError::NoCommonVersion {
                client_min: hello.min,
                client_max: hello.max,
                server_min: self.min.get(),
                server_max: self.max.get(),
            });
        };

        Ok(ProtocolContext::new(
            version,
            hello.features & self.features,
        ))
    }
}

impl ProtocolState {
    /// Creates the initial legacy state, where `HELLO` is still allowed.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            ctx: ProtocolContext::LEGACY,
            hello_allowed: true,
            should_close: false,
        }
    }
}

impl Default for ProtocolState {
    /// Returns the initial legacy state.
    fn default() -> Self {
        Self::new()
    }
}

impl ops::BitOr for Features {
    type Output = Self;

    fn bitor(
        self,
        rhs: Self,
    ) -> Self {
        self.union(rhs)
    }
}

impl ops::BitAnd for Features {
    type Output = Self;

    fn bitand(
        self,
        rhs: Self,
    ) -> Self {
        self.intersection(rhs)
    }
}

impl fmt::Display for ProtocolVersion {
    fn fmt(
        &self,
        f: &mut fmt::Formatter<'_>,
    ) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl Default for ProtocolContext {
    fn default() -> Self {
        Self::LEGACY
    }
}

impl Default for ServerCaps {
    fn default() -> Self {
        Self {
            min: ProtocolVersion::MIN_SUPPORTED,
            max: ProtocolVersion::CURRENT,
            features: Features::ALL_KNOWN,
        }
    }
}

/// Re-encodes exactly one complete frame from one protocol context to another.
///
/// # Errors
pub fn transcode(
    input: &[u8],
    from: ProtocolContext,
    to: ProtocolContext,
) -> Result<Vec<u8>, VersionError> {
    let mut decoder = ZspDecoder::with_context(from);
    let mut slice = input;
    let frame = decoder
        .decode(&mut slice)?
        .ok_or(VersionError::Incomplete)?;

    if !slice.is_empty() {
        return Err(VersionError::TrailingBytes(slice.len()));
    }

    Ok(ZspEncoder::encode_with(&frame, to)?)
}

#[must_use]
/// Returns `true` if `frame` is an array whose first element is `HELLO`.
pub fn is_hello_frame(frame: &ZspFrame) -> bool {
    matches!(frame, ZspFrame::Array(items) if items.first().is_some_and(is_hello))
}

fn is_hello(frame: &ZspFrame) -> bool {
    match frame {
        ZspFrame::SimpleString(s) => s.eq_ignore_ascii_case("HELLO"),
        ZspFrame::BulkString(Some(b)) => b.eq_ignore_ascii_case(b"HELLO"),
        _ => false,
    }
}

fn int_arg(
    frame: &ZspFrame,
    what: &str,
) -> Result<i64, VersionError> {
    let bad = || VersionError::InvalidHello(format!("{what} must be an integer"));

    match frame {
        ZspFrame::Integer(n) => Ok(*n),
        ZspFrame::SimpleString(s) => s.parse().map_err(|_| bad()),
        ZspFrame::BulkString(Some(b)) => std::str::from_utf8(b)
            .ok()
            .and_then(|s| s.parse().ok())
            .ok_or_else(bad),
        _ => Err(bad()),
    }
}

fn u16_arg(
    frame: &ZspFrame,
    what: &str,
) -> Result<u16, VersionError> {
    u16::try_from(int_arg(frame, what)?)
        .map_err(|_| VersionError::InvalidHello(format!("{what} out of range")))
}

fn u32_arg(
    frame: &ZspFrame,
    what: &str,
) -> Result<u32, VersionError> {
    u32::try_from(int_arg(frame, what)?)
        .map_err(|_| VersionError::InvalidHello(format!("{what} out of range")))
}

#[cfg(test)]
mod tests {
    use std::f64::consts::PI;

    use super::*;

    const V1: ProtocolVersion = ProtocolVersion::V1;
    const V2: ProtocolVersion = ProtocolVersion::V2;
    const ALL: Features = Features::ALL_KNOWN;

    #[test]
    fn test_version_bounds() {
        assert!(ProtocolVersion::new(0).is_none());
        assert_eq!(ProtocolVersion::new(1), Some(V1));
        assert_eq!(ProtocolVersion::new(2), Some(V2));
        assert!(ProtocolVersion::new(3).is_none());
        assert!(V1 < V2);
    }

    #[test]
    fn test_feature_set_operations() {
        let f = Features::ZSET | Features::LOSSLESS_FLOAT;

        assert!(f.contains(Features::ZSET));
        assert!(f.contains(Features::LOSSLESS_FLOAT));
        assert!(!Features::NONE.contains(Features::ZSET));
        assert_eq!(f & Features::ZSET, Features::ZSET);
        assert_eq!(Features::from_bits_truncate(u32::MAX), ALL);
    }

    #[test]
    fn context_drops_unavailable_features() {
        let ctx = ProtocolContext::new(V1, ALL);

        assert!(ctx.supports(Features::ZSET));
        assert!(!ctx.supports(Features::LOSSLESS_FLOAT));
        assert_eq!(ctx.features(), Features::ZSET);
        assert_eq!(ProtocolContext::default(), ProtocolContext::LEGACY);
    }

    #[test]
    fn test_negotiation_matrix() {
        let server = ServerCaps::default();
        let cases = [
            // (client min, client max, client features, version, features)
            (1, 1, ALL, V1, Features::ZSET),
            (1, 2, ALL, V2, ALL),
            (2, 2, ALL, V2, ALL),
            (1, 9, ALL, V2, ALL),
            (2, 2, Features::ZSET, V2, Features::ZSET),
            (1, 2, Features::NONE, V2, Features::NONE),
        ];

        for (min, max, features, version, expected) in cases {
            let ctx = server.negotiate(Hello { min, max, features }).unwrap();

            assert_eq!(ctx.version(), version, "case {min}..={max}");
            assert_eq!(ctx.features(), expected, "case {min}..={max}");
        }
    }

    #[test]
    fn test_negotiation_failures() {
        let server = ServerCaps::default();
        let hello = |min, max| Hello {
            min,
            max,
            features: ALL,
        };

        assert!(matches!(
            server.negotiate(hello(3, 5)),
            Err(VersionError::NoCommonVersion { .. })
        ));
        assert!(matches!(
            server.negotiate(hello(2, 1)),
            Err(VersionError::InvalidHello(_))
        ));

        let old_server = ServerCaps {
            max: V1,
            ..ServerCaps::default()
        };

        assert!(matches!(
            old_server.negotiate(hello(2, 2)),
            Err(VersionError::NoCommonVersion { .. })
        ));
        assert_eq!(old_server.negotiate(hello(1, 2)).unwrap().version(), V1);
    }

    #[test]
    fn test_hello_wire_roundtrip() {
        let hello = Hello::current();
        let bytes = ZspEncoder::encode(&hello.to_frame()).unwrap();

        assert_eq!(bytes, b"*4\r\n+HELLO\r\n:1\r\n:2\r\n:3\r\n");

        let mut decoder = ZspDecoder::new();
        let mut slice = bytes.as_slice();
        let frame = decoder.decode(&mut slice).unwrap().unwrap();

        assert_eq!(Hello::from_frame(&frame).unwrap(), hello);
    }

    #[test]
    fn test_hello_without_features_defaults_to_all() {
        let frame = ZspFrame::Array(vec![
            ZspFrame::BulkString(Some(b"hello".to_vec())),
            ZspFrame::Integer(1),
            ZspFrame::Integer(2),
        ]);

        assert_eq!(Hello::from_frame(&frame).unwrap().features, ALL);
    }

    #[test]
    fn test_hello_rejects_malformed_frames() {
        let not_hello = ZspFrame::Array(vec![
            ZspFrame::SimpleString("PING".into()),
            ZspFrame::Integer(1),
            ZspFrame::Integer(2),
        ]);
        let negative = ZspFrame::Array(vec![
            ZspFrame::SimpleString("HELLO".into()),
            ZspFrame::Integer(-1),
            ZspFrame::Integer(2),
        ]);

        assert!(Hello::from_frame(&not_hello).is_err());
        assert!(Hello::from_frame(&negative).is_err());
        assert!(Hello::from_frame(&ZspFrame::Null).is_err());
    }

    #[test]
    fn test_reply_roundtrip_and_rejection() {
        let ctx = ProtocolContext::current();
        let frame = ctx.to_reply_frame();

        assert_eq!(ProtocolContext::from_reply_frame(&frame).unwrap(), ctx);
        assert!(matches!(
            ProtocolContext::from_reply_frame(&ZspFrame::FrameError("NOPROTO x".into())),
            Err(VersionError::Rejected(_))
        ));

        let future = ZspFrame::Array(vec![
            ZspFrame::SimpleString("HELLO".into()),
            ZspFrame::Integer(99),
            ZspFrame::Integer(0),
        ]);

        assert!(matches!(
            ProtocolContext::from_reply_frame(&future),
            Err(VersionError::UnsupportedVersion(99))
        ));
    }

    #[test]
    fn test_error_frame_has_no_line_breaks() {
        let err = VersionError::NoCommonVersion {
            client_min: 3,
            client_max: 4,
            server_min: 1,
            server_max: 2,
        };

        // Must be encodable as a line-based error frame.
        assert!(ZspEncoder::encode(&err.to_frame()).is_ok());
    }

    #[test]
    fn test_float_encoding_depends_on_version() {
        let frame = ZspFrame::Float(PI);

        // Default / v1 keeps the legacy format.
        assert_eq!(ZspEncoder::encode(&frame).unwrap(), b",3.14159\r\n");

        let v2 = ProtocolContext::current();
        let bytes = ZspEncoder::encode_with(&frame, v2).unwrap();

        assert_eq!(bytes, b",3.141592653589793\r\n");

        let mut decoder = ZspDecoder::with_context(v2);
        let mut slice = bytes.as_slice();

        assert_eq!(decoder.decode(&mut slice).unwrap().unwrap(), frame);
    }

    #[test]
    fn test_zset_requires_feature() {
        let ctx = ProtocolContext::new(V2, Features::LOSSLESS_FLOAT);
        let frame = ZspFrame::ZSet(vec![("a".to_string(), 1.0)]);

        assert!(ZspEncoder::encode_with(&frame, ctx).is_err());

        let mut decoder = ZspDecoder::with_context(ctx);
        let mut slice = b"^0\r\n".as_ref();

        assert!(decoder.decode(&mut slice).is_err());

        // Legacy default still handles ZSet.
        assert!(ZspEncoder::encode(&frame).is_ok());
    }

    #[test]
    fn test_decoder_context_can_switch_after_handshake() {
        let mut decoder = ZspDecoder::new();

        assert_eq!(*decoder.context(), ProtocolContext::LEGACY);

        decoder.set_context(ProtocolContext::current());

        assert_eq!(decoder.context().version(), V2);
    }

    #[test]
    fn test_transcode_between_versions() {
        let v1 = ProtocolContext::LEGACY;
        let v2 = ProtocolContext::current();

        let down = transcode(b",3.141592653589793\r\n", v2, v1).unwrap();

        assert_eq!(down, b",3.14159\r\n");

        let up = transcode(b",3.14159\r\n", v1, v2).unwrap();

        assert_eq!(up, b",3.14159\r\n");

        let same = transcode(b"*2\r\n+OK\r\n:1\r\n", v1, v2).unwrap();

        assert_eq!(same, b"*2\r\n+OK\r\n:1\r\n");
    }

    #[test]
    fn test_transcode_rejects_bad_input() {
        let ctx = ProtocolContext::LEGACY;

        assert!(matches!(
            transcode(b"+OK\r\n+OK\r\n", ctx, ctx),
            Err(VersionError::TrailingBytes(5))
        ));
        assert!(matches!(
            transcode(b"$5\r\nhel", ctx, ctx),
            Err(VersionError::Incomplete)
        ));
        assert!(matches!(
            transcode(b"?\r\n", ctx, ctx),
            Err(VersionError::Decode(_))
        ));
    }
}
