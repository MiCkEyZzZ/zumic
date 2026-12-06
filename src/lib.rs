//! Zumic is an experimental in-memory key-value data store written in Rust.
//!
//! The crate exposes the pieces used by both server binaries (`zumic` and
//! `zumic-cli`) and by embedders that want to use the engine directly:
//!
//! - [`network`] implements the Tokio TCP server and the ZSP wire protocol, a
//!   RESP3-like protocol with extensions.
//! - [`command`] contains the executable command model and dispatch logic.
//!   Parsed ZSP commands are converted into [`command::Command`] values and run
//!   against a storage backend.
//! - [`engine`] defines the [`engine::Storage`] trait and the memory,
//!   persistent (AOF/ZDB), and experimental cluster backends.
//! - [`database`] provides the in-memory data structures and value types used
//!   by the engine: SDS, dictionaries, skip lists, sets, hashes, streams,
//!   bitmaps, geospatial indexes, [`HyperLogLog`], and expiration tracking.
//! - [`auth`], [`config`], [`logging`], [`modules`], and [`pubsub`] provide
//!   authentication, configuration loading, structured logging, plugin/WASM
//!   support, and publish/subscribe messaging.
//! - [`error`] contains the error and result types shared across modules.
//!
//! A typical request flows through the protocol layer, becomes a command, is
//! dispatched to a [`engine::StorageEngine`], and returns a ZSP frame to the
//! client. The library root re-exports the most common types so embedders can
//! usually depend only on `zumic` instead of reaching into individual modules.
//!
//! Note: the project is still under active development. Persistent mode is the
//! most complete backend; cluster mode is a work in progress.

#![deny(missing_docs)]
#![deny(clippy::all)]
#![deny(clippy::pedantic)]
#![allow(clippy::similar_names)]
#![warn(missing_docs, clippy::all)]
#![warn(clippy::must_use_candidate)]
#![warn(clippy::missing_const_for_fn)]
#![warn(clippy::semicolon_if_nothing_returned)]
#![allow(clippy::disallowed_methods)]
#![allow(clippy::needless_doctest_main)]
#![allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::module_name_repetitions
)]

pub mod auth;
pub mod client;
pub mod command;
pub mod command_registry;
pub mod config;
pub mod database;
pub mod db_context;
pub mod engine;
pub mod error;
pub mod logging;
pub mod modules;
pub mod network;
pub mod pubsub;

pub use auth::{
    hash_password, verify_password, Acl, AclRule, AclUser, AuthManager, CmdCategory, ServerConfig,
    UserConfig,
};
pub use command::{
    AclDelUserCommand, AclGetUserCommand, AclSetUserCommand, AppendCommand, AuthCommand,
    BgSaveCommand, BitCountCommand, BitOpCommand, BitPosCommand, Command as StoreCommand,
    CommandExecute, CommandExecutor, DbSizeCommand, DecrByCommand, DecrByFloatCommand, DecrCommand,
    DelCommand, EchoCommand, ExistsCommand, FlushDbCommand, GeoAddCommand, GeoPosCommand,
    GeoRadiusByMemberCommand, GeoRadiusCommand, GetBitCommand, GetCommand, GetDistCommand,
    GetRangeCommand, HDelCommand, HExistsCommand, HGetAllCommand, HGetCommand, HIncrByCommand,
    HIncrByFloatCommand, HKeysCommand, HLenCommand, HRandFieldCommand, HSetCommand, HValsCommand,
    HmGetCommand, IncrByCommand, IncrByFloatCommand, IncrCommand, InfoCommand, LLenCommand,
    LPopCommand, LPushCommand, LRangeCommand, LRemCommand, LSetCommand, MGetCommand, MSetCommand,
    PfAddCommand, PfCountCommand, PfMergeCommand, PingCommand, RPopCommand, RPushCommand,
    RenameCommand, RenameNxCommand, SAddCommand, SCardCommand, SDiffCommand, SInterCommand,
    SIsMemberCommand, SMembersCommand, SPopCommand, SRandMemberCommand, SRemCommand, SUnionCommand,
    SaveCommand, SelectCommand, SetBitCommand, SetCommand, SetFloatCommand, SetNxCommand,
    ShutdownCommand, SlowLogCommand, SlowLogSubcommand, StrLenCommand, TimeCommand, XAckCommand,
    XAddCommand, XDelCommand, XGroupCreateCommand, XLenCommand, XRangeCommand, XReadCommand,
    XRevRangeCommand, XTrimCommand, ZAddCommand, ZCardCommand, ZCountCommand, ZIncrByCommand,
    ZRangeCommand, ZRankCommand, ZRemCommand, ZRevRangeCommand, ZRevRankCommand, ZScoreCommand,
};
pub use config::settings::{Settings, StorageConfig, StorageType};
pub use database::{
    haversine_distance, Bitmap, BoundingBox, ConcurrentSkipList, ContentionMetrics,
    ContentionSnapshot, Dict, DictIter, Direction, ExpireMap, FragmentationInfo, GeoEntry,
    GeoModuleStats, GeoPoint, GeoSet, Geohash, GeohashPrecision, GeohashStats, HashMetrics, Hll,
    HllBuilder, HllCompact, HllDefault, HllDense, HllEncoding, HllHasher, HllMaxPrecision,
    HllPrecise, HllSparse, HllStats, IntSet, IntSetIter, IntSetRangeIter, ListPack, MurmurHasher,
    Node, QuickList, RTree, RadiusOptions, RangeIter, ReverseIter, Sds, SipHasher, SkipList,
    SkipListIter, SkipListStatistics, SmartHash, SmartHashIter, Stream, StreamEntry, StreamId,
    TreeStats, ValidationError, Value, XxHasher, BIT_COUNT_TABLE, DEFAULT_PRECISION,
    DEFAULT_SPARSE_THRESHOLD, GEO_VERSION, MAX_PRECISION, MIN_PRECISION, SERIALIZATION_VERSION,
};
pub use engine::{
    load_from_zdb, save_to_zdb, AofLog, GlobalShardStats, InMemoryStore, InPersistentStore, Shard,
    ShardId, ShardMetrics, ShardMetricsSnapshot, ShardedIndex, ShardingConfig, SlotId, SlotManager,
    SlotState, Storage, StorageEngine, SyncPolicy,
};
pub use error::{
    AclError, AuthError, ConfigError, NetworkError, ParseError, PasswordError, RecvError, Result,
    SlotManagerError, StoreError, StoreResult, TryRecvError, ZdbVersionError, ZspDecodeError,
    ZspEncodeError, ZspParserError, ZspSerializationError,
};
pub use modules::{DynamicModule, Manager, Module, Plugin, WasmPlugin};
pub use network::{banner, server, zsp};
pub use pubsub::{
    Broker, BrokerConfig, BrokerMetrics, BrokerSnapshot, ChannelSnapshot, ChannelStats,
    ContentFilter, LagHandling, Message, MessageFilters, MessageMetadata, MessagePayload,
    MessageResult, MessageTypeFilter, MetadataFilter, MultiSubscriber, PayloadType, PublishOptions,
    PublishResult, SerializationFormat, SizeFilter, Subscriber, SubscriberStats,
    SubscriptionOptions,
};
